//! Version checks against GitHub releases, and in-place self-update.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::net;

/// GitHub repository that publishes releases (owner/name).
pub const REPO: &str = "ArtemChig/BetterPaint";
pub const ASSET: &str = "BetterPaint.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub download_url: String,
    pub page_url: String,
}

static PRETEND: OnceLock<String> = OnceLock::new();

/// For testing updates: run as if this were an older version.
pub fn pretend_version(v: String) {
    let _ = PRETEND.set(v);
}

pub fn current_version() -> &'static str {
    PRETEND.get().map(|s| s.as_str()).unwrap_or(env!("CARGO_PKG_VERSION"))
}

pub fn repo_url() -> String {
    format!("https://github.com/{REPO}")
}

/// "v1.2.3" / "1.2" -> (1, 2, 3)
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>());
    let a = it.next()?.ok()?;
    let b = it.next().unwrap_or(Ok(0)).ok()?;
    let c = it.next().unwrap_or(Ok(0)).ok()?;
    Some((a, b, c))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Ask GitHub for the latest release. Ok(Some) only when it is newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let r = net::request(
        "GET",
        &url,
        &[("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2022-11-28")],
        None,
    )?;
    if r.status == 404 {
        return Ok(None); // no releases published yet
    }
    if r.status != 200 {
        return Err(format!("GitHub answered {} while checking for updates.", r.status));
    }
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|_| "Unexpected reply from GitHub.".to_string())?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("");
    if !is_newer(tag, current_version()) {
        return Ok(None);
    }
    let asset = v
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|a| a.iter().find(|x| x.get("name").and_then(|n| n.as_str()) == Some(ASSET)))
        .and_then(|x| x.get("browser_download_url"))
        .and_then(|u| u.as_str())
        .ok_or_else(|| format!("Release {tag} has no {ASSET} to download."))?;
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        download_url: asset.to_string(),
        page_url: v.get("html_url").and_then(|u| u.as_str()).unwrap_or_default().to_string(),
    }))
}

fn exe_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    exe.parent().map(Path::to_path_buf).ok_or_else(|| "can't find the app folder".into())
}

/// Download the release and swap it in place of the running exe.
/// The running process keeps working; the next start (see `restart`) uses the new version.
pub fn download_and_swap(rel: &Release) -> Result<(), String> {
    let r = net::request("GET", &rel.download_url, &[("Accept", "application/octet-stream")], None)?;
    if r.status != 200 {
        return Err(format!("Download failed (HTTP {}).", r.status));
    }
    if r.body.len() < 100_000 || &r.body[..2] != b"MZ" {
        return Err("The downloaded update doesn't look like a Windows program.".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe_dir()?;
    let new = dir.join("BetterPaint.new.exe");
    std::fs::write(&new, &r.body).map_err(|e| format!("Couldn't save the update: {e}"))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let old = dir.join(format!("BetterPaint.old-{stamp}.exe"));
    std::fs::rename(&exe, &old).map_err(|e| format!("Couldn't replace the app: {e}"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Couldn't replace the app: {e}"));
    }
    Ok(())
}

/// Start the (new) exe again, asking it to restore the stashed canvas.
pub fn restart() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // current_exe() may now resolve to the renamed old file; launch the canonical name.
    let target = exe.parent().map(|d| d.join("BetterPaint.exe")).unwrap_or(exe);
    std::process::Command::new(target).arg("--restore").spawn().map_err(|e| format!("Couldn't restart: {e}"))?;
    Ok(())
}

/// Delete leftovers from earlier updates (ignores files still in use).
pub fn cleanup_old_versions() {
    let Ok(dir) = exe_dir() else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("betterpaint.old-") && name.ends_with(".exe") || name == "betterpaint.new.exe" {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.4"), Some((1, 4, 0)));
        assert_eq!(parse_version("v2.0.0-beta.1"), Some((2, 0, 0)));
        assert_eq!(parse_version("nope"), None);
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.0", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }
}
