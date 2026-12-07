#![cfg_attr(windows, windows_subsystem = "windows")]
//! BetterPaint — a fast, infinite, dark-themed paint app for Windows and macOS.

mod ai;
mod app;
mod bg;
mod board;
mod canvas;
mod gfx;
#[cfg_attr(target_os = "macos", path = "mac/install.rs")]
mod install;
mod library;
#[cfg(target_os = "macos")]
mod mac;
#[cfg_attr(target_os = "macos", path = "mac/net.rs")]
mod net;
mod platform;
mod render;
mod session;
mod settings;
mod transform;
mod ui;
mod update;

use std::cell::RefCell;
use std::path::PathBuf;
#[cfg(windows)]
use std::ptr::null;
use std::ptr::null_mut;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, RECT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
#[cfg(windows)]
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::*;
#[cfg(target_os = "macos")]
use crate::mac::w32::*;

use app::{App, Deferred};
#[cfg(windows)]
use app::{Out, BG, WM_APP_OPEN};
use platform::Answer;
#[cfg(windows)]
use platform::{wide, Settings};

thread_local! {
    static APP: RefCell<Option<Box<App>>> = const { RefCell::new(None) };
}

/// Run `f` with the app, unless it is already borrowed (re-entrant message) or not created yet.
pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| match c.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(|a| f(a)),
        Err(_) => None,
    })
}

/// Install the app object (the macOS shell does this once its window exists).
#[cfg(target_os = "macos")]
pub(crate) fn set_app(app: Box<App>) {
    APP.with(|c| *c.borrow_mut() = Some(app));
}

#[cfg(windows)]
fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

#[cfg(windows)]
pub fn ms_since_process_start() -> f64 {
    unsafe {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut c, mut e, mut k, mut u, mut now) = (z, z, z, z, z);
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        GetSystemTimePreciseAsFileTime(&mut now);
        (ft(now).saturating_sub(ft(c))) as f64 / 10_000.0
    }
}

/// Milliseconds since the process started (startup-time tests).
#[cfg(target_os = "macos")]
pub fn ms_since_process_start() -> f64 {
    mac::shell::started().elapsed().as_secs_f64() * 1000.0
}

/// Dark colors for the "/" question box (a native edit control). Handled outside the app
/// borrow because the edit control asks for them while it paints, at any time.
#[cfg(windows)]
fn edit_colors(hdc: windows_sys::Win32::Graphics::Gdi::HDC) -> LRESULT {
    use std::sync::OnceLock;
    use windows_sys::Win32::Graphics::Gdi::{SetBkColor, SetTextColor};
    static BRUSH: OnceLock<usize> = OnceLock::new();
    let rgb = |c: u32| ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
    let brush = *BRUSH.get_or_init(|| unsafe { CreateSolidBrush(rgb(app::INPUT_BG)) as usize });
    unsafe {
        SetTextColor(hdc, rgb(app::TEXT));
        SetBkColor(hdc, rgb(app::INPUT_BG));
    }
    brush as LRESULT
}

