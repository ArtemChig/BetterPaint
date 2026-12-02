//! Per-user self-install / uninstall (no admin rights needed).
//! The downloaded BetterPaint.exe copies itself to %LOCALAPPDATA%\Programs\BetterPaint, adds a
//! Start Menu shortcut, and registers itself in Settings > Apps.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs").join("BetterPaint"))
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join("BetterPaint.exe"))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase();
    norm(a) == norm(b)
}

/// Running from the install folder?
pub fn is_installed_copy() -> bool {
    match (std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)), install_dir()) {
        (Some(a), Some(b)) => same_dir(&a, &b),
        _ => false,
    }
}

/// A build straight out of `cargo` (never offer to install those).
pub fn is_dev_build() -> bool {
    std::env::current_exe().map(|p| p.to_string_lossy().to_ascii_lowercase().contains("\\target\\")).unwrap_or(false)
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Run a PowerShell script without a console window.
fn run_ps(script: &str) -> Result<(), String> {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let enc = crate::ai::base64(&utf16);
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &enc])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Couldn't run PowerShell: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Setup step failed (PowerShell exit code {:?}).", status.code()))
    }
}

/// Copy this exe into the install folder and register it. Returns the installed exe path.
pub fn install() -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let exe = dir.join("BetterPaint.exe");
    if !is_installed_copy() && std::fs::copy(&src, &exe).is_err() {
        // The installed copy is running: move it aside (allowed for running exes) and retry.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        std::fs::rename(&exe, dir.join(format!("BetterPaint.old-{stamp}.exe")))
            .map_err(|e| format!("Couldn't update the installed copy: {e}"))?;
        std::fs::copy(&src, &exe).map_err(|e| format!("Couldn't copy BetterPaint: {e}"))?;
    }
    let _ = std::fs::remove_file(dir.join("uninstall.ps1")); // from older script-based installs
    let size_kb = std::fs::metadata(&exe).map(|m| m.len() / 1024).unwrap_or(0);
    let exe_s = exe.to_string_lossy().to_string();
    let dir_s = dir.to_string_lossy().to_string();
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$exe = {exe}
$dir = {dir}
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'BetterPaint.lnk'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$s.TargetPath = $exe; $s.WorkingDirectory = $dir; $s.IconLocation = "$exe,0"
$s.Description = 'BetterPaint - a better Paint for solving math problems'
$s.Save()
$ap = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\BetterPaint.exe'
New-Item -Path $ap -Force | Out-Null
Set-ItemProperty -Path $ap -Name '(default)' -Value $exe
Set-ItemProperty -Path $ap -Name 'Path' -Value $dir
$un = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterPaint'
New-Item -Path $un -Force | Out-Null
Set-ItemProperty -Path $un -Name 'DisplayName' -Value 'BetterPaint'
Set-ItemProperty -Path $un -Name 'DisplayVersion' -Value {ver}
Set-ItemProperty -Path $un -Name 'Publisher' -Value 'BetterPaint'
Set-ItemProperty -Path $un -Name 'DisplayIcon' -Value "$exe,0"
Set-ItemProperty -Path $un -Name 'InstallLocation' -Value $dir
Set-ItemProperty -Path $un -Name 'URLInfoAbout' -Value {url}
Set-ItemProperty -Path $un -Name 'UninstallString' -Value ('"' + $exe + '" --uninstall')
Set-ItemProperty -Path $un -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -Path $un -Name 'NoRepair' -Value 1 -Type DWord
Set-ItemProperty -Path $un -Name 'EstimatedSize' -Value {size} -Type DWord
"#,
        exe = ps_quote(&exe_s),
        dir = ps_quote(&dir_s),
        ver = ps_quote(env!("CARGO_PKG_VERSION")),
        url = ps_quote(&crate::update::repo_url()),
        size = size_kb,
    );
    run_ps(&script)?;
    Ok(exe)
}

/// Remove the shortcut, registry entries and settings; the folder is deleted after we exit.
pub fn uninstall() -> Result<(), String> {
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    let script = r#"
Remove-Item (Join-Path ([Environment]::GetFolderPath('Programs')) 'BetterPaint.lnk') -Force -ErrorAction SilentlyContinue
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\BetterPaint.exe' -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterPaint' -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $env:APPDATA 'BetterPaint') -Recurse -Force -ErrorAction SilentlyContinue
"#;
    run_ps(script)?;
    // Delete the install folder (including this exe) once this process has exited.
    let cmd = format!("ping -n 3 127.0.0.1 > nul & rmdir /s /q \"{}\"", dir.display());
    Command::new("cmd.exe")
        .args(["/c", &cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Couldn't schedule folder removal: {e}"))?;
    Ok(())
}
