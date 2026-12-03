//! AI answers for "=" and "/", from Claude or ChatGPT. Two ways to sign in to each:
//!  - an API key (stored encrypted: Windows DPAPI / the macOS Keychain; sent straight to the API), or
//!  - the user's subscription through the official CLI (Claude Code `claude -p`, or `codex exec`);
//!    BetterPaint never touches those login tokens itself.

use std::io::{Read, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{LocalFree, SIZE};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush, GetGlyphIndicesW,
    GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HFONT, TRANSPARENT,
};
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
#[cfg(target_os = "macos")]
use crate::mac::w32::*;

use crate::canvas::over;
use crate::platform::{self, wide, Image};

const MODEL: &str = "claude-opus-5-5";
const API_VERSION: &str = "2026-10-21";
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
const TIMEOUT: Duration = Duration::from_secs(120);
#[cfg(windows)]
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
Points are objects {\"x\": ..., \"y\": ...}. Item kinds: `text` (points: [top-left corner]; text; size = letter height in \
px, match the handwriting, usually 20 to 60); `line` and `arrow` (points: start and end; size = stroke width, 2 to 6); \
`rect` and `ellipse` (points: two opposite corners of the bounding box); `path` (points: a polyline, e.g. a plotted \
curve, at least 2 points). `color` is \
\"#RRGGBB\"; light colors read well on the dark background (use \"#4ADE80\" green by default). Unused fields: text \"\" or size 0.";

const ASK_SCHEMA: &str = r##"{"type":"object","properties":{"reply":{"type":"string"},"drawing":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string","enum":["text","line","arrow","rect","ellipse","path"]},"points":{"type":"array","items":{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"}},"required":["x","y"],"additionalProperties":false}},"text":{"type":"string"},"color":{"type":"string"},"size":{"type":"number"}},"required":["kind","points","text","color","size"],"additionalProperties":false}}},"required":["reply","drawing"],"additionalProperties":false}"##;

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
                        // {"x":..,"y":..} (the schema) or [x, y]
                        let (x, y) = match p.as_array() {
                            Some(a) => (a.first()?.as_f64()?, a.get(1)?.as_f64()?),
                            None => (p.get("x")?.as_f64()?, p.get("y")?.as_f64()?),
                        };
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

/// Which account answers.
#[derive(Clone)]
pub enum Backend {
    /// Anthropic API key.
    AnthropicKey(String),
    /// Claude subscription through the Claude Code CLI.
    ClaudeCode,
    /// OpenAI API key.
    OpenAIKey(String),
    /// ChatGPT subscription through the Codex CLI.
    Codex,
}

/// Sign-in state of a CLI (Claude Code or Codex).
#[derive(Clone, Debug, Default)]
pub struct CliStatus {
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
            Backend::AnthropicKey(k) => run_api(&png, &k, &task),
            Backend::ClaudeCode => run_cli(&png, &task),
            Backend::OpenAIKey(k) => run_openai(&png, &k, &task),
            Backend::Codex => run_codex(&png, &task),
        };
        crate::bg::Event::Eval(id, res.and_then(|v| task.parse(&v)))
    });
}

// ---------------------------------------------------------------- API keys (DPAPI-encrypted)

use crate::settings::Provider;

#[cfg(windows)]
fn key_path(p: Provider) -> Option<PathBuf> {
    let file = match p {
        Provider::Claude => "anthropic-key.bin",
        Provider::OpenAI => "openai-key.bin",
    };
    crate::platform::app_data_dir().map(|d| d.join(file))
}

#[cfg(windows)]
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

#[cfg(windows)]
pub fn save_api_key(provider: Provider, key: &str) -> Result<(), String> {
    let p = key_path(provider).ok_or("APPDATA is not set")?;
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let enc = dpapi(key.as_bytes(), true).ok_or("Windows couldn't encrypt the key.")?;
    std::fs::write(p, enc).map_err(|e| format!("Couldn't save the key: {e}"))
}

#[cfg(windows)]
pub fn load_api_key(provider: Provider) -> Option<String> {
    let enc = std::fs::read(key_path(provider)?).ok()?;
    String::from_utf8(dpapi(&enc, false)?).ok().filter(|k| !k.is_empty())
}

#[cfg(windows)]
pub fn delete_api_key(provider: Provider) {
    if let Some(p) = key_path(provider) {
        let _ = std::fs::remove_file(p);
    }
}

// On macOS keys live in the login Keychain.
#[cfg(target_os = "macos")]
fn keychain_account(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "anthropic-api-key",
        Provider::OpenAI => "openai-api-key",
    }
}

#[cfg(target_os = "macos")]
pub fn save_api_key(provider: Provider, key: &str) -> Result<(), String> {
    security_framework::passwords::set_generic_password("BetterPaint", keychain_account(provider), key.as_bytes())
        .map_err(|e| format!("Couldn't save the key in the Keychain: {e}"))
}

