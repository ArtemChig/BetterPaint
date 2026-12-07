//! Images, clipboard, files and dialogs. The Win32 versions are here; macOS has its own
//! versions of the platform functions in mac/platform.rs.

#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::ptr::null_mut;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND};
#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
#[cfg(windows)]
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNOCANCEL,
};

#[cfg(windows)]
const CF_DIB: u32 = 8;
#[cfg(windows)]
const CF_HDROP: u32 = 15;
#[cfg(windows)]
const CF_DIBV5: u32 = 17;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Premultiplied ARGB image.
#[derive(Clone)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

#[inline]
pub(crate) fn premul(r: u32, g: u32, b: u32, a: u32) -> u32 {
    if a == 255 {
        0xFF00_0000 | (r << 16) | (g << 8) | b
    } else if a == 0 {
        0
    } else {
        let m = |c: u32| (c * a + 127) / 255;
        (a << 24) | (m(r) << 16) | (m(g) << 8) | m(b)
    }
}

/// Premultiplied ARGB -> straight RGBA bytes.
pub fn to_rgba(px: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 4);
    for &p in px {
        let a = p >> 24;
        let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
        } else {
            let u = |c: u32| ((c * 255 + a / 2) / a).min(255) as u8;
            out.extend_from_slice(&[u(r), u(g), u(b), a as u8]);
        }
    }
    out
}

pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Image {
    let px = rgba.chunks_exact(4).map(|c| premul(c[0] as u32, c[1] as u32, c[2] as u32, c[3] as u32)).collect();
    Image { w: w as i32, h: h as i32, px }
}

pub fn decode_bytes(bytes: &[u8]) -> Result<Image, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("Could not read the image: {e}"))?.into_rgba8();
    let (w, h) = img.dimensions();
    Ok(from_rgba(w, h, img.as_raw()))
}

pub fn load_image_file(path: &Path) -> Result<Image, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    decode_bytes(&bytes)
}

pub fn encode_png(w: i32, h: i32, px: &[u32], fast: bool) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let rgba = to_rgba(px);
    let mut out = Vec::new();
    let comp = if fast { CompressionType::Fast } else { CompressionType::Default };
    PngEncoder::new_with_quality(&mut out, comp, FilterType::Adaptive)
        .write_image(&rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG encoding failed: {e}"))?;
    Ok(out)
}

pub fn save_png(path: &Path, w: i32, h: i32, px: &[u32]) -> Result<(), String> {
    let data = encode_png(w, h, px, false)?;
    std::fs::write(path, data).map_err(|e| format!("Could not save {}: {e}", path.display()))
}

// ---------------------------------------------------------------- clipboard

#[cfg(windows)]
unsafe fn open_clipboard(hwnd: HWND) -> bool {
    for _ in 0..20 {
        if OpenClipboard(hwnd) != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[cfg(windows)]
unsafe fn clip_bytes(fmt: u32) -> Option<Vec<u8>> {
    let h = GetClipboardData(fmt);
    if h.is_null() {
        return None;
    }
    let p = GlobalLock(h) as *const u8;
    if p.is_null() {
        return None;
    }
    let n = GlobalSize(h);
    let v = std::slice::from_raw_parts(p, n).to_vec();
    GlobalUnlock(h);
    Some(v)
}

#[cfg(windows)]
unsafe fn drop_files(h: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(h, 0xFFFF_FFFF, null_mut(), 0);
    let mut out = Vec::new();
    for i in 0..count {
        let len = DragQueryFileW(h, i, null_mut(), 0);
        let mut buf = vec![0u16; len as usize + 1];
        DragQueryFileW(h, i, buf.as_mut_ptr(), buf.len() as u32);
        buf.truncate(len as usize);
        out.push(PathBuf::from(OsString::from_wide(&buf)));
    }
    out
}

/// Paths from a WM_DROPFILES handle.
#[cfg(windows)]
pub fn dropped_files(h: HDROP) -> Vec<PathBuf> {
    unsafe { drop_files(h) }
}

fn is_image_path(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "jfif")
    )
}

