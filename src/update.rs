//! Version checks against GitHub releases, and in-place self-update.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::net;

/// GitHub repository that publishes releases (owner/name).
pub const REPO: &str = "ArtemChig/BetterPaint";
/// The release file this platform updates from.
#[cfg(windows)]
pub const ASSET: &str = "BetterPaint.exe";
#[cfg(target_os = "macos")]
pub const ASSET: &str = "BetterPaint-macOS.zip";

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

#[cfg(windows)]
fn exe_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    exe.parent().map(Path::to_path_buf).ok_or_else(|| "can't find the app folder".into())
}

/// Download the release and swap it in place of the running exe.
/// The running process keeps working; the next start (see `restart`) uses the new version.
#[cfg(windows)]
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

/// Start the (new) exe again, reopening `board` if there is one.
#[cfg(windows)]
pub fn restart(board: Option<&Path>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // current_exe() may now resolve to the renamed old file; launch the canonical name.
    let target = exe.parent().map(|d| d.join("BetterPaint.exe")).unwrap_or(exe);
    let mut cmd = std::process::Command::new(target);
    if let Some(b) = board {
        cmd.arg(b);
    }
    cmd.spawn().map_err(|e| format!("Couldn't restart: {e}"))?;
    Ok(())
}

/// Delete leftovers from earlier updates (ignores files still in use).
#[cfg(windows)]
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

// ---------------------------------------------------------------- macOS: swap the .app bundle

/// The BetterPaint.app this process runs from.
#[cfg(target_os = "macos")]
fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

#[cfg(target_os = "macos")]
fn stamp() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Download the release's zipped BetterPaint.app and put it in place of the running one.
#[cfg(target_os = "macos")]
pub fn download_and_swap(rel: &Release) -> Result<(), String> {
    use std::process::Command;
    let bundle = app_bundle().ok_or("BetterPaint isn't running from BetterPaint.app, so it can't update itself.")?;
    let dir = bundle.parent().ok_or("can't find the app folder")?.to_path_buf();
    let r = net::request("GET", &rel.download_url, &[("Accept", "application/octet-stream")], None)?;
    if r.status != 200 {
        return Err(format!("Download failed (HTTP {}).", r.status));
    }
    if r.body.len() < 100_000 || &r.body[..2] != b"PK" {
        return Err("The downloaded update doesn't look like the macOS app.".into());
    }
    let tmp = std::env::temp_dir().join(format!("betterpaint-update-{}", stamp()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = (|| {
        let zip = tmp.join("update.zip");
        std::fs::write(&zip, &r.body).map_err(|e| format!("Couldn't save the update: {e}"))?;
        let out = tmp.join("unpacked");
        let ok = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&out).status().map(|s| s.success()).unwrap_or(false);
        let new_app = out.join("BetterPaint.app");
        if !ok || !new_app.join("Contents").join("MacOS").is_dir() {
            return Err("Couldn't unpack the update.".to_string());
        }
        // Copy next to the current app (same disk), then swap the two with renames.
        let staged = dir.join(format!(".BetterPaint-update-{}.app", stamp()));
        let ok = Command::new("/usr/bin/ditto").arg(&new_app).arg(&staged).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(format!("Couldn't write to {} (is BetterPaint in Applications?).", dir.display()));
        }
        let old = dir.join(format!(".BetterPaint-old-{}.app", stamp()));
        std::fs::rename(&bundle, &old).map_err(|e| {
            let _ = std::fs::remove_dir_all(&staged);
            format!("Couldn't replace the app: {e}")
        })?;
        if let Err(e) = std::fs::rename(&staged, &bundle) {
            let _ = std::fs::rename(&old, &bundle);
            let _ = std::fs::remove_dir_all(&staged);
            return Err(format!("Couldn't replace the app: {e}"));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Open the (new) app again, reopening `board` if there is one.
#[cfg(target_os = "macos")]
pub fn restart(board: Option<&Path>) -> Result<(), String> {
    let bundle = app_bundle().ok_or("BetterPaint isn't running from BetterPaint.app")?;
    let mut cmd = std::process::Command::new("/usr/bin/open");
    cmd.arg("-n").arg(&bundle);
    if let Some(b) = board {
        cmd.arg("--args").arg(b);
    }
    cmd.spawn().map_err(|e| format!("Couldn't restart: {e}"))?;
    Ok(())
}

/// Delete app copies left over from earlier updates.
#[cfg(target_os = "macos")]
pub fn cleanup_old_versions() {
    let Some(dir) = app_bundle().and_then(|b| b.parent().map(Path::to_path_buf)) else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(".BetterPaint-old-") || name.starts_with(".BetterPaint-update-") {
            let _ = std::fs::remove_dir_all(e.path());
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
