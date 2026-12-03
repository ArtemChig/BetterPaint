//! Per-user install / uninstall (no admin rights needed).
//! BetterPaint-Setup.exe (the same program under another name) copies itself to
//! %LOCALAPPDATA%\Programs\BetterPaint as BetterPaint.exe, adds a Start Menu shortcut,
//! registers itself in Settings > Apps and opens .bpaint boards.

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
pub fn install(desktop_shortcut: bool) -> Result<PathBuf, String> {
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
    register(&exe, desktop_shortcut)?;
    Ok(exe)
}

/// Start menu shortcut, "bett" in Win search, Settings > Apps entry, and .bpaint files.
fn register(exe: &Path, desktop_shortcut: bool) -> Result<(), String> {
    let dir = exe.parent().ok_or("bad install path")?;
    let size_kb = std::fs::metadata(exe).map(|m| m.len() / 1024).unwrap_or(0);
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$exe = {exe}
$dir = {dir}
function Add-Shortcut($lnk) {{
  $s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
  $s.TargetPath = $exe; $s.WorkingDirectory = $dir; $s.IconLocation = "$exe,0"
  $s.Description = 'BetterPaint - a better Paint for solving math problems'
  $s.Save()
}}
Add-Shortcut (Join-Path ([Environment]::GetFolderPath('Programs')) 'BetterPaint.lnk')
if ({desktop}) {{ Add-Shortcut (Join-Path ([Environment]::GetFolderPath('Desktop')) 'BetterPaint.lnk') }}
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
$cls = 'HKCU:\Software\Classes'
New-Item -Path "$cls\.bpaint" -Force | Out-Null
Set-ItemProperty -Path "$cls\.bpaint" -Name '(default)' -Value 'BetterPaint.Board'
New-Item -Path "$cls\BetterPaint.Board\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path "$cls\BetterPaint.Board" -Name '(default)' -Value 'BetterPaint board'
Set-ItemProperty -Path "$cls\BetterPaint.Board\shell\open\command" -Name '(default)' -Value ('"' + $exe + '" "%1"')
New-Item -Path "$cls\BetterPaint.Board\DefaultIcon" -Force | Out-Null
Set-ItemProperty -Path "$cls\BetterPaint.Board\DefaultIcon" -Name '(default)' -Value "$exe,0"
"#,
        exe = ps_quote(&exe.to_string_lossy()),
        dir = ps_quote(&dir.to_string_lossy()),
        desktop = if desktop_shortcut { "$true" } else { "$false" },
        ver = ps_quote(env!("CARGO_PKG_VERSION")),
        url = ps_quote(&crate::update::repo_url()),
        size = size_kb,
    );
    run_ps(&script)?;
    // Let Explorer pick up the .bpaint icon and "open with".
    unsafe {
        use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
    Ok(())
}

/// The version Settings > Apps shows for the installed copy.
fn registered_version() -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let key = crate::platform::wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterPaint");
    let name = crate::platform::wide("DisplayVersion");
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut len)
    };
    if r != 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// After a self-update, refresh the registration (new version number, .bpaint files for
/// copies installed before boards existed). Runs in the background at startup.
pub fn sync_registration() {
    if !is_installed_copy() || registered_version().as_deref() == Some(env!("CARGO_PKG_VERSION")) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let canonical = exe.parent().map(|d| d.join("BetterPaint.exe")).unwrap_or(exe);
        let _ = register(&canonical, false);
    }
}