pub fn first_image(paths: &[PathBuf]) -> Option<PathBuf> {
    paths.iter().find(|p| is_image_path(p)).cloned()
}

/// Read an image from the clipboard. None = no image there.
#[cfg(windows)]
pub fn clipboard_get_image(hwnd: HWND) -> Option<Result<Image, String>> {
    unsafe {
        if !open_clipboard(hwnd) {
            return Some(Err("The clipboard is busy. Try again.".into()));
        }
        // BetterPaint's own format first: keeps transparency between BetterPaint windows.
        let own_fmt = RegisterClipboardFormatW(wide(OWN_FORMAT).as_ptr());
        if own_fmt != 0 && IsClipboardFormatAvailable(own_fmt) != 0 {
            let own = clip_bytes(own_fmt);
            CloseClipboard();
            if let Some(img) = own.and_then(|b| decode_own(&b)) {
                return Some(Ok(img));
            }
            if !open_clipboard(hwnd) {
                return Some(Err("The clipboard is busy. Try again.".into()));
            }
        }
        let png_fmt = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let mut png = None;
        let mut dib = None;
        let mut files = Vec::new();
        if png_fmt != 0 && IsClipboardFormatAvailable(png_fmt) != 0 {
            png = clip_bytes(png_fmt);
        }
        if png.is_none() && IsClipboardFormatAvailable(CF_DIBV5) != 0 {
            dib = clip_bytes(CF_DIBV5);
        }
        if png.is_none() && dib.is_none() && IsClipboardFormatAvailable(CF_DIB) != 0 {
            dib = clip_bytes(CF_DIB);
        }
        if png.is_none() && dib.is_none() && IsClipboardFormatAvailable(CF_HDROP) != 0 {
            let h = GetClipboardData(CF_HDROP);
            if !h.is_null() {
                files = drop_files(h as HDROP);
            }
        }
        CloseClipboard();
        if let Some(b) = png {
            match decode_bytes(&b) {
                Ok(img) => return Some(Ok(img)),
                Err(e) => return Some(Err(e)),
            }
        }
        if let Some(b) = dib {
            return Some(decode_dib(&b));
        }
        first_image(&files).map(|p| load_image_file(&p))
    }
}

