//! Results from background threads, delivered to the window via WM_APP_BG.

use std::sync::Mutex;

#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
#[cfg(target_os = "macos")]
use crate::mac::w32::*;

use std::path::PathBuf;

use crate::ai::{Answer, CliStatus};
use crate::platform::Image;
use crate::settings::Provider;
use crate::update::Release;

pub const WM_APP_BG: u32 = WM_APP + 2;

pub enum Event {
    /// An AI request ("=" or "/") finished.
    Eval(u64, Result<Answer, String>),
    /// `claude auth status` result.
    Claude(CliStatus),
    /// `codex login status` result.
    Codex(CliStatus),
    /// Latest release check: Some(release) if newer than this version. `bool` = user asked.
    Release(Result<Option<Release>, String>, bool),
    /// Update downloaded and swapped in (ready to restart), or failed.
    UpdateReady(Result<(), String>),
    /// A pasted API key was checked: Ok(key) to save, or why it was rejected.
    KeyChecked(Provider, Result<String, String>),
    /// Library previews: (board file, file exists, decoded preview).
    Thumbs(Vec<(PathBuf, bool, Option<Image>)>),
}

static QUEUE: Mutex<Vec<Event>> = Mutex::new(Vec::new());

/// Window handle as an integer so it can cross threads.
pub type Win = isize;

pub fn post(win: Win, e: Event) {
    QUEUE.lock().unwrap_or_else(|p| p.into_inner()).push(e);
    unsafe { PostMessageW(win as HWND, WM_APP_BG, 0, 0) };
}

pub fn take() -> Vec<Event> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|p| p.into_inner()))
}

/// Run `f` on a background thread and deliver its event.
pub fn spawn(win: Win, f: impl FnOnce() -> Event + Send + 'static) {
    std::thread::spawn(move || {
        let e = f();
        post(win, e);
    });
}