#[cfg(target_os = "macos")]
pub fn load_api_key(provider: Provider) -> Option<String> {
    let v = security_framework::passwords::get_generic_password("BetterPaint", keychain_account(provider)).ok()?;
    String::from_utf8(v).ok().filter(|k| !k.is_empty())
}

#[cfg(target_os = "macos")]
pub fn delete_api_key(provider: Provider) {
    let _ = security_framework::passwords::delete_generic_password("BetterPaint", keychain_account(provider));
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
pub fn validate_api_key(provider: Provider, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.len() < 20 || key.chars().any(char::is_whitespace) {
        return Err("That doesn't look like an API key.".into());
    }
    match provider {
        Provider::Claude => {
            if !key.starts_with("sk-ant-") {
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
        Provider::OpenAI => {
            if !key.starts_with("sk-") || key.starts_with("sk-ant-") {
                return Err("That doesn't look like an OpenAI API key (they start with sk-).".into());
            }
            let auth = format!("Bearer {key}");
            let r = crate::net::request("GET", "https://api.openai.com/v1/models", &[("Authorization", &auth)], None)?;
            if r.status == 200 {
                Ok(())
            } else {
                Err(openai_error(r.status, &r.body))
            }
        }
    }
}

// ---------------------------------------------------------------- OpenAI (API key)

/// OpenAI's flagship model (Responses API, image input + structured outputs).
const OPENAI_MODEL: &str = "gpt-6.2-astra";

fn openai_error(status: u32, body: &[u8]) -> String {
    let msg = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or_default();
    match status {
        401 => "Your OpenAI API key was rejected. Paste a valid key in Settings.".into(),
        403 => format!("This OpenAI key isn't allowed to do that. {msg}"),
        429 => format!("OpenAI rate limit or quota reached. {msg}"),
        500..=599 => "OpenAI is having trouble right now. Try again in a moment.".into(),
        _ => format!("OpenAI API error {status}. {msg}"),
    }
}

fn run_openai(png: &[u8], key: &str, task: &Task) -> Result<serde_json::Value, String> {
    let schema: serde_json::Value = serde_json::from_str(task.schema()).map_err(|e| e.to_string())?;
    let body = serde_json::json!({
        "model": OPENAI_MODEL,
        "instructions": task.system(),
        "input": [{
            "role": "user",
            "content": [
                {"type": "input_text", "text": task.user_text()},
                {"type": "input_image", "image_url": format!("data:image/png;base64,{}", base64(png)), "detail": "high"}
            ]
        }],
        "reasoning": {"effort": "medium"},
        "max_output_tokens": 16000,
        "text": {"format": {"type": "json_schema", "name": "betterpaint_answer", "schema": schema, "strict": true}}
    });
    let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let auth = format!("Bearer {key}");
    let r = crate::net::request(
        "POST",
        "https://api.openai.com/v1/responses",
        &[("Authorization", &auth), ("Content-Type", "application/json")],
        Some(&bytes),
    )?;
    if r.status != 200 {
        return Err(openai_error(r.status, &r.body));
    }
    parse_openai_response(&r.body)
}

/// The structured-output object from a Responses API reply.
pub fn parse_openai_response(body: &[u8]) -> Result<serde_json::Value, String> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| "Unexpected reply from the OpenAI API.".to_string())?;
    if v.get("status").and_then(|s| s.as_str()) == Some("incomplete") {
        let why = v.pointer("/incomplete_details/reason").and_then(|r| r.as_str()).unwrap_or("unknown");
        return Err(if why == "max_output_tokens" {
            "ChatGPT's answer was too long and got cut off. Try a narrower question.".into()
        } else {
            format!("ChatGPT didn't finish its answer ({why}).")
        });
    }
    let mut text = String::new();
    for item in v.get("output").and_then(|o| o.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        if item.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        for part in item.get("content").and_then(|c| c.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
            match part.get("type").and_then(|t| t.as_str()) {
                Some("output_text") => text.push_str(part.get("text").and_then(|t| t.as_str()).unwrap_or("")),
                Some("refusal") => return Err("ChatGPT declined to answer about this selection.".into()),
                _ => {}
            }
        }
    }
    serde_json::from_str::<serde_json::Value>(text.trim())
        .ok()
        .filter(|j| j.is_object())
        .ok_or_else(|| "ChatGPT's answer wasn't in the expected format.".into())
}

// ---------------------------------------------------------------- Codex (ChatGPT subscription)

/// The Codex CLI (`codex`), which signs in with a ChatGPT plan.
pub fn find_codex() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["codex.exe", "codex.cmd"] } else { &["codex"] };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for n in names {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(a) = std::env::var_os("APPDATA") {
        extra.push(PathBuf::from(a).join("npm").join("codex.cmd"));
    }
    if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = PathBuf::from(h);
        extra.push(h.join(".local").join("bin").join(if cfg!(windows) { "codex.exe" } else { "codex" }));
        extra.push(h.join(".codex").join("bin").join(if cfg!(windows) { "codex.exe" } else { "codex" }));
    }
    if let Some(h) = std::env::var_os("HOME") {
        extra.push(PathBuf::from(h).join(".npm-global/bin/codex"));
    }
    extra.push(PathBuf::from("/opt/homebrew/bin/codex"));
    extra.push(PathBuf::from("/usr/local/bin/codex"));
    extra.into_iter().find(|p| p.is_file())
}