#[cfg(windows)]
fn rd_u16(b: &[u8], o: usize) -> u32 {
    u16::from_le_bytes([b[o], b[o + 1]]) as u32
}
#[cfg(windows)]
fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[cfg(windows)]
fn decode_dib(b: &[u8]) -> Result<Image, String> {
    if b.len() < 40 {
        return Err("Unsupported clipboard image".into());
    }
    let hs = rd_u32(b, 0) as usize;
    let w = rd_u32(b, 4) as i32;
    let h = rd_u32(b, 8) as i32;
    let bpp = rd_u16(b, 14);
    let comp = rd_u32(b, 16);
    let clr_used = rd_u32(b, 32) as usize;
    if w <= 0 || h == 0 || hs < 40 || hs > b.len() {
        return Err("Unsupported clipboard image".into());
    }
    let std_masks = |o: usize| b.len() >= o + 12 && rd_u32(b, o) == 0x00FF_0000 && rd_u32(b, o + 4) == 0xFF00 && rd_u32(b, o + 8) == 0xFF;
    let simple = match (bpp, comp) {
        (24, 0) | (32, 0) => true,
        (32, 3) => std_masks(if hs >= 52 { 40 } else { hs }),
        _ => false,
    };
    if simple {
        let aw = w as usize;
        let ah = h.unsigned_abs() as usize;
        let stride = (aw * bpp as usize).div_ceil(32) * 4;
        let off = hs + if comp == 3 && hs == 40 { 12 } else { 0 } + clr_used * 4;
        if b.len() < off + stride * ah {
            return Err("Clipboard image is truncated".into());
        }
        let use_alpha = bpp == 32 && hs >= 108 && rd_u32(b, 52) == 0xFF00_0000;
        let mut px = vec![0u32; aw * ah];
        let mut any_alpha = false;
        for row in 0..ah {
            let src_row = if h < 0 { row } else { ah - 1 - row };
            let s = &b[off + src_row * stride..];
            for x in 0..aw {
                let (bl, g, r, a) = if bpp == 32 {
                    let o = x * 4;
                    (s[o] as u32, s[o + 1] as u32, s[o + 2] as u32, s[o + 3] as u32)
                } else {
                    let o = x * 3;
                    (s[o] as u32, s[o + 1] as u32, s[o + 2] as u32, 255)
                };
                if a != 0 {
                    any_alpha = true;
                }
                px[row * aw + x] = if use_alpha { premul(r, g, bl, a) } else { 0xFF00_0000 | (r << 16) | (g << 8) | bl };
            }
        }
        if use_alpha && !any_alpha {
            // Alpha channel present but unused: treat as opaque.
            for row in 0..ah {
                let src_row = if h < 0 { row } else { ah - 1 - row };
                let s = &b[off + src_row * stride..];
                for x in 0..aw {
                    let o = x * 4;
                    px[row * aw + x] = 0xFF00_0000 | ((s[o + 2] as u32) << 16) | ((s[o + 1] as u32) << 8) | s[o] as u32;
                }
            }
        }
        return Ok(Image { w, h: ah as i32, px });
    }
    // Anything unusual: wrap in a BMP file header and let the image crate decode it.
    let palette = if clr_used > 0 { clr_used } else if bpp <= 8 { 1usize << bpp } else { 0 };
    let off = 14 + hs + if comp == 3 && hs == 40 { 12 } else { 0 } + palette * 4;
    let mut file = Vec::with_capacity(14 + b.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((14 + b.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0, 0, 0, 0]);
    file.extend_from_slice(&(off as u32).to_le_bytes());
    file.extend_from_slice(b);
    let img = image::load_from_memory_with_format(&file, image::ImageFormat::Bmp)
        .map_err(|e| format!("Unsupported clipboard image: {e}"))?
        .into_rgba8();
    let (iw, ih) = img.dimensions();
    let mut im = from_rgba(iw, ih, img.as_raw());
    if im.px.iter().all(|&p| p >> 24 == 0) {
        for (p, c) in im.px.iter_mut().zip(img.as_raw().chunks_exact(4)) {
            *p = 0xFF00_0000 | ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        }
    }
    Ok(im)
}

#[cfg(windows)]
fn build_dibv5(w: i32, h: i32, rgba: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(124 + rgba.len());
    let put = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    put(&mut v, 124);
    put(&mut v, w as u32);
    put(&mut v, h as u32); // bottom-up
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    put(&mut v, 3); // BI_BITFIELDS
    put(&mut v, (w * h * 4) as u32);
    put(&mut v, 3780);
    put(&mut v, 3780);
    put(&mut v, 0);
    put(&mut v, 0);
    put(&mut v, 0x00FF_0000);
    put(&mut v, 0x0000_FF00);
    put(&mut v, 0x0000_00FF);
    put(&mut v, 0xFF00_0000);
    put(&mut v, 0x7352_4742); // LCS_sRGB
    v.extend_from_slice(&[0u8; 36 + 12]); // endpoints + gamma
    put(&mut v, 4); // LCS_GM_IMAGES
    put(&mut v, 0);
    put(&mut v, 0);
    put(&mut v, 0);
    let wu = w as usize;
    for row in (0..h as usize).rev() {
        for x in 0..wu {
            let o = (row * wu + x) * 4;
            v.extend_from_slice(&[rgba[o + 2], rgba[o + 1], rgba[o], rgba[o + 3]]);
        }
    }
    v
}

#[cfg(windows)]
unsafe fn set_clip(fmt: u32, data: &[u8]) -> bool {
    let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
    if h.is_null() {
        return false;
    }
    let p = GlobalLock(h) as *mut u8;
    if p.is_null() {
        GlobalFree(h);
        return false;
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
    GlobalUnlock(h);
    if SetClipboardData(fmt, h as HANDLE).is_null() {
        GlobalFree(h);
        return false;
    }
    true
}

/// Plain text on the clipboard, if any.
#[cfg(windows)]
pub fn clipboard_get_text(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || !open_clipboard(hwnd) {
            return None;
        }
        let bytes = clip_bytes(CF_UNICODETEXT);
        CloseClipboard();
        let b = bytes?;
        let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// Open a web page in the default browser.
#[cfg(windows)]
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let op = wide("open");
    let u = wide(url);
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
    }
}

/// Private clipboard format: the exact premultiplied pixels, so BetterPaint-to-BetterPaint
/// paste keeps transparency even when other apps get a flattened image.
#[cfg(windows)]
const OWN_FORMAT: &str = "BetterPaint.Image.v1";

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn encode_own(w: i32, h: i32, px: &[u32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + px.len() * 4);
    v.extend_from_slice(&(w as u32).to_le_bytes());
    v.extend_from_slice(&(h as u32).to_le_bytes());
    for p in px {
        v.extend_from_slice(&p.to_le_bytes());
    }
    v
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn decode_own(b: &[u8]) -> Option<Image> {
    let w = u32::from_le_bytes(b.get(0..4)?.try_into().ok()?) as usize;
    let h = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let n = w.checked_mul(h)?;
    if w == 0 || h == 0 || n > 400_000_000 {
        return None;
    }
    let data = b.get(8..8 + n * 4)?;
    let px = data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Some(Image { w: w as i32, h: h as i32, px })
}

/// What other apps receive on copy: the pixels composited onto `background` (opaque), or as-is.
pub(crate) fn flatten(px: &[u32], background: Option<u32>) -> Vec<u32> {
    match background {
        Some(bg) => px.iter().map(|&p| crate::canvas::over(p, bg | 0xFF00_0000)).collect(),
        None => px.to_vec(),
    }
}

/// Copy an image. With `background`, other apps get it flattened onto that color (what you see
/// on the canvas) instead of transparent, which most apps would show on white.
#[cfg(windows)]
pub fn clipboard_set_image(hwnd: HWND, w: i32, h: i32, px: &[u32], background: Option<u32>) -> Result<(), String> {
    if w <= 0 || h <= 0 {
        return Ok(());
    }
    let shown = flatten(px, background);
    let png = encode_png(w, h, &shown, true)?;
    let dib = build_dibv5(w, h, &to_rgba(&shown));
    let own = encode_own(w, h, px);
    unsafe {
        if !open_clipboard(hwnd) {
            return Err("The clipboard is busy. Try again.".into());
        }
        EmptyClipboard();
        let png_fmt = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let own_fmt = RegisterClipboardFormatW(wide(OWN_FORMAT).as_ptr());
        let ok1 = png_fmt != 0 && set_clip(png_fmt, &png);
        let ok2 = set_clip(CF_DIBV5, &dib);
        if own_fmt != 0 {
            set_clip(own_fmt, &own);
        }
        CloseClipboard();
        if ok1 || ok2 {
            Ok(())
        } else {
            Err("Could not copy to the clipboard.".into())
        }
    }
}

/// Put plain text on the clipboard.
#[cfg(windows)]
pub fn clipboard_set_text(hwnd: HWND, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    let mut bytes: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    bytes.extend_from_slice(&[0, 0]);
    unsafe {
        if !open_clipboard(hwnd) {
            return false;
        }
        EmptyClipboard();
        let ok = set_clip(CF_UNICODETEXT, &bytes);
        CloseClipboard();
        ok
    }
}

// ---------------------------------------------------------------- dialogs

#[cfg(windows)]
fn filter(parts: &[&str]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in parts {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

#[cfg(windows)]
pub fn save_dialog(hwnd: HWND, suggested: &str) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    for (i, c) in suggested.encode_utf16().take(1000).enumerate() {
        buf[i] = c;
    }
    let flt = filter(&["PNG image (*.png)", "*.png"]);
    let ext = wide("png");
    let title = wide("Save as PNG");
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = flt.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrDefExt = ext.as_ptr();
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(OsString::from_wide(&buf[..len])))
}

/// "Save board as": a .bpaint file anywhere, starting in `dir` with `name` filled in.
#[cfg(windows)]
pub fn save_board_dialog(hwnd: HWND, name: &str, dir: &Path) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    for (i, c) in name.encode_utf16().take(1000).enumerate() {
        buf[i] = c;
    }
    let flt = filter(&["BetterPaint board (*.bpaint)", "*.bpaint"]);
    let ext = wide(crate::board::EXT);
    let title = wide("Save board");
    let _ = std::fs::create_dir_all(dir);
    let initial = wide(&dir.to_string_lossy());
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = flt.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrInitialDir = initial.as_ptr();
        ofn.lpstrDefExt = ext.as_ptr();
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(OsString::from_wide(&buf[..len])))
}

