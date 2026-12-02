//! "Evaluate handwriting" with Claude. Two ways to sign in:
//!  - an Anthropic API key (stored encrypted with Windows DPAPI, sent straight to the API), or
//!  - the user's Claude subscription via the Claude Code CLI (`claude -p`); BetterPaint never
//!    touches that login token itself.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{LocalFree, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush, GetGlyphIndicesW,
    GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HFONT, TRANSPARENT,
};
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::canvas::over;
use crate::platform::{self, wide, Image};

const MODEL: &str = "claude-opus-5-5";
const API_VERSION: &str = "2026-10-21";
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
const TIMEOUT: Duration = Duration::from_secs(120);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const SYSTEM_PROMPT: &str = "You read handwritten math from a cropped image of a drawing canvas \
(light handwriting on a dark background, sometimes next to pasted screenshots) and evaluate it.\n\
- `expression`: transcribe what is written, in plain text with Unicode math symbols (\u{d7} \u{f7} \u{b2} \u{221a} \u{3c0} \u{2264}).\n\
- `result`: the final answer only, as short as possible: a number, a simplified expression, or `x = ...` for equations. \
Keep units when the input has units. Prefer exact values for simple cases (fractions, \u{221a}2, \u{3c0}) and add a decimal \
approximation in parentheses when it helps.\n\
- Several lines form one problem (given values, then a question): answer the question.\n\
- If the handwriting is ambiguous, choose the most likely reading and say so in `note` in one short sentence; otherwise leave `note` empty.\n\
- If there is nothing to evaluate, leave `result` empty and explain briefly in `note`.";

const SCHEMA: &str = r#"{"type":"object","properties":{"expression":{"type":"string"},"result":{"type":"string"},"note":{"type":"string"}},"required":["expression","result","note"],"additionalProperties":false}"#;

const ASK_SYSTEM_PROMPT: &str = "You are a math and physics tutor inside BetterPaint, a drawing app for solving problems. \
The user selected an area of their canvas (the image: light handwriting and sketches on a dark background, sometimes \
pasted screenshots) and asked a question about it.\n\
Answer through two separate channels:\n\
1. `reply`: your text answer. It is shown in a panel next to the selection, NOT on the drawing. Plain text with Unicode \
math symbols (\u{d7} \u{f7} \u{b2} \u{221a} \u{3c0} \u{2264} \u{2192}); no Markdown, no LaTeX. Lead with the answer and keep it short: \
a few sentences or short numbered steps.\n\
2. `drawing`: marks to add ON the canvas. Use it only when the user wants something to appear on the drawing (for example \
\u{201c}write the answer\u{201d}, \u{201c}solve it here\u{201d}, \u{201c}label\u{201d}, \u{201c}draw\u{201d}, \u{201c}sketch\u{201d}, \u{201c}graph\u{201d}, \u{201c}mark\u{201d}, \u{201c}circle the mistake\u{201d}, \u{201c}show where\u{201d}), \
or when the request is clearly about changing the drawing. For questions that only want an explanation or a check \
(\u{201c}why\u{201d}, \u{201c}what is\u{201d}, \u{201c}is this right?\u{201d}, \u{201c}explain\u{201d}, \u{201c}how do I\u{201d}), return an empty `drawing` array.\n\
Drawing coordinates are pixels of the image: origin at the top-left, x to the right, y down. The user message gives the \
image size and its margin. Put new marks in empty space (beside or below the content), never over existing writing \
unless asked to mark it, and leave a gap of at least 25 px from existing strokes. To write an answer after a line of \
writing, start it at or past the image's right edge (coordinates outside the image are fine; the canvas there is empty).\n\
Item kinds: `text` (points: [[x, y]] = top-left corner; text; size = letter height in px, match the handwriting, usually \
20 to 60); `line` and `arrow` (points: start and end; size = stroke width, 2 to 6); `rect` and `ellipse` (points: two \
opposite corners of the bounding box); `path` (points: a polyline, e.g. a plotted curve, at least 2 points). `color` is \
\"#RRGGBB\"; light colors read well on the dark background (use \"#4ADE80\" green by default). Unused fields: text \"\" or size 0.";