#[cfg(windows)]
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CTLCOLOREDIT {
        return edit_colors(wp as _);
    }
    match with_app(|a| a.handle(msg, wp, lp)) {
        Some(Out::Ret(v)) => v,
        Some(Out::Defer(d, v)) => {
            run_deferred(hwnd, d);
            v
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Actions that show modal UI or resize the window run outside the app borrow.
pub(crate) fn run_deferred(hwnd: HWND, d: Deferred) {
    match d {
        Deferred::SetPos(r) => unsafe {
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        },
        Deferred::Save(as_) => {
            save_flow(hwnd, as_);
        }
        Deferred::Export => export_flow(hwnd),
        Deferred::Open => {
            // From the Library an image starts a new board; on a board it is pasted in.
            let from_library = with_app(|a| a.lib_open).unwrap_or(false);
            if let Some(p) = platform::open_dialog(hwnd) {
                if board::is_board_path(&p) {
                    open_board_flow(hwnd, p);
                } else if !from_library || confirm_leave(hwnd) {
                    if let Some(Err(e)) = with_app(|a| a.open_path(p, from_library)) {
                        platform::error_box(hwnd, &e);
                    }
                }
            }
        }
        Deferred::OpenBoard(p) => open_board_flow(hwnd, p),
        Deferred::New => {
            if confirm_leave(hwnd) {
                with_app(|a| a.new_doc());
            }
        }
        Deferred::Close => {
            if confirm_leave(hwnd) {
                unsafe { DestroyWindow(hwnd) };
            }
        }
        Deferred::RestartForUpdate => {
            if confirm_leave(hwnd) {
                let board = with_app(|a| a.file_path.clone()).flatten();
                match update::restart(board.as_deref()) {
                    Ok(()) => unsafe {
                        DestroyWindow(hwnd);
                    },
                    Err(e) => platform::error_box(hwnd, &format!("The update is installed. Restart BetterPaint to use it.\n\n{e}")),
                }
            } else {
                platform::info_box(hwnd, "The update is installed and will be used the next time you open BetterPaint.");
            }
        }
        Deferred::Message(s) => platform::error_box(hwnd, &s),
        Deferred::About => platform::info_box(
            hwnd,
            &format!(
                "BetterPaint {}

A better Paint for solving math problems, with your Claude or ChatGPT built in.

{}",
                update::current_version(),
                update::repo_url()
            ),
        ),
    }
    with_app(|a| a.invalidate());
}

/// Before leaving the current board (new board, other board, close, update): a board that has
/// a file is saved automatically (unless autosave is off); otherwise ask like Paint/Photoshop.
/// Returns false to stay.
fn confirm_leave(hwnd: HWND) -> bool {
    let Some((autosave, has_file)) = with_app(|a| (a.autosave, a.file_path.is_some())) else { return true };
    if autosave && has_file {
        if let Some(Err(e)) = with_app(|a| a.autosave_now()) {
            return platform::confirm(hwnd, &format!("Couldn't save this board ({e}).\n\nContinue anyway? Unsaved changes will be lost."));
        }
    }
    let Some((need, name)) = with_app(|a| (a.needs_save_prompt(), a.doc_name())) else { return true };
    if !need {
        return true;
    }
    match platform::ask_save(hwnd, &name) {
        Answer::Yes => save_flow(hwnd, false),
        Answer::No => true,
        Answer::Cancel => false,
    }
}

fn open_board_flow(hwnd: HWND, p: PathBuf) {
    if with_app(|a| a.is_current_board(&p)) == Some(true) {
        with_app(|a| a.close_library());
        return;
    }
    if confirm_leave(hwnd) {
        if let Some(Err(e)) = with_app(|a| a.open_board(&p)) {
            platform::error_box(hwnd, &e);
        }
    }
}

/// Ctrl+S (or Ctrl+Shift+S with `choose`): save the board as a .bpaint file.
fn save_flow(hwnd: HWND, choose: bool) -> bool {
    let Some((has, path, name)) = with_app(|a| {
        a.commit_floating();
        (a.has_content(), a.file_path.clone(), a.doc_name())
    }) else {
        return false;
    };
    if !has && path.is_none() {
        platform::info_box(hwnd, "The board is empty \u{2014} nothing to save yet.");
        return false;
    }
    let target = match (choose, path) {
        (false, Some(p)) => p,
        // Never saved (or Save As): ask where, starting in Documents\BetterPaint (or next to
        // the board's current file).
        (_, current) => {
            let dir = current.as_deref().and_then(|p| p.parent()).map(|d| d.to_path_buf()).unwrap_or_else(platform::boards_dir);
            let suggested = if current.is_some() {
                name
            } else {
                board::name_of(&board::unused_path(&platform::boards_dir(), "Board"))
            };
            match platform::save_board_dialog(hwnd, &suggested, &dir) {
                Some(p) => p,
                None => return false,
            }
        }
    };
    match with_app(|a| a.save_board_to(&target)) {
        Some(Ok(())) => {
            with_app(|a| a.show_toast(format!("Saved {}", target.display()), false));
            true
        }
        Some(Err(e)) => {
            platform::error_box(hwnd, &e);
            false
        }
        None => false,
    }
}

/// Ctrl+E: export the board as a PNG.
fn export_flow(hwnd: HWND) {
    let Some((has, name)) = with_app(|a| {
        a.commit_floating();
        (a.has_content(), a.doc_name())
    }) else {
        return;
    };
    if !has {
        platform::info_box(hwnd, "The board is empty \u{2014} nothing to export.");
        return;
    }
    if let Some(p) = platform::save_dialog(hwnd, &format!("{name}.png")) {
        if let Some(Err(e)) = with_app(|a| a.export_png(&p)) {
            platform::error_box(hwnd, &e);
        }
    }
}

#[cfg(windows)]
fn default_rect() -> RECT {
    let mut wa = RECT { left: 0, top: 0, right: 1280, bottom: 800 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) };
    let (ww, wh) = (wa.right - wa.left, wa.bottom - wa.top);
    let (w, h) = ((ww as f32 * 0.8) as i32, (wh as f32 * 0.85) as i32);
    let x = wa.left + (ww - w) / 2;
    let y = wa.top + (wh - h) / 2;
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// First run of a downloaded copy: offer to install. Returns true if the installed copy took over.
#[cfg(windows)]
fn offer_install(settings: &mut Settings) -> bool {
    if install::is_installed_copy()
        || install::is_dev_build()
        || !settings.install_prompt
        || install::installed_exe().is_some_and(|p| p.exists())
    {
        return false;
    }
    let msg = "Install BetterPaint?\n\n\
Yes: add it to the Start menu (press Win, type \u{201c}bett\u{201d}, Enter) and keep it up to date.\n\
No: just run it from here this time.";
    match platform::ask_yes_no_cancel(null_mut(), msg) {
        Answer::Yes => match install::install(false) {
            Ok(exe) => std::process::Command::new(exe).spawn().is_ok(),
            Err(e) => {
                platform::error_box(null_mut(), &format!("Install failed: {e}\n\nBetterPaint will run from here instead."));
                false
            }
        },
        Answer::No => {
            settings.install_prompt = false;
            settings.save();
            false
        }
        Answer::Cancel => std::process::exit(0),
    }
}

#[cfg(target_os = "macos")]
fn main() {
    mac::shell::run();
}

#[cfg(windows)]
fn main() {
    if install::is_setup_exe() || std::env::args().any(|a| a == "--setup") {
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        install::run_setup();
        return;
    }
    let mut startup_test: Option<PathBuf> = None;
    let mut file_arg: Option<PathBuf> = None;
    let mut restore = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--startup-test") => startup_test = args.next().map(PathBuf::from),
            Some("--restore") => restore = true,
            Some("--pretend-version") => {
                if let Some(v) = args.next() {
                    update::pretend_version(v.to_string_lossy().into_owned());
                }
            }
            Some("--install") => {
                // Silent install (used by install.ps1).
                std::process::exit(match install::install(false) {
                    Ok(_) => 0,
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                });
            }
            Some("--uninstall") => {
                if platform::confirm(
                    null_mut(),
                    "Uninstall BetterPaint?\n\nThis removes the app, its Start menu entry, settings and saved AI keys.\nYour boards (.bpaint files) are kept.",
                ) {
                    match install::uninstall() {
                        Ok(()) => platform::info_box(null_mut(), "BetterPaint has been uninstalled."),
                        Err(e) => platform::error_box(null_mut(), &e),
                    }
                }
                return;
            }
            _ if file_arg.is_none() => file_arg = Some(PathBuf::from(a)),
            _ => {}
        }
    }

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut settings = if startup_test.is_some() { Settings::default() } else { Settings::load() };
        if startup_test.is_none() && offer_install(&mut settings) {
            return;
        }
        let hinst = GetModuleHandleW(null());
        let cls = wide("BetterPaint.Main");
        let mut icon = LoadIconW(hinst, 1 as *const u16);
        if icon.is_null() {
            icon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(((BG & 0xFF) << 16) | (BG & 0xFF00) | ((BG >> 16) & 0xFF)),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon,
        };
        RegisterClassExW(&wc);

        let r = match settings.rect {
            Some((l, t, rr, b)) => RECT { left: l, top: t, right: rr, bottom: b },
            None => default_rect(),
        };
        let title = wide("BetterPaint");
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        // Dark title bar that blends into the canvas (Windows 11 also takes a custom caption color).
        let on: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, &on as *const i32 as *const _, 4);
        let cap: u32 = 0x001F1C1B;
        DwmSetWindowAttribute(hwnd, 35, &cap as *const u32 as *const _, 4);
        let txt: u32 = 0x00EBE8E6;
        DwmSetWindowAttribute(hwnd, 36, &txt as *const u32 as *const _, 4);
        DragAcceptFiles(hwnd, 1);

        let testing = startup_test.is_some();
        let mut app = App::new(hwnd, &settings);
        app.startup_test = startup_test;
        APP.with(|c| *c.borrow_mut() = Some(app));
        if testing {
            with_app(|a| a.snapshot_setup());
        }

        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        wp.showCmd = if settings.maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as _;
        wp.rcNormalPosition = r;
        SetWindowPlacement(hwnd, &wp);

        if !testing {
            // Always start on a fresh board. After the first frame: open a board/image passed on
            // the command line, and move a canvas kept by an older version into the Library
            // (opening it if we were just updated from that version with --restore).
            with_app(|a| {
                a.pending_restore = restore && file_arg.is_none();
                a.pending_open = file_arg;
            });
            PostMessageW(hwnd, WM_APP_OPEN, 0, 0);
            with_app(|a| a.start_background_tasks());
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