/// Move a file to the Recycle Bin (so it can be restored).
#[cfg(windows)]
pub fn recycle(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    let mut from = wide(&path.to_string_lossy());
    from.push(0); // the list ends with a double null
    let r = unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
        SHFileOperationW(&mut op)
    };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("Couldn't move {} to the Recycle Bin (error {r}).", file_name(path)))
    }
}

#[cfg(windows)]
pub fn open_dialog(hwnd: HWND) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let flt = filter(&[
        "Boards and images (*.bpaint;*.png;*.jpg;*.bmp;*.gif;*.webp)",
        "*.bpaint;*.png;*.jpg;*.jpeg;*.jfif;*.bmp;*.gif;*.webp",
        "BetterPaint boards (*.bpaint)",
        "*.bpaint",
        "Images (*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp)",
        "*.png;*.jpg;*.jpeg;*.jfif;*.bmp;*.gif;*.webp",
        "All files (*.*)",
        "*.*",
    ]);
    let title = wide("Open a board or an image");
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = flt.as_ptr();
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(OsString::from_wide(&buf[..len])))
}

pub enum Answer {
    Yes,
    No,
    Cancel,
}

#[cfg(windows)]
pub fn ask_save(hwnd: HWND, name: &str) -> Answer {
    let text = wide(&format!("Do you want to save changes to {name}?"));
    let cap = wide("BetterPaint");
    let r = unsafe { MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_YESNOCANCEL | MB_ICONWARNING) };
    match r {
        IDYES => Answer::Yes,
        IDNO => Answer::No,
        _ => Answer::Cancel,
    }
}