/// BetterPaint-Setup.exe: a small install dialog, then start the installed app.
pub fn run_setup() {
    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::Controls::{
        TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDCBF_CANCEL_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_COMMAND_LINKS,
    };
    let w = crate::platform::wide;
    let v = env!("CARGO_PKG_VERSION");
    let existing = installed_exe().filter(|p| p.exists());
    let title = w("BetterPaint Setup");
    let main = w(&if existing.is_some() { format!("Update BetterPaint to {v}") } else { format!("Install BetterPaint {v}") });
    let content = w(
        "A better Paint for solving math problems, with AI that can check your work.\n\n\
Installs for your Windows account only (no admin rights needed). Afterwards press Win, type \u{201c}bett\u{201d} and hit Enter to open it. \
BetterPaint updates itself from GitHub, and your .bpaint boards open with it.",
    );
    let install_label = w(if existing.is_some() { "Update\nKeeps your boards and settings." } else { "Install\nInstalls BetterPaint and opens it." });
    let desktop = w("Also put a shortcut on the desktop");
    let buttons = [TASKDIALOG_BUTTON { nButtonID: 100, pszButtonText: install_label.as_ptr() }];
    type TaskDialogIndirect = unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> i32;
    let (mut button, mut checked): (i32, BOOL) = (0, 0);
    let shown = unsafe {
        let lib = LoadLibraryW(w("comctl32.dll").as_ptr());
        match GetProcAddress(lib, c"TaskDialogIndirect".as_ptr() as *const u8) {
            Some(f) => {
                let f: TaskDialogIndirect = std::mem::transmute(f);
                let mut cfg: TASKDIALOGCONFIG = std::mem::zeroed();
                cfg.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
                cfg.hInstance = GetModuleHandleW(std::ptr::null());
                cfg.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_USE_COMMAND_LINKS;
                cfg.dwCommonButtons = TDCBF_CANCEL_BUTTON;
                cfg.pszWindowTitle = title.as_ptr();
                cfg.Anonymous1.pszMainIcon = 1 as _; // the app icon
                cfg.pszMainInstruction = main.as_ptr();
                cfg.pszContent = content.as_ptr();
                cfg.cButtons = buttons.len() as u32;
                cfg.pButtons = buttons.as_ptr();
                cfg.nDefaultButton = 100;
                cfg.pszVerificationText = desktop.as_ptr();
                if std::env::var_os("BP_SETUP_SNAPSHOT").is_some() {
                    cfg.dwFlags |= windows_sys::Win32::UI::Controls::TDF_CALLBACK_TIMER;
                    cfg.pfCallback = Some(snapshot_callback);
                }
                f(&cfg, &mut button, std::ptr::null_mut(), &mut checked) >= 0
            }
            None => false,
        }
    };
    if !shown {
        // No modern dialogs available (no app manifest): fall back to a message box.
        let msg = format!("Install BetterPaint {v}?\n\nIt installs for your account only and adds BetterPaint to the Start menu.");
        if !crate::platform::confirm(std::ptr::null_mut(), &msg) {
            return;
        }
        button = 100;
    }
    if button != 100 {
        return;
    }
    match install(checked != 0) {
        Ok(exe) => {
            if let Err(e) = Command::new(&exe).spawn() {
                crate::platform::error_box(std::ptr::null_mut(), &format!("BetterPaint is installed, but couldn't start: {e}"));
            }
        }
        Err(e) => crate::platform::error_box(std::ptr::null_mut(), &format!("Setup failed: {e}")),
    }
}

/// Test hook (BP_SETUP_SNAPSHOT=out.png): save a picture of the setup dialog, then cancel it.
unsafe extern "system" fn snapshot_callback(hwnd: windows_sys::Win32::Foundation::HWND, msg: i32, wp: usize, _lp: isize, _data: isize) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SendMessageW};
    const TDN_TIMER: i32 = 4;
    const TDM_CLICK_BUTTON: u32 = 0x0400 + 102;
    if msg != TDN_TIMER || wp < 700 {
        return 0;
    }
    let mut r = std::mem::zeroed();
    GetWindowRect(hwnd, &mut r);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let screen = GetDC(std::ptr::null_mut());
    let mem = CreateCompatibleDC(screen);
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    let old = SelectObject(mem, dib);
    BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
    GdiFlush();
    let px: Vec<u32> = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).iter().map(|p| p | 0xFF00_0000).collect();
    if let Some(out) = std::env::var_os("BP_SETUP_SNAPSHOT") {
        let _ = crate::platform::save_png(Path::new(&out), w, h, &px);
    }
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
    ReleaseDC(std::ptr::null_mut(), screen);
    SendMessageW(hwnd, TDM_CLICK_BUTTON, 2 /* IDCANCEL */, 0);
    0
}

/// Started as BetterPaint-Setup.exe (or with --setup)?
pub fn is_setup_exe() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
        .is_some_and(|n| n.contains("setup"))
}

/// Remove the shortcut, registry entries and settings; the folder is deleted after we exit.
pub fn uninstall() -> Result<(), String> {
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    let script = r#"
Remove-Item (Join-Path ([Environment]::GetFolderPath('Programs')) 'BetterPaint.lnk') -Force -ErrorAction SilentlyContinue
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'BetterPaint.lnk'
if (Test-Path $desk) { $t = (New-Object -ComObject WScript.Shell).CreateShortcut($desk).TargetPath; if ($t -like '*\BetterPaint\BetterPaint.exe') { Remove-Item $desk -Force } }
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\BetterPaint.exe' -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterPaint' -Recurse -Force -ErrorAction SilentlyContinue
if ((Get-ItemProperty 'HKCU:\Software\Classes\.bpaint' -ErrorAction SilentlyContinue).'(default)' -eq 'BetterPaint.Board') { Remove-Item 'HKCU:\Software\Classes\.bpaint' -Recurse -Force }
Remove-Item 'HKCU:\Software\Classes\BetterPaint.Board' -Recurse -Force -ErrorAction SilentlyContinue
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