const ASK_SCHEMA: &str = r##"{"type":"object","properties":{"reply":{"type":"string"},"drawing":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string","enum":["text","line","arrow","rect","ellipse","path"]},"points":{"type":"array","items":{"type":"array","items":{"type":"number"}}},"text":{"type":"string"},"color":{"type":"string"},"size":{"type":"number"}},"required":["kind","points","text","color","size"],"additionalProperties":false}}},"required":["reply","drawing"],"additionalProperties":false}"##;

/// What Claude is asked to do with the selected image.
#[derive(Clone, Debug)]
pub enum Task {
    /// `=`: read the handwritten math and evaluate it.
    Evaluate,
    /// `/`: answer a question about the selection, optionally drawing on the canvas.
    Ask { question: String, img_w: i32, img_h: i32, pad: i32 },
}

impl Task {
    fn system(&self) -> &'static str {
        match self {
            Task::Evaluate => SYSTEM_PROMPT,
            Task::Ask { .. } => ASK_SYSTEM_PROMPT,
        }
    }
    fn schema(&self) -> &'static str {
        match self {
            Task::Evaluate => SCHEMA,
            Task::Ask { .. } => ASK_SCHEMA,
        }
    }
    fn user_text(&self) -> String {
        match self {
            Task::Evaluate => "Read the handwritten math in this image and evaluate it.".into(),
            Task::Ask { question, img_w, img_h, pad } => format!(
                "Question: {question}\n\nImage size: {img_w}\u{d7}{img_h} px. The selected area is everything inside a {pad} px margin."
            ),
        }
    }
    /// Turn Claude's structured output into an answer.
    pub fn parse(&self, v: &serde_json::Value) -> Result<Answer, String> {
        let bad = || "Claude's answer wasn't in the expected format.".to_string();
        match self {
            Task::Evaluate => from_value(v).map(Answer::Eval).ok_or_else(bad),
            Task::Ask { .. } => ask_from_value(v).map(Answer::Ask).ok_or_else(bad),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawKind {
    Text,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Path,
}

/// One mark Claude wants on the canvas, in image pixel coordinates.
#[derive(Clone, Debug)]
pub struct DrawItem {
    pub kind: DrawKind,
    pub points: Vec<(f64, f64)>,
    pub text: String,
    pub color: Option<u32>,
    pub size: f64,
}

#[derive(Clone, Debug)]
pub struct AskOut {
    pub reply: String,
    pub drawing: Vec<DrawItem>,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Eval(EvalOut),
    Ask(AskOut),
}

fn parse_color(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

fn ask_from_value(v: &serde_json::Value) -> Option<AskOut> {
    let reply = v.get("reply")?.as_str()?.trim().to_string();
    let mut drawing = Vec::new();
    for it in v.get("drawing").and_then(|d| d.as_array()).map(|a| a.as_slice()).unwrap_or(&[]).iter().take(300) {
        let kind = match it.get("kind").and_then(|k| k.as_str()).unwrap_or("") {
            "text" => DrawKind::Text,
            "line" => DrawKind::Line,
            "arrow" => DrawKind::Arrow,
            "rect" => DrawKind::Rect,
            "ellipse" => DrawKind::Ellipse,
            "path" => DrawKind::Path,
            _ => continue,
        };
        let points: Vec<(f64, f64)> = it
            .get("points")
            .and_then(|p| p.as_array())
            .map(|ps| {
                ps.iter()
                    .take(4000)
                    .filter_map(|p| {
                        let a = p.as_array()?;
                        let (x, y) = (a.first()?.as_f64()?, a.get(1)?.as_f64()?);
                        (x.is_finite() && y.is_finite()).then_some((x, y))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let need = match kind {
            DrawKind::Text => 1,
            _ => 2,
        };
        let text = it.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
        if points.len() < need || (kind == DrawKind::Text && text.is_empty()) {
            continue;
        }
        drawing.push(DrawItem {
            kind,
            points,
            text,
            color: it.get("color").and_then(|c| c.as_str()).and_then(parse_color),
            size: it.get("size").and_then(|s| s.as_f64()).filter(|s| s.is_finite()).unwrap_or(0.0),
        });
    }
    Some(AskOut { reply, drawing })
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvalOut {
    pub expression: String,
    pub result: String,
    pub note: String,
}

/// Which account answers evaluations.
#[derive(Clone)]
pub enum Backend {
    ApiKey(String),
    ClaudeCode,
}

/// Claude Code sign-in state, from `claude auth status --json`.
#[derive(Clone, Debug, Default)]
pub struct ClaudeStatus {
    pub installed: bool,
    pub logged_in: bool,
    pub method: String,
    pub plan: String,
    pub email: String,
}

/// Run a task on a background thread; the window receives `bg::Event::Eval`.
pub fn spawn(win: crate::bg::Win, id: u64, png: Vec<u8>, backend: Backend, task: Task) {
    crate::bg::spawn(win, move || {
        let res = match backend {
            Backend::ApiKey(k) => run_api(&png, &k, &task),
            Backend::ClaudeCode => run_cli(&png, &task),
        };
        crate::bg::Event::Eval(id, res.and_then(|v| task.parse(&v)))
    });
}

// ---------------------------------------------------------------- API key (DPAPI-encrypted)

fn key_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("BetterPaint").join("anthropic-key.bin"))
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = if protect {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as *mut _);
        Some(v)
    }
}

pub fn save_api_key(key: &str) -> Result<(), String> {
    let p = key_path().ok_or("APPDATA is not set")?;
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let enc = dpapi(key.as_bytes(), true).ok_or("Windows couldn't encrypt the key.")?;
    std::fs::write(p, enc).map_err(|e| format!("Couldn't save the key: {e}"))
}

pub fn load_api_key() -> Option<String> {
    let enc = std::fs::read(key_path()?).ok()?;
    String::from_utf8(dpapi(&enc, false)?).ok().filter(|k| !k.is_empty())
}

pub fn delete_api_key() {
    if let Some(p) = key_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// "sk-ant-…wxyz"
pub fn mask_key(k: &str) -> String {
    let tail: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    let head: String = k.chars().take(7).collect();
    format!("{head}\u{2026}{tail}")
}

fn api_error(status: u32, body: &[u8]) -> String {
    let msg = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or_default();
    match status {
        401 => "Your Anthropic API key was rejected. Paste a valid key in Settings.".into(),
        403 => format!("This API key isn't allowed to do that. {msg}"),
        429 => "Rate limit reached on your API key. Wait a moment and try again.".into(),
        529 => "Claude is overloaded right now. Try again in a moment.".into(),
        _ => format!("Claude API error {status}. {msg}"),
    }
}

/// Check a pasted key with a free request (lists models; uses no tokens).
pub fn validate_api_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    if !key.starts_with("sk-ant-") || key.len() < 20 || key.chars().any(char::is_whitespace) {
        return Err("That doesn't look like an Anthropic API key (they start with sk-ant-).".into());
    }
    let r = crate::net::request(
        "GET",
        "https://api.anthropic.com/v1/models?limit=1",
        &[("x-api-key", key), ("anthropic-version", API_VERSION)],
        None,
    )?;
    if r.status == 200 {
        Ok(())
    } else {
        Err(api_error(r.status, &r.body))
    }
}

fn run_api(png: &[u8], key: &str, task: &Task) -> Result<serde_json::Value, String> {
    let schema: serde_json::Value = serde_json::from_str(task.schema()).map_err(|e| e.to_string())?;
    let body = serde_json::json!({
        "model": MODEL,
        "max_tokens": 16000,
        "fallbacks": "default",
        "system": task.system(),
        "output_config": {"effort": "medium", "format": {"type": "json_schema", "schema": schema}},
        "messages": [{
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64(png)}},
                {"type": "text", "text": task.user_text()}
            ]
        }]
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let r = crate::net::request(
        "POST",
        "https://api.anthropic.com/v1/messages",
        &[
            ("x-api-key", key),
            ("anthropic-version", API_VERSION),
            ("anthropic-beta", "server-side-fallback-2026-07-01"),
            ("content-type", "application/json"),
        ],
        Some(&bytes),
    )?;
    if r.status != 200 {
        return Err(api_error(r.status, &r.body));
    }
    parse_api_response(&r.body)
}

/// The structured-output object from a Messages API response.
pub fn parse_api_response(body: &[u8]) -> Result<serde_json::Value, String> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| "Unexpected reply from the Claude API.".to_string())?;
    if v.get("stop_reason").and_then(|s| s.as_str()) == Some("refusal") {
        return Err("Claude declined to answer about this selection.".into());
    }
    if v.get("stop_reason").and_then(|s| s.as_str()) == Some("max_tokens") {
        return Err("Claude's answer was too long and got cut off. Try a narrower question.".into());
    }
    let text: String = v
        .get("content")
        .and_then(|c| c.as_array())
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect()
        })
        .unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(text.trim())
        .ok()
        .filter(|j| j.is_object())
        .ok_or_else(|| "Claude's answer wasn't in the expected format.".into())
}