#[cfg(windows)]
pub fn ask_yes_no_cancel(hwnd: HWND, msg: &str) -> Answer {
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONQUESTION;
    let text = wide(msg);
    let cap = wide("BetterPaint");
    match unsafe { MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_YESNOCANCEL | MB_ICONQUESTION) } {
        IDYES => Answer::Yes,
        IDNO => Answer::No,
        _ => Answer::Cancel,
    }
}

#[cfg(windows)]
pub fn confirm(hwnd: HWND, msg: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONQUESTION, MB_OKCANCEL};
    let text = wide(msg);
    let cap = wide("BetterPaint");
    unsafe { MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_OKCANCEL | MB_ICONQUESTION) == 1 }
}

#[cfg(windows)]
pub fn error_box(hwnd: HWND, msg: &str) {
    let text = wide(msg);
    let cap = wide("BetterPaint");
    unsafe {
        MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(windows)]
pub fn info_box(hwnd: HWND, msg: &str) {
    let text = wide(msg);
    let cap = wide("BetterPaint");
    unsafe {
        MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

// ---------------------------------------------------------------- folders

pub use crate::settings::Settings;

/// Where BetterPaint keeps settings, keys and the library index.
#[cfg(windows)]
pub fn app_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("BetterPaint"))
}

/// The user's Documents folder (follows OneDrive/redirected Documents).
#[cfg(windows)]
pub fn documents_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
    unsafe {
        let mut p: windows_sys::core::PWSTR = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut p) == 0 && !p.is_null() {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = OsString::from_wide(std::slice::from_raw_parts(p, len));
            CoTaskMemFree(p as *const _);
            return Some(PathBuf::from(s));
        }
    }
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents"))
}

/// Default folder for new boards: Documents\BetterPaint.
pub fn boards_dir() -> PathBuf {
    documents_dir().unwrap_or_else(std::env::temp_dir).join("BetterPaint")
}