/// `codex login status` (exit code 0 = signed in).
pub fn codex_status() -> CliStatus {
    let Some(exe) = find_codex() else { return CliStatus::default() };
    let mut st = CliStatus { installed: true, ..Default::default() };
    let mut cmd = Command::new(exe);
    cmd.args(["login", "status"]).current_dir(std::env::temp_dir()).stdin(Stdio::null());
    hide_window(&mut cmd);
    if let Ok(o) = cmd.output() {
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        st.logged_in = o.status.success() && !text.to_ascii_lowercase().contains("not logged in");
        let lower = text.to_ascii_lowercase();
        st.method = if lower.contains("chatgpt") {
            "ChatGPT".into()
        } else if lower.contains("api key") {
            "API key".into()
        } else {
            String::new()
        };
    }
    st
}

/// Open Codex's browser sign-in ("Sign in with ChatGPT") in its own terminal window.
pub fn codex_login(win: crate::bg::Win) {
    crate::bg::spawn(win, move || {
        if let Some(exe) = find_codex() {
            run_in_terminal(&exe, &["login"], || codex_status().logged_in);
        }
        crate::bg::Event::Codex(codex_status())
    });
}

/// Run a CLI's interactive sign-in where the user can see it (a console window on Windows,
/// Terminal on macOS) and return once it's done (or `done()` reports success).
#[cfg(windows)]
fn run_in_terminal(exe: &std::path::Path, args: &[&str], _done: impl Fn() -> bool) {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    new_console(&mut cmd);
    if let Ok(mut child) = cmd.spawn() {
        let _ = child.wait();
    }
}

#[cfg(target_os = "macos")]
fn run_in_terminal(exe: &std::path::Path, args: &[&str], done: impl Fn() -> bool) {
    use std::os::unix::fs::PermissionsExt;
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let script = std::env::temp_dir().join(format!("betterpaint-signin-{}.command", std::process::id()));
    let line = std::iter::once(q(&exe.to_string_lossy())).chain(args.iter().map(|a| q(a))).collect::<Vec<_>>().join(" ");
    let body = format!("#!/bin/zsh\nexport PATH={}\n{line}\necho\necho 'You can close this window.'\n", q(&cli_path()));
    if std::fs::write(&script, body).is_err() {
        return;
    }
    let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700));
    if Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&script).status().is_err() {
        return;
    }
    // Terminal runs it on its own; wait (up to 10 minutes) until the sign-in shows up.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(600) {
        std::thread::sleep(Duration::from_secs(3));
        if done() {
            break;
        }
    }
    let _ = std::fs::remove_file(&script);
}