// ---------------------------------------------------------------- Claude Code (subscription)

/// `claude auth status --json`
pub fn claude_status() -> ClaudeStatus {
    let Some(exe) = find_claude() else { return ClaudeStatus::default() };
    let out = Command::new(exe)
        .args(["auth", "status", "--json"])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let mut st = ClaudeStatus { installed: true, ..Default::default() };
    if let Ok(o) = out {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            st.logged_in = v.get("loggedIn").and_then(|x| x.as_bool()).unwrap_or(false);
            st.method = s("authMethod");
            st.plan = s("subscriptionType");
            st.email = s("email");
        }
    }
    st
}

/// Open Claude Code's browser sign-in in its own console window, then report the new status.
pub fn claude_login(win: crate::bg::Win) {
    crate::bg::spawn(win, move || {
        if let Some(exe) = find_claude() {
            if let Ok(mut child) = Command::new(exe).args(["auth", "login", "--claudeai"]).creation_flags(CREATE_NEW_CONSOLE).spawn() {
                let _ = child.wait();
            }
        }
        crate::bg::Event::Claude(claude_status())
    });
}

pub fn find_claude() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("claude.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    let p = home.join(".local").join("bin").join("claude.exe");
    p.is_file().then_some(p)
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// The selection as sent to Claude, and how its pixels map back to the canvas:
/// canvas = selection origin + (image px - pad) * scale.
pub struct Prepared {
    pub png: Vec<u8>,
    pub w: i32,
    pub h: i32,
    pub pad: i32,
    pub scale: i32,
}

/// Flatten the selection onto the canvas background, pad it, cap its size, and encode as PNG.
pub fn prepare_png(px: &[u32], w: i32, h: i32, bg: u32) -> Result<Prepared, String> {
    const MAX: i32 = 1600;
    let k = ((w.max(h) + MAX - 1) / MAX).max(1);
    let (sw, sh) = ((w + k - 1) / k, (h + k - 1) / k);
    let pad = 24;
    let (ow, oh) = (sw + 2 * pad, sh + 2 * pad);
    let bgc = bg | 0xFF00_0000;
    let mut out = vec![bgc; (ow * oh) as usize];
    for y in 0..sh {
        for x in 0..sw {
            let (mut a, mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for yy in (y * k)..((y + 1) * k).min(h) {
                for xx in (x * k)..((x + 1) * k).min(w) {
                    let p = over(px[(yy * w + xx) as usize], bgc);
                    a += p >> 24;
                    r += (p >> 16) & 255;
                    g += (p >> 8) & 255;
                    b += p & 255;
                    n += 1;
                }
            }
            let n = n.max(1);
            out[((y + pad) * ow + x + pad) as usize] = ((a / n) << 24) | ((r / n) << 16) | ((g / n) << 8) | (b / n);
        }
    }
    Ok(Prepared { png: platform::encode_png(ow, oh, &out, true)?, w: ow, h: oh, pad, scale: k })
}

fn run_cli(png: &[u8], task: &Task) -> Result<serde_json::Value, String> {
    let exe = find_claude().ok_or(
        "Claude Code isn't installed (claude.exe not found). Install it from claude.com/code and sign in, then try again.",
    )?;
    let msg = serde_json::json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64(png)}},
                {"type": "text", "text": task.user_text()}
            ]
        }
    });
    let mut child = Command::new(exe)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--tools",
            "",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--model",
            MODEL,
            "--system-prompt",
            task.system(),
            "--json-schema",
            task.schema(),
        ])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Couldn't start Claude Code: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let line = format!("{msg}\n");
        stdin.write_all(line.as_bytes()).map_err(|e| format!("Couldn't talk to Claude Code: {e}"))?;
    }
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let mut stderr = child.stderr.take().ok_or("no stderr")?;
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                return Err("Claude took too long to answer (2 min). Try a smaller selection.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("Claude Code failed: {e}")),
        }
    }
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    parse_output(&out).map_err(|e| {
        let detail = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        if detail.is_empty() || e.contains(detail) {
            e
        } else {
            format!("{e} ({detail})")
        }
    })
}

