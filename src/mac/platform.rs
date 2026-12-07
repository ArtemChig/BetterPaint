//! macOS versions of the platform functions: clipboard (arboard), dialogs (rfd), folders,
//! Finder and the brush-outline cursor. Same names and signatures as the Win32 ones.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use super::w32::{self, CursorImage, HCURSOR, HDROP, HWND};
use crate::platform::{flatten, from_rgba, to_rgba, Answer, Image};

// ---------------------------------------------------------------- files

pub fn dropped_files(h: HDROP) -> Vec<PathBuf> {
    w32::drop_files(h)
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// ~/Library/Application Support/BetterPaint
pub fn app_data_dir() -> Option<PathBuf> {
    home().map(|h| h.join("Library").join("Application Support").join("BetterPaint"))
}

pub fn documents_dir() -> Option<PathBuf> {
    home().map(|h| h.join("Documents"))
}

/// Reveal the file in Finder.
pub fn show_in_folder(path: &Path) {
    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
}

pub fn open_url(url: &str) {
    let _ = Command::new("/usr/bin/open").arg(url).spawn();
}

/// Move a file to the Trash (so it can be put back).
pub fn recycle(path: &Path) -> Result<(), String> {
    let name = crate::platform::file_name(path);
    let trash = home().ok_or("HOME is not set")?.join(".Trash");
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut dest = trash.join(&name);
    let mut n = 2;
    while dest.exists() {
        dest = trash.join(format!("{stem} {n}{ext}"));
        n += 1;
    }
    std::fs::rename(path, &dest).map_err(|e| format!("Couldn't move {name} to the Trash: {e}"))
}

// ---------------------------------------------------------------- clipboard

/// What BetterPaint itself last copied: other apps get a flattened image, but pasting back
/// into BetterPaint should keep the transparency.
struct Copied {
    w: usize,
    h: usize,
    /// A few pixels of what went on the clipboard, to recognize it again.
    probe: Vec<(usize, [u8; 4])>,
    px: Vec<u32>,
}
static LAST_COPY: Mutex<Option<Copied>> = Mutex::new(None);

fn probe_points(w: usize, h: usize) -> Vec<usize> {
    let n = w * h;
    (0..16).map(|i| (i * 7919 * 104_729 + i * n / 16) % n.max(1)).collect()
}

pub fn clipboard_set_image(_hwnd: HWND, w: i32, h: i32, px: &[u32], background: Option<u32>) -> Result<(), String> {
    if w <= 0 || h <= 0 {
        return Ok(());
    }
    let shown = flatten(px, background);
    let rgba = to_rgba(&shown);
    let (wu, hu) = (w as usize, h as usize);
    let probe = probe_points(wu, hu).into_iter().map(|i| (i, [rgba[i * 4], rgba[i * 4 + 1], rgba[i * 4 + 2], rgba[i * 4 + 3]])).collect();
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("Couldn't use the clipboard: {e}"))?;
    cb.set_image(arboard::ImageData { width: wu, height: hu, bytes: rgba.into() })
        .map_err(|e| format!("Couldn't copy the image: {e}"))?;
    *LAST_COPY.lock().unwrap() = Some(Copied { w: wu, h: hu, probe, px: px.to_vec() });
    Ok(())
}

pub fn clipboard_get_image(_hwnd: HWND) -> Option<Result<Image, String>> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    let (w, h) = (img.width, img.height);
    if let Some(c) = LAST_COPY.lock().unwrap().as_ref() {
        let close = |a: u8, b: u8| (a as i32 - b as i32).abs() <= 10;
        let same = c.w == w
            && c.h == h
            && img.bytes.len() >= w * h * 4
            && c.probe.iter().all(|(i, p)| (0..4).all(|k| close(img.bytes[i * 4 + k], p[k])));
        if same {
            return Some(Ok(Image { w: w as i32, h: h as i32, px: c.px.clone() }));
        }
    }
    Some(Ok(from_rgba(w as u32, h as u32, &img.bytes)))
}

pub fn clipboard_get_text(_hwnd: HWND) -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

pub fn clipboard_set_text(_hwnd: HWND, text: &str) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).is_ok()
}

// ---------------------------------------------------------------- dialogs

pub fn save_dialog(_hwnd: HWND, suggested: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title("Export as PNG").set_file_name(suggested).add_filter("PNG image", &["png"]).save_file()
}