/// Open Explorer with `path` selected.
#[cfg(windows)]
pub fn show_in_folder(path: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
}

/// A Photoshop-style brush cursor: a 1px white circle outline of radius `r` (screen px) with a
/// soft dark halo so it stays visible on any background. Hotspot at the center.
/// Free Transform's rotate cursor: a curved double arrow, sized for the display.
#[cfg(windows)]
pub fn rotate_cursor() -> windows_sys::Win32::UI::WindowsAndMessaging::HCURSOR {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, GetDeviceCaps, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, LOGPIXELSX,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    unsafe {
        let dc = GetDC(null_mut());
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32).max(96);
        ReleaseDC(null_mut(), dc);
        let size = ((24 * dpi + 48) / 96) | 1;
        let src = crate::transform::rotate_cursor_pixels(size);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits = null_mut();
        let color = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        std::slice::from_raw_parts_mut(bits as *mut u32, src.len()).copy_from_slice(&src);
        let stride = ((size + 15) / 16 * 2) as usize;
        let mask_bits = vec![0u8; stride * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr() as *const _);
        let hot = (size / 2) as u32;
        let info = ICONINFO { fIcon: 0, xHotspot: hot, yHotspot: hot, hbmMask: mask, hbmColor: color };
        let cur = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        cur
    }
}

#[cfg(windows)]
pub fn ring_cursor(r: f32) -> windows_sys::Win32::UI::WindowsAndMessaging::HCURSOR {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    let r = r.max(3.0);
    let size = ((r + 3.0).ceil() as i32) * 2 + 1;
    let hot = size / 2;
    let c = hot as f32 + 0.5;
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits = null_mut();
        let color = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for y in 0..size {
            for x in 0..size {
                let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
                let e = ((dx * dx + dy * dy).sqrt() - r).abs();
                let w = (1.0 - e).clamp(0.0, 1.0); // 1px white line
                let k = (2.0 - e).clamp(0.0, 1.0) * 0.6; // 3px dark halo
                let a = w + k * (1.0 - w);
                px[(y * size + x) as usize] = if a > 0.0 {
                    let lum = ((255.0 * w / a).round() as u32).min(255);
                    (((a * 255.0).round() as u32) << 24) | (lum << 16) | (lum << 8) | lum
                } else {
                    0
                };
            }
        }
        let stride = ((size + 15) / 16 * 2) as usize;
        let mask_bits = vec![0u8; stride * size as usize];
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr() as *const _);
        let info = ICONINFO { fIcon: 0, xHotspot: hot as u32, yHotspot: hot as u32, hbmMask: mask, hbmColor: color };
        let cur = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        cur
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into())
}

#[cfg(target_os = "macos")]
pub use crate::mac::platform::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_for_other_apps_uses_the_canvas_background() {
        let bg = 0x1B1C1F;
        // transparent, white stroke, half-transparent white edge
        let px = [0u32, 0xFFFF_FFFF, crate::canvas::mul8(0xFFFF_FFFF, 128)];
        let shown = flatten(&px, Some(bg));
        assert_eq!(shown[0], 0xFF1B_1C1F, "empty canvas becomes the dark background, not white or transparent");
        assert_eq!(shown[1], 0xFFFF_FFFF);
        assert_eq!(shown[2] >> 24, 255, "everything is opaque");
        let rgba = to_rgba(&shown);
        assert_eq!(&rgba[0..4], &[0x1B, 0x1C, 0x1F, 255]);
        // Ctrl+Shift+C keeps transparency
        assert_eq!(flatten(&px, None)[0], 0);
    }

    #[test]
    fn betterpaint_to_betterpaint_paste_stays_transparent() {
        let px = vec![0u32, 0xFFFF_FFFF, 0x8040_2010, 0];
        let img = decode_own(&encode_own(2, 2, &px)).unwrap();
        assert_eq!((img.w, img.h), (2, 2));
        assert_eq!(img.px, px);
        assert!(decode_own(&[1, 2, 3]).is_none());
        assert!(decode_own(&encode_own(5, 5, &px)).is_none(), "truncated data is rejected");
    }
}