fn from_value(v: &serde_json::Value) -> Option<EvalOut> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    v.get("result")?;
    Some(EvalOut { expression: s("expression"), result: s("result"), note: s("note") })
}

/// The structured-output object from `claude -p --output-format stream-json` output.
pub fn parse_output(out: &str) -> Result<serde_json::Value, String> {
    let obj = |v: Option<&serde_json::Value>| v.filter(|x| x.is_object()).cloned();
    let mut found: Option<serde_json::Value> = None;
    let mut error: Option<String> = None;
    for line in out.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("assistant") => {
                if let Some(items) = v.pointer("/message/content").and_then(|c| c.as_array()) {
                    for c in items {
                        if c.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                            && c.get("name").and_then(|t| t.as_str()) == Some("StructuredOutput")
                        {
                            if let Some(o) = obj(c.get("input")) {
                                found = Some(o);
                            }
                        }
                    }
                }
            }
            Some("result") => {
                if let Some(o) = obj(v.get("structured_output")) {
                    found = Some(o);
                }
                let is_err = v.get("is_error").and_then(|x| x.as_bool()).unwrap_or(false)
                    || v.get("subtype").and_then(|x| x.as_str()).is_some_and(|s| s != "success");
                if is_err {
                    let text = v
                        .get("result")
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                        .or_else(|| v.get("errors").map(|e| e.to_string()))
                        .unwrap_or_else(|| "unknown error".into());
                    error = Some(text);
                }
            }
            _ => {}
        }
    }
    match (found, error) {
        (Some(o), _) => Ok(o),
        (None, Some(e)) => Err(format!("Claude Code: {}", e.trim())),
        (None, None) => Err("Claude Code returned no answer. Is it signed in? Run `claude` once in a terminal.".into()),
    }
}