/// Answer through `codex exec` (non-interactive, read-only sandbox, image attached).
fn run_codex(png: &[u8], task: &Task) -> Result<serde_json::Value, String> {
    let exe = find_codex().ok_or("The Codex CLI isn't installed. Install it and sign in with ChatGPT (see Settings).")?;
    let dir = std::env::temp_dir().join(format!("betterpaint-codex-{}-{}", std::process::id(), crate::library::now()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let cleanup = |d: &PathBuf| {
        let _ = std::fs::remove_dir_all(d);
    };
    let img = dir.join("selection.png");
    let schema = dir.join("schema.json");
    let out = dir.join("answer.json");
    std::fs::write(&img, png).map_err(|e| e.to_string())?;
    std::fs::write(&schema, task.schema()).map_err(|e| e.to_string())?;
    let prompt = format!(
        "{}\n\n{}\n\nThe image is attached. Answer directly from it: do not run commands, read files or browse. \
Reply with only the JSON object described by the output schema.",
        task.system(),
        task.user_text()
    );
    let mut cmd = Command::new(exe);
    cmd.arg("exec")
        .arg("--skip-git-repo-check")
        .args(["--sandbox", "read-only"])
        .arg("--image")
        .arg(&img)
        .arg("--output-schema")
        .arg(&schema)
        .arg("--output-last-message")
        .arg(&out)
        .arg("-")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start Codex: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let (status, _stdout, stderr) = wait_with_timeout(child, Duration::from_secs(180))?;
    let answer = std::fs::read_to_string(&out).unwrap_or_default();
    cleanup(&dir);
    if !status {
        let detail = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("").to_string();
        let lower = detail.to_ascii_lowercase();
        if lower.contains("login") || lower.contains("logged in") || lower.contains("auth") {
            return Err("Codex isn't signed in. Open Settings and click Sign in with ChatGPT.".into());
        }
        return Err(format!("Codex couldn't answer. {detail}"));
    }
    let t = answer.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t).trim_end_matches("```").trim();
    serde_json::from_str::<serde_json::Value>(t)
        .ok()
        .filter(|j| j.is_object())
        .ok_or_else(|| "ChatGPT's answer wasn't in the expected format.".into())
}

/// Wait for a child with a timeout; returns (success, stdout, stderr).
fn wait_with_timeout(mut child: std::process::Child, limit: Duration) -> Result<(bool, String, String), String> {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = stdout.as_mut() {
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                return Err("The AI took too long to answer. Try a smaller selection.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok((ok, out_t.join().unwrap_or_default(), err_t.join().unwrap_or_default()))
}

/// Prepare a background CLI run: no console window on Windows.
#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}
/// Prepare a background CLI run: apps started from the Dock get a bare PATH, so add the places
/// where Homebrew, npm and the CLI installers put things (Node-based CLIs need `node`).
#[cfg(target_os = "macos")]
fn hide_window(cmd: &mut Command) {
    cmd.env("PATH", cli_path());
}

#[cfg(target_os = "macos")]
fn cli_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut dirs: Vec<String> = [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin", ".codex/bin"]
        .iter()
        .map(|d| format!("{home}/{d}"))
        .collect();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"].iter().map(|s| s.to_string()));
    if let Ok(p) = std::env::var("PATH") {
        dirs.extend(p.split(':').map(String::from));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.is_empty() && seen.insert(d.clone()));
    dirs.join(":")
}

#[cfg(windows)]
fn new_console(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NEW_CONSOLE);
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
pub fn claude_status() -> CliStatus {
    let Some(exe) = find_claude() else { return CliStatus::default() };
    let mut cmd = Command::new(exe);
    cmd.args(["auth", "status", "--json"]).current_dir(std::env::temp_dir()).stdin(Stdio::null());
    hide_window(&mut cmd);
    let out = cmd.output();
    let mut st = CliStatus { installed: true, ..Default::default() };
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
            run_in_terminal(&exe, &["auth", "login", "--claudeai"], || claude_status().logged_in);
        }
        crate::bg::Event::Claude(claude_status())
    });
}

pub fn find_claude() -> Option<PathBuf> {
    let name = if cfg!(windows) { "claude.exe" } else { "claude" };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let mut candidates = vec![home.join(".local").join("bin").join(name)];
    if !cfg!(windows) {
        candidates.extend([
            home.join(".claude/local/claude"),
            home.join(".npm-global/bin/claude"),
            home.join(".bun/bin/claude"),
            PathBuf::from("/opt/homebrew/bin/claude"),
            PathBuf::from("/usr/local/bin/claude"),
        ]);
    }
    candidates.into_iter().find(|p| p.is_file())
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
        "Claude Code isn't installed (the claude command wasn't found). Install it from claude.com/code and sign in, then try again.",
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
    let mut cmd = Command::new(exe);
    cmd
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
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start Claude Code: {e}"))?;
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
        assert!(validate_api_key(Provider::Claude, "hello").is_err());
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
    fn parses_openai_responses() {
        let ok = br##"{"status":"completed","output":[{"type":"reasoning","summary":[]},{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"{\"reply\":\"x = 4\",\"drawing\":[{\"kind\":\"text\",\"points\":[{\"x\":350,\"y\":55}],\"text\":\"x = 4\",\"color\":\"#4ADE80\",\"size\":40}]}","annotations":[]}]}]}"##;
        let v = parse_openai_response(ok).unwrap();
        let task = Task::Ask { question: "q".into(), img_w: 400, img_h: 120, pad: 24 };
        let Answer::Ask(a) = task.parse(&v).unwrap() else { panic!() };
        assert_eq!(a.reply, "x = 4");
        assert_eq!(a.drawing[0].points, vec![(350.0, 55.0)], "{{x,y}} points parse");
        let refusal = br#"{"status":"completed","output":[{"type":"message","content":[{"type":"refusal","refusal":"no"}]}]}"#;
        assert!(parse_openai_response(refusal).unwrap_err().contains("declined"));
        let cut = br#"{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"output":[]}"#;
        assert!(parse_openai_response(cut).unwrap_err().contains("cut off"));
        assert!(validate_api_key(Provider::OpenAI, "sk-ant-api03-xxxxxxxxxxxxxxxxxxxx").is_err());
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