pub fn save_board_dialog(_hwnd: HWND, name: &str, dir: &Path) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(dir);
    let p = rfd::FileDialog::new()
        .set_title("Save board")
        .set_directory(dir)
        .set_file_name(format!("{name}.{}", crate::board::EXT))
        .add_filter("BetterPaint board", &[crate::board::EXT])
        .save_file()?;
    // Make sure it ends in .bpaint.
    Some(if crate::board::is_board_path(&p) { p } else { p.with_extension(crate::board::EXT) })
}

pub fn open_dialog(_hwnd: HWND) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open a board or an image")
        .add_filter("Boards and images", &["bpaint", "png", "jpg", "jpeg", "jfif", "bmp", "gif", "webp"])
        .add_filter("BetterPaint boards", &["bpaint"])
        .add_filter("Images", &["png", "jpg", "jpeg", "jfif", "bmp", "gif", "webp"])
        .pick_file()
}

fn dialog(level: rfd::MessageLevel, msg: &str, buttons: rfd::MessageButtons) -> rfd::MessageDialogResult {
    // The first line is the headline, the rest the details (like an NSAlert).
    let (title, rest) = match msg.split_once("\n\n") {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (msg.to_string(), String::new()),
    };
    let mut d = rfd::MessageDialog::new().set_level(level).set_title(&title).set_buttons(buttons);
    if !rest.is_empty() {
        d = d.set_description(&rest);
    }
    d.show()
}

pub fn ask_save(hwnd: HWND, name: &str) -> Answer {
    let r = dialog(
        rfd::MessageLevel::Warning,
        &format!("Do you want to save changes to {name}?"),
        rfd::MessageButtons::YesNoCancelCustom("Save".into(), "Don't Save".into(), "Cancel".into()),
    );
    let _ = hwnd;
    match r {
        rfd::MessageDialogResult::Yes => Answer::Yes,
        rfd::MessageDialogResult::No => Answer::No,
        rfd::MessageDialogResult::Custom(s) if s == "Save" => Answer::Yes,
        rfd::MessageDialogResult::Custom(s) if s == "Don't Save" => Answer::No,
        _ => Answer::Cancel,
    }
}

#[allow(dead_code)] // only the Windows first-run install prompt asks this
pub fn ask_yes_no_cancel(_hwnd: HWND, msg: &str) -> Answer {
    match dialog(rfd::MessageLevel::Info, msg, rfd::MessageButtons::YesNoCancel) {
        rfd::MessageDialogResult::Yes => Answer::Yes,
        rfd::MessageDialogResult::No => Answer::No,
        _ => Answer::Cancel,
    }
}

pub fn confirm(_hwnd: HWND, msg: &str) -> bool {
    matches!(dialog(rfd::MessageLevel::Info, msg, rfd::MessageButtons::OkCancel), rfd::MessageDialogResult::Ok)
}

pub fn error_box(_hwnd: HWND, msg: &str) {
    dialog(rfd::MessageLevel::Error, msg, rfd::MessageButtons::Ok);
}

pub fn info_box(_hwnd: HWND, msg: &str) {
    dialog(rfd::MessageLevel::Info, msg, rfd::MessageButtons::Ok);
}

// ---------------------------------------------------------------- cursor

/// Free Transform's rotate cursor (24 points).
pub fn rotate_cursor() -> HCURSOR {
    let size = 25;
    let px = crate::transform::rotate_cursor_pixels(size);
    let rgba = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
    let hot = (size / 2) as u16;
    w32::register_cursor(CursorImage { rgba, w: size as u16, h: size as u16, hot: (hot, hot) })
}

/// The brush outline as a cursor: a white circle with a soft dark halo, hotspot in the middle.
/// `r` is in window pixels; macOS cursors are sized in points, so it is scaled down.
pub fn ring_cursor(r: f32) -> HCURSOR {
    let scale = w32::with_state(|s| s.scale).max(1.0) as f32;
    let r = (r / scale).max(3.0);
    let size = ((r + 3.0).ceil() as i32) * 2 + 1;
    let hot = size / 2;
    let c = hot as f32 + 0.5;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let e = ((dx * dx + dy * dy).sqrt() - r).abs();
            let w = (1.0 - e).clamp(0.0, 1.0);
            let k = (2.0 - e).clamp(0.0, 1.0) * 0.6;
            let a = w + k * (1.0 - w);
            if a > 0.0 {
                let lum = ((255.0 * w / a).round() as u32).min(255) as u8;
                let o = ((y * size + x) * 4) as usize;
                rgba[o..o + 4].copy_from_slice(&[lum, lum, lum, (a * 255.0).round() as u8]);
            }
        }
    }
    w32::register_cursor(CursorImage { rgba, w: size as u16, h: size as u16, hot: (hot as u16, hot as u16) })
}