/// The text to write on the canvas for an answer.
pub fn answer_text(o: &EvalOut) -> String {
    let r = o.result.trim();
    if r.contains('=') || r.starts_with('\u{2248}') || o.expression.trim_end().ends_with('=') {
        r.to_string()
    } else {
        format!("= {r}")
    }
}

fn make_font(face: &str, px: i32) -> HFONT {
    let f = wide(face);
    // ANTIALIASED_QUALITY (4): grayscale anti-aliasing, so coverage can become alpha.
    unsafe { CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, f.as_ptr()) }
}

/// Render `text` as an anti-aliased, transparent image in `color` (0xRRGGBB), cropped tight.
pub fn render_text(text: &str, px: i32, color: u32) -> Option<Image> {
    let w16: Vec<u16> = text.encode_utf16().collect();
    if w16.is_empty() {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        // Handwriting-style font, unless it lacks a glyph we need.
        let mut font = make_font("Ink Free", px);
        let old_font = SelectObject(dc, font);
        let mut idx = vec![0u16; w16.len()];
        GetGlyphIndicesW(dc, w16.as_ptr(), w16.len() as i32, idx.as_mut_ptr(), 1);
        if idx.iter().any(|&g| g == 0xFFFF) {
            SelectObject(dc, old_font);
            DeleteObject(font);
            font = make_font("Segoe UI", px);
            SelectObject(dc, font);
        }
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, w16.as_ptr(), w16.len() as i32, &mut sz);
        let pad = px / 2 + 2;
        let (w, h) = (sz.cx + 2 * pad, sz.cy + 2 * pad);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteObject(font);
            DeleteDC(dc);
            return None;
        }
        let old_bmp = SelectObject(dc, bmp);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        TextOutW(dc, pad, pad, w16.as_ptr(), w16.len() as i32);
        GdiFlush();
        let src = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
        for y in 0..h {
            for x in 0..w {
                if src[(y * w + x) as usize] & 0xFF_FFFF != 0 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        let img = if x1 < 0 {
            None
        } else {
            let (iw, ih) = (x1 - x0 + 1, y1 - y0 + 1);
            let mut out = vec![0u32; (iw * ih) as usize];
            for y in 0..ih {
                for x in 0..iw {
                    let s = src[((y + y0) * w + x + x0) as usize];
                    let cov = ((s >> 16) & 255).max((s >> 8) & 255).max(s & 255);
                    out[(y * iw + x) as usize] = crate::canvas::mul8(0xFF00_0000 | color, cov);
                }
            }
            Some(Image { w: iw, h: ih, px: out })
        };
        SelectObject(dc, old_bmp);
        SelectObject(dc, old_font);
        DeleteObject(bmp);
        DeleteObject(font);
        DeleteDC(dc);
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn parses_structured_output_from_stream() {
        let out = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"StructuredOutput","input":{"expression":"23 × 17 + 4","result":"395","note":""}}]}}
{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"ok"}]}}
{"type":"result","subtype":"success","is_error":false,"result":""}"#;
        let v = parse_output(out).unwrap();
        let Answer::Eval(o) = Task::Evaluate.parse(&v).unwrap() else { panic!("expected eval") };
        assert_eq!(o.expression, "23 × 17 + 4");
        assert_eq!(o.result, "395");
        assert_eq!(answer_text(&o), "= 395");
    }

    #[test]
    fn ask_keeps_reply_and_drawing_separate() {
        let task = Task::Ask { question: "label the forces".into(), img_w: 400, img_h: 200, pad: 24 };
        let v: serde_json::Value = serde_json::from_str(
            r##"{"reply":"Friction opposes the motion.","drawing":[
                {"kind":"arrow","points":[[100,100],[200,100]],"text":"","color":"#FF5C5C","size":3},
                {"kind":"text","points":[[210,90]],"text":"F","color":"","size":30},
                {"kind":"text","points":[[0,0]],"text":"","color":"","size":30},
                {"kind":"line","points":[[1,2]],"text":"","color":"","size":2},
                {"kind":"banana","points":[[1,2],[3,4]],"text":"","color":"","size":2}
            ]}"##,
        )
        .unwrap();
        let Answer::Ask(a) = task.parse(&v).unwrap() else { panic!("expected ask") };
        assert_eq!(a.reply, "Friction opposes the motion.");
        assert_eq!(a.drawing.len(), 2, "invalid items are dropped");
        assert_eq!(a.drawing[0].kind, DrawKind::Arrow);
        assert_eq!(a.drawing[0].color, Some(0xFF5C5C));
        assert_eq!(a.drawing[1].color, None);
        // A plain question: text only, nothing drawn.
        let q: serde_json::Value = serde_json::from_str(r#"{"reply":"Yes, that's correct.","drawing":[]}"#).unwrap();
        let Answer::Ask(a) = task.parse(&q).unwrap() else { panic!() };
        assert!(a.drawing.is_empty());
        assert!(Task::Evaluate.parse(&q).is_err());
        assert!(task.user_text().contains("400\u{d7}200"));
    }

    #[test]
    fn reports_cli_errors() {
        let out = r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;
        let e = parse_output(out).unwrap_err();
        assert!(e.contains("Please run /login"), "{e}");
        assert!(parse_output("garbage").is_err());
    }

    #[test]
    fn parses_api_response() {
        let ok = br#"{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"{\"expression\":\"2 + 2\",\"result\":\"4\",\"note\":\"\"}"}],"stop_reason":"end_turn"}"#;
        assert_eq!(parse_api_response(ok).unwrap()["result"], "4");
        let refused = br#"{"content":[],"stop_reason":"refusal"}"#;
        assert!(parse_api_response(refused).unwrap_err().contains("declined"));
        assert!(parse_api_response(b"not json").is_err());
        assert_eq!(mask_key("sk-ant-api03-abcdefghijklmnop-WXYZ"), "sk-ant-\u{2026}WXYZ");
        assert!(validate_api_key("hello").is_err());
    }

    /// Live check of the "/" pipeline through Claude Code (uses a little Claude usage).
    /// Run: set BP_LIVE_IMAGE=<png>; cargo test --bin BetterPaint live_ask -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_ask_via_claude_code() {
        let path = std::env::var("BP_LIVE_IMAGE").expect("set BP_LIVE_IMAGE");
        let img = crate::platform::load_image_file(std::path::Path::new(&path)).unwrap();
        let prep = prepare_png(&img.px, img.w, img.h, 0x1B1C1F).unwrap();
        for q in ["solve for x and write the answer next to it", "why do we subtract 3 from both sides first?"] {
            let task = Task::Ask { question: q.into(), img_w: prep.w, img_h: prep.h, pad: prep.pad };
            let t = Instant::now();
            let v = run_cli(&prep.png, &task).unwrap();
            let Answer::Ask(a) = task.parse(&v).unwrap() else { panic!() };
            println!("\nQ: {q}  ({:.1}s)\nreply: {}\ndrawing: {:?}", t.elapsed().as_secs_f32(), a.reply, a.drawing);
        }
    }

    #[test]
    fn answer_text_rules() {
        let mk = |e: &str, r: &str| EvalOut { expression: e.into(), result: r.into(), note: String::new() };
        assert_eq!(answer_text(&mk("2x + 3 = 11", "x = 4")), "x = 4");
        assert_eq!(answer_text(&mk("12 + 30 =", "42")), "42");
        assert_eq!(answer_text(&mk("12 + 30", "42")), "= 42");
    }

    #[test]
    fn renders_answer_text() {
        let img = render_text("= 395", 40, 0x4ADE80).expect("text image");
        assert!(img.w > 40 && img.h > 15 && img.h < 80, "{}x{}", img.w, img.h);
        assert!(img.px.iter().any(|&p| p >> 24 == 255));
        assert!(img.px.iter().any(|&p| p == 0));
    }
}
