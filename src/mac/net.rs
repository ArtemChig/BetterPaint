//! Tiny HTTPS client for macOS on top of /usr/bin/curl (always installed; uses the system's TLS
//! and proxy settings). Headers such as API keys go through a private config file instead of
//! the command line, so other processes can't read them from the process list.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

/// curl config-file string: "..." with backslash escapes.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<Response, String> {
    let mut cfg = String::new();
    cfg.push_str(&format!("url = {}\n", quote(url)));
    cfg.push_str(&format!("request = {}\n", quote(method)));
    cfg.push_str(&format!("user-agent = {}\n", quote(concat!("BetterPaint/", env!("CARGO_PKG_VERSION")))));
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", quote(&format!("{k}: {v}"))));
    }
    if body.is_some() {
        cfg.push_str("data-binary = \"@-\"\n");
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let cfg_path = std::env::temp_dir().join(format!("betterpaint-curl-{}-{stamp}.cfg", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&cfg_path)
            .map_err(|e| format!("Couldn't prepare the request: {e}"))?;
        f.write_all(cfg.as_bytes()).map_err(|e| format!("Couldn't prepare the request: {e}"))?;
    }
    let child = Command::new("/usr/bin/curl")
        .args(["-sS", "-L", "--connect-timeout", "20", "--max-time", "300", "-w", "%{stderr}\n%{http_code}", "-K"])
        .arg(&cfg_path)
        .stdin(if body.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&cfg_path);
            return Err(format!("Couldn't start curl: {e}"));
        }
    };
    if let (Some(b), Some(mut stdin)) = (body, child.stdin.take()) {
        let b = b.to_vec();
        // Write from another thread so a large body can't deadlock against a full stdout pipe.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&b);
        });
    }
    let out = child.wait_with_output();
    let _ = std::fs::remove_file(&cfg_path);
    let out = out.map_err(|e| format!("Network request failed: {e}"))?;
    let err = String::from_utf8_lossy(&out.stderr);
    let status = err.lines().last().and_then(|l| l.trim().parse::<u32>().ok()).unwrap_or(0);
    if !out.status.success() || status == 0 {
        let msg = err.lines().find(|l| l.starts_with("curl:")).unwrap_or("no connection").trim_start_matches("curl: ").to_string();
        return Err(format!("Couldn't reach {}: {msg}", url.split('/').nth(2).unwrap_or(url)));
    }
    Ok(Response { status, body: out.stdout })
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn config_strings_are_escaped() {
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(quote("no\nnewlines"), "\"nonewlines\"");
    }
}
