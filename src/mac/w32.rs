//! The part of the Win32 API that BetterPaint's shared code uses, implemented for macOS.
//!
//! The app is written as a Win32 window procedure. On macOS the shell (shell.rs) turns winit
//! events into the same window messages, and the functions here stand in for the Win32 calls
//! the app makes back: timers, invalidation, cursors, GDI text on DIB sections, and the
//! single/multi-line EDIT boxes used for questions and renaming (see edit.rs).
//!
//! Everything runs on the main thread except `PostMessageW`, which background threads use.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, clippy::missing_safety_doc, dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::edit::EditBox;
use super::text::{self, Font, Target};

// ---------------------------------------------------------------- types

pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HFONT = *mut c_void;
pub type HGDIOBJ = *mut c_void;
pub type HBITMAP = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HDROP = *mut c_void;
pub type HMENU = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HANDLE = *mut c_void;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type PCWSTR = *const u16;
pub type PWSTR = *mut u16;
pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;
pub type TIMERPROC = Option<unsafe extern "system" fn(HWND, u32, usize, u32)>;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}

#[repr(C)]
pub struct MINMAXINFO {
    pub ptReserved: POINT,
    pub ptMaxSize: POINT,
    pub ptMaxPosition: POINT,
    pub ptMinTrackSize: POINT,
    pub ptMaxTrackSize: POINT,
}

#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}

#[repr(C)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: u32,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

// ---------------------------------------------------------------- constants

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_APP: u32 = 0x8000;

pub const EM_SETSEL: u32 = 0x00B1;
pub const EM_SETMARGINS: u32 = 0x00D3;

pub const SIZE_RESTORED: u32 = 0;
pub const SIZE_MINIMIZED: u32 = 1;
pub const HTCLIENT: u32 = 1;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const ES_MULTILINE: u32 = 0x0004;
pub const GWLP_WNDPROC: i32 = -4;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWMAXIMIZED: i32 = 3;
pub const WPF_RESTORETOMAXIMIZED: u32 = 2;
pub const TME_LEAVE: u32 = 2;
pub const TRANSPARENT: u32 = 1;
pub const BI_RGB: u32 = 0;
pub const DIB_RGB_COLORS: u32 = 0;
pub const SRCCOPY: u32 = 0x00CC_0020;
pub const DT_WORDBREAK: u32 = 0x0010;
pub const DT_CALCRECT: u32 = 0x0400;
pub const DT_NOPREFIX: u32 = 0x0800;
pub const DT_EDITCONTROL: u32 = 0x2000;

pub const MK_LBUTTON: usize = 0x0001;
pub const MK_RBUTTON: usize = 0x0002;
pub const MK_SHIFT: usize = 0x0004;
pub const MK_CONTROL: usize = 0x0008;
pub const MK_MBUTTON: usize = 0x0010;

pub const IDC_ARROW: PCWSTR = 32512 as PCWSTR;
pub const IDC_IBEAM: PCWSTR = 32513 as PCWSTR;
pub const IDC_CROSS: PCWSTR = 32515 as PCWSTR;
pub const IDC_SIZEALL: PCWSTR = 32646 as PCWSTR;
pub const IDC_SIZENWSE: PCWSTR = 32642 as PCWSTR;
pub const IDC_SIZENESW: PCWSTR = 32643 as PCWSTR;
pub const IDC_SIZEWE: PCWSTR = 32644 as PCWSTR;
pub const IDC_SIZENS: PCWSTR = 32645 as PCWSTR;
pub const IDC_HAND: PCWSTR = 32649 as PCWSTR;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_ADD: u16 = 0x6B;
pub const VK_SUBTRACT: u16 = 0x6D;
pub const VK_DIVIDE: u16 = 0x6F;
pub const VK_F1: u16 = 0x70;
pub const VK_F10: u16 = 0x79;
pub const VK_OEM_PLUS: u16 = 0xBB;
pub const VK_OEM_COMMA: u16 = 0xBC;
pub const VK_OEM_MINUS: u16 = 0xBD;
pub const VK_OEM_2: u16 = 0xBF;
pub const VK_OEM_4: u16 = 0xDB;
pub const VK_OEM_6: u16 = 0xDD;

// ---------------------------------------------------------------- shared state

/// The main window's handle (child windows are edit boxes).
pub fn main_hwnd() -> HWND {
    0x10 as HWND
}
/// The DC GetDC/BeginPaint return: blitting into it puts pixels on screen.
fn window_dc() -> HDC {
    0x20 as HDC
}

/// Window state the shell keeps up to date and the functions below read or request changes to.
#[derive(Default)]
pub struct State {
    pub window: Option<Rc<winit::window::Window>>,
    /// Client size in pixels and the display scale (1.0, 2.0 on Retina).
    pub size: (i32, i32),
    pub scale: f64,
    /// Keys held down (as virtual-key codes), including VK_SHIFT / VK_CONTROL / VK_MENU.
    pub keys: HashSet<u16>,
    /// Which window has the keyboard: the main window or an edit box.
    pub focus: usize,
    /// Edit boxes, in creation order.
    pub edits: Vec<usize>,
    /// A frame was blitted from this bitmap: put it on screen.
    pub present_from: Option<usize>,
    /// Edit boxes changed and need to be drawn again.
    pub edits_dirty: bool,
    /// Cursor the app asked for (None: no change since the shell applied it).
    pub want_cursor: Option<HCURSOR>,
    pub destroy: bool,
    pub quit: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { scale: 1.0, focus: main_hwnd() as usize, ..Default::default() });
    static OBJS: RefCell<HashMap<usize, Obj>> = RefCell::new(HashMap::new());
    static DCS: RefCell<HashMap<usize, Dc>> = RefCell::new(HashMap::new());
    static NEXT: Cell<usize> = const { Cell::new(0x10_0000) };
    static TIMERS: RefCell<HashMap<usize, (Duration, Instant)>> = RefCell::new(HashMap::new());
    static CURSORS: RefCell<HashMap<usize, CursorImage>> = RefCell::new(HashMap::new());
    static DROPS: RefCell<HashMap<usize, (Vec<PathBuf>, POINT)>> = RefCell::new(HashMap::new());
}

pub fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn new_handle() -> usize {
    NEXT.with(|n| {
        let h = n.get();
        n.set(h + 16);
        h
    })
}

/// Messages posted from any thread; the shell delivers them on the main thread.
static POSTED: Mutex<VecDeque<(usize, u32, WPARAM, LPARAM)>> = Mutex::new(VecDeque::new());
/// Wakes the event loop (set by the shell).
static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

pub fn set_waker(f: Box<dyn Fn() + Send>) {
    *WAKE.lock().unwrap() = Some(f);
}

pub fn take_posted() -> Vec<(HWND, u32, WPARAM, LPARAM)> {
    POSTED.lock().unwrap().drain(..).map(|(h, m, w, l)| (h as HWND, m, w, l)).collect()
}

// ---------------------------------------------------------------- GDI objects

enum Obj {
    Font(Font),
    Bitmap { w: i32, h: i32, px: Vec<u32> },
}

#[derive(Default)]
struct Dc {
    bitmap: usize,
    font: usize,
    color: u32,
    clip: Option<(i32, i32, i32, i32)>,
    saved: Vec<Option<(i32, i32, i32, i32)>>,
}

/// Pixels of a bitmap made by CreateDIBSection.
pub fn bitmap_pixels(h: usize) -> Option<(*mut u32, i32, i32)> {
    OBJS.with(|o| match o.borrow_mut().get_mut(&h) {
        Some(Obj::Bitmap { w, h, px }) => Some((px.as_mut_ptr(), *w, *h)),
        _ => None,
    })
}

/// Run `f` with a font made by CreateFontW (or a default one).
pub fn with_font<R>(h: HFONT, f: impl FnOnce(&Font) -> R) -> R {
    OBJS.with(|o| match o.borrow().get(&(h as usize)) {
        Some(Obj::Font(font)) => f(font),
        _ => f(&Font::new(13.0 * with_state(|s| s.scale), false, "")),
    })
}

pub unsafe fn CreateFontW(
    cheight: i32,
    _cwidth: i32,
    _cescapement: i32,
    _corientation: i32,
    cweight: i32,
    _bitalic: u32,
    _bunderline: u32,
    _bstrikeout: u32,
    _icharset: u32,
    _ioutprecision: u32,
    _iclipprecision: u32,
    _iquality: u32,
    _ipitchandfamily: u32,
    pszfacename: PCWSTR,
) -> HFONT {
    let face = if pszfacename.is_null() { String::new() } else { from_wide_z(pszfacename) };
    let font = Font::new(cheight.unsigned_abs() as f64, cweight >= 600, &face);
    let h = new_handle();
    OBJS.with(|o| o.borrow_mut().insert(h, Obj::Font(font)));
    h as HFONT
}

pub unsafe fn CreateCompatibleDC(_hdc: HDC) -> HDC {
    let h = new_handle();
    DCS.with(|d| d.borrow_mut().insert(h, Dc { color: 0, ..Default::default() }));
    h as HDC
}

pub unsafe fn DeleteDC(hdc: HDC) -> BOOL {
    DCS.with(|d| d.borrow_mut().remove(&(hdc as usize)));
    1
}

pub unsafe fn CreateDIBSection(
    _hdc: HDC,
    pbmi: *const BITMAPINFO,
    _usage: u32,
    ppvbits: *mut *mut c_void,
    _hsection: HANDLE,
    _offset: u32,
) -> HBITMAP {
    let hdr = (*pbmi).bmiHeader;
    let (w, h) = (hdr.biWidth, hdr.biHeight.abs());
    if w <= 0 || h <= 0 {
        return std::ptr::null_mut();
    }
    let mut px = vec![0u32; w as usize * h as usize];
    if !ppvbits.is_null() {
        *ppvbits = px.as_mut_ptr() as *mut c_void;
    }
    let handle = new_handle();
    OBJS.with(|o| o.borrow_mut().insert(handle, Obj::Bitmap { w, h, px }));
    handle as HBITMAP
}

/// Stand-ins for "the DC's original bitmap / font", returned by the first SelectObject.
const ORIG_BITMAP: usize = 0x30;
const ORIG_FONT: usize = 0x40;

pub unsafe fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ {
    let h = h as usize;
    let kind = OBJS.with(|o| match o.borrow().get(&h) {
        Some(Obj::Font(_)) => Some(true),
        Some(Obj::Bitmap { .. }) => Some(false),
        None if h == ORIG_FONT => Some(true),
        None if h == ORIG_BITMAP => Some(false),
        None => None,
    });
    let Some(font) = kind else { return std::ptr::null_mut() };
    DCS.with(|d| {
        let mut d = d.borrow_mut();
        let Some(dc) = d.get_mut(&(hdc as usize)) else { return std::ptr::null_mut() };
        let (slot, orig) = if font { (&mut dc.font, ORIG_FONT) } else { (&mut dc.bitmap, ORIG_BITMAP) };
        let old = std::mem::replace(slot, if h == orig { 0 } else { h });
        (if old == 0 { orig } else { old }) as HGDIOBJ
    })
}

pub unsafe fn DeleteObject(h: HGDIOBJ) -> BOOL {
    OBJS.with(|o| o.borrow_mut().remove(&(h as usize)));
    1
}

pub unsafe fn GdiFlush() -> BOOL {
    1
}

pub unsafe fn SetTextColor(hdc: HDC, color: u32) -> u32 {
    DCS.with(|d| d.borrow_mut().get_mut(&(hdc as usize)).map(|dc| std::mem::replace(&mut dc.color, color)).unwrap_or(0))
}

pub unsafe fn SetBkMode(_hdc: HDC, _mode: i32) -> i32 {
    TRANSPARENT as i32
}

pub unsafe fn SaveDC(hdc: HDC) -> i32 {
    DCS.with(|d| {
        if let Some(dc) = d.borrow_mut().get_mut(&(hdc as usize)) {
            dc.saved.push(dc.clip);
            dc.saved.len() as i32
        } else {
            0
        }
    })
}

pub unsafe fn RestoreDC(hdc: HDC, _n: i32) -> BOOL {
    DCS.with(|d| {
        if let Some(dc) = d.borrow_mut().get_mut(&(hdc as usize)) {
            if let Some(c) = dc.saved.pop() {
                dc.clip = c;
            }
        }
    });
    1
}

pub unsafe fn IntersectClipRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    DCS.with(|d| {
        if let Some(dc) = d.borrow_mut().get_mut(&(hdc as usize)) {
            dc.clip = Some(match dc.clip {
                Some((a, b, c, e)) => (a.max(left), b.max(top), c.min(right), e.min(bottom)),
                None => (left, top, right, bottom),
            });
        }
    });
    2 // SIMPLEREGION
}

/// The DC's bitmap as a text target, its clip, font and color (0xRRGGBB).
fn dc_target(hdc: HDC) -> Option<(Target, (i32, i32, i32, i32), usize, u32)> {
    let (bitmap, clip, font, color) =
        DCS.with(|d| d.borrow().get(&(hdc as usize)).map(|dc| (dc.bitmap, dc.clip, dc.font, dc.color)))?;
    let (px, w, h) = bitmap_pixels(bitmap)?;
    let rgb = ((color & 0xFF) << 16) | (color & 0xFF00) | ((color >> 16) & 0xFF);
    Some((Target { px, w, h }, clip.unwrap_or((0, 0, w, h)), font, rgb))
}

fn dc_font(hdc: HDC) -> HFONT {
    DCS.with(|d| d.borrow().get(&(hdc as usize)).map(|dc| dc.font).unwrap_or(0)) as HFONT
}

unsafe fn from_wide(p: PCWSTR, n: i32) -> String {
    if p.is_null() || n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize))
}

unsafe fn from_wide_z(p: PCWSTR) -> String {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    from_wide(p, n as i32)
}

pub unsafe fn TextOutW(hdc: HDC, x: i32, y: i32, s: PCWSTR, c: i32) -> BOOL {
    let text = from_wide(s, c);
    let Some((t, clip, font, rgb)) = dc_target(hdc) else { return 0 };
    with_font(font as HFONT, |f| text::draw(t, clip, x as f64, y as f64, &text, f, rgb));
    1
}

pub unsafe fn GetTextExtentPoint32W(hdc: HDC, s: PCWSTR, c: i32, psize: *mut SIZE) -> BOOL {
    let text = from_wide(s, c);
    let (w, h) = with_font(dc_font(hdc), |f| (f.width(&text).ceil() as i32, f.height));
    *psize = SIZE { cx: w, cy: h };
    1
}

pub unsafe fn DrawTextW(hdc: HDC, s: PCWSTR, c: i32, r: *mut RECT, format: u32) -> i32 {
    let text = from_wide(s, c);
    let rc = *r;
    let font = dc_font(hdc);
    let (lines, lh) = with_font(font, |f| {
        let lines = if format & DT_WORDBREAK != 0 {
            f.wrap(&text, (rc.right - rc.left).max(1) as f64)
        } else {
            text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect()
        };
        (lines, f.height)
    });
    let height = lines.len() as i32 * lh;
    if format & DT_CALCRECT != 0 {
        (*r).bottom = rc.top + height;
        return height;
    }
    if let Some((t, clip, font, rgb)) = dc_target(hdc) {
        with_font(font as HFONT, |f| {
            for (i, l) in lines.iter().enumerate() {
                let y = rc.top + i as i32 * lh;
                if y > clip.3 {
                    break;
                }
                if y + lh >= clip.1 {
                    text::draw(t, clip, rc.left as f64, y as f64, l, f, rgb);
                }
            }
        });
    }
    height
}

pub unsafe fn GetGlyphIndicesW(hdc: HDC, s: PCWSTR, c: i32, pgi: *mut u16, _fl: u32) -> u32 {
    let text = from_wide(s, c);
    let ok = with_font(dc_font(hdc), |f| f.has_glyphs(&text));
    for i in 0..c.max(0) as usize {
        *pgi.add(i) = if ok { 1 } else { 0xFFFF };
    }
    c.max(0) as u32
}

// ---------------------------------------------------------------- painting

pub unsafe fn GetDC(_hwnd: HWND) -> HDC {
    window_dc()
}

pub unsafe fn ReleaseDC(_hwnd: HWND, _hdc: HDC) -> i32 {
    1
}

pub unsafe fn BeginPaint(_hwnd: HWND, ps: *mut PAINTSTRUCT) -> HDC {
    let (w, h) = with_state(|s| s.size);
    (*ps).hdc = window_dc();
    (*ps).rcPaint = RECT { left: 0, top: 0, right: w, bottom: h };
    window_dc()
}

pub unsafe fn EndPaint(_hwnd: HWND, _ps: *const PAINTSTRUCT) -> BOOL {
    1
}

pub unsafe fn ValidateRect(_hwnd: HWND, _r: *const RECT) -> BOOL {
    1
}

pub unsafe fn InvalidateRect(_hwnd: HWND, _r: *const RECT, _erase: BOOL) -> BOOL {
    with_state(|s| {
        if let Some(w) = &s.window {
            w.request_redraw();
        }
    });
    1
}

/// Blitting the app's frame to the window: remember which bitmap to show; the shell presents it.
pub unsafe fn BitBlt(hdc: HDC, _x: i32, _y: i32, _cx: i32, _cy: i32, src: HDC, _x1: i32, _y1: i32, _rop: u32) -> BOOL {
    if hdc == window_dc() {
        let bitmap = DCS.with(|d| d.borrow().get(&(src as usize)).map(|dc| dc.bitmap));
        if let Some(b) = bitmap {
            with_state(|s| s.present_from = Some(b));
        }
    }
    1
}

// ---------------------------------------------------------------- windows and messages

fn is_edit(h: HWND) -> bool {
    with_state(|s| s.edits.contains(&(h as usize)))
}

/// Run `f` on an edit box (None if `h` isn't one).
pub fn with_edit<R>(h: HWND, f: impl FnOnce(&mut EditBox) -> R) -> Option<R> {
    if !is_edit(h) {
        return None;
    }
    Some(f(unsafe { &mut *(h as *mut EditBox) }))
}

pub unsafe fn CreateWindowExW(
    _exstyle: u32,
    _class: PCWSTR,
    name: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    _parent: HWND,
    _menu: HMENU,
    _inst: HINSTANCE,
    _param: *const c_void,
) -> HWND {
    // The app only creates EDIT children.
    let text = if name.is_null() { String::new() } else { from_wide_z(name) };
    let e = Box::new(EditBox::new(&text, style & ES_MULTILINE != 0, (x, y, w, h), style & WS_VISIBLE != 0));
    let p = Box::into_raw(e) as usize;
    with_state(|s| {
        s.edits.push(p);
        s.edits_dirty = true;
    });
    p as HWND
}

pub unsafe fn DestroyWindow(h: HWND) -> BOOL {
    if h == main_hwnd() {
        with_state(|s| s.destroy = true);
        return 1;
    }
    let found = with_state(|s| {
        let before = s.edits.len();
        s.edits.retain(|&e| e != h as usize);
        if s.focus == h as usize {
            s.focus = main_hwnd() as usize;
        }
        s.edits_dirty = true;
        s.edits.len() != before
    });
    if found {
        drop(Box::from_raw(h as *mut EditBox));
    }
    found as BOOL
}

pub unsafe fn SetWindowPos(h: HWND, _after: HWND, x: i32, y: i32, cx: i32, cy: i32, _flags: u32) -> BOOL {
    with_edit(h, |e| e.rect = (x, y, cx, cy));
    with_state(|s| s.edits_dirty = true);
    1
}

pub unsafe fn SetFocus(h: HWND) -> HWND {
    with_state(|s| {
        s.edits_dirty = true;
        std::mem::replace(&mut s.focus, h as usize) as HWND
    })
}

pub unsafe fn GetParent(_h: HWND) -> HWND {
    main_hwnd()
}

pub unsafe fn SetWindowLongPtrW(h: HWND, index: i32, value: isize) -> isize {
    if index != GWLP_WNDPROC {
        return 0;
    }
    with_edit(h, |e| std::mem::replace(&mut e.proc_, value)).unwrap_or(0)
}

pub unsafe fn CallWindowProcW(prev: WNDPROC, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match prev {
        Some(f) => f(h, msg, wp, lp),
        None => 0,
    }
}

/// Deliver a message to an edit box through its (possibly subclassed) window procedure.
pub unsafe fn call_edit(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(p) = with_edit(h, |e| e.proc_) else { return 0 };
    let f: WNDPROC = std::mem::transmute::<isize, WNDPROC>(p);
    CallWindowProcW(f, h, msg, wp, lp)
}

pub unsafe fn SendMessageW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if is_edit(h) {
        call_edit(h, msg, wp, lp)
    } else {
        0
    }
}

pub unsafe fn PostMessageW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> BOOL {
    POSTED.lock().unwrap().push_back((h as usize, msg, wp, lp));
    if let Some(w) = WAKE.lock().unwrap().as_ref() {
        w();
    }
    1
}

pub unsafe fn GetWindowTextLengthW(h: HWND) -> i32 {
    with_edit(h, |e| e.text().encode_utf16().count() as i32).unwrap_or(0)
}

pub unsafe fn GetWindowTextW(h: HWND, buf: PWSTR, max: i32) -> i32 {
    let Some(units) = with_edit(h, |e| e.text().encode_utf16().collect::<Vec<u16>>()) else { return 0 };
    if max <= 0 {
        return 0;
    }
    let n = units.len().min(max as usize - 1);
    std::ptr::copy_nonoverlapping(units.as_ptr(), buf, n);
    *buf.add(n) = 0;
    n as i32
}

pub unsafe fn SetWindowTextW(h: HWND, s: PCWSTR) -> BOOL {
    let text = from_wide_z(s);
    if h == main_hwnd() {
        with_state(|st| {
            if let Some(w) = &st.window {
                w.set_title(&text);
            }
        });
    }
    1
}

pub unsafe fn GetClientRect(_h: HWND, r: *mut RECT) -> BOOL {
    let (w, h) = with_state(|s| s.size);
    *r = RECT { left: 0, top: 0, right: w, bottom: h };
    1
}

pub unsafe fn GetDpiForWindow(_h: HWND) -> u32 {
    (96.0 * with_state(|s| s.scale)).round() as u32
}

/// Window position and size in points (what the settings file keeps on macOS).
pub unsafe fn GetWindowPlacement(_h: HWND, wp: *mut WINDOWPLACEMENT) -> BOOL {
    with_state(|s| {
        let Some(w) = &s.window else { return 0 };
        let scale = w.scale_factor();
        let pos = w.outer_position().map(|p| p.to_logical::<f64>(scale)).unwrap_or_default();
        let size = w.inner_size().to_logical::<f64>(scale);
        (*wp).rcNormalPosition = RECT {
            left: pos.x.round() as i32,
            top: pos.y.round() as i32,
            right: (pos.x + size.width).round() as i32,
            bottom: (pos.y + size.height).round() as i32,
        };
        (*wp).showCmd = if w.is_maximized() { SW_SHOWMAXIMIZED as u32 } else { SW_SHOWNORMAL as u32 };
        (*wp).flags = 0;
        1
    })
}

pub unsafe fn PostQuitMessage(_code: i32) {
    with_state(|s| s.quit = true);
}

pub unsafe fn SetCapture(h: HWND) -> HWND {
    h
}

pub unsafe fn ReleaseCapture() -> BOOL {
    1
}

pub unsafe fn TrackMouseEvent(_t: *mut TRACKMOUSEEVENT) -> BOOL {
    1
}

pub unsafe fn ScreenToClient(_h: HWND, _p: *mut POINT) -> BOOL {
    // The shell already sends wheel positions in window coordinates.
    1
}

pub unsafe fn GetKeyState(vk: i32) -> i16 {
    if with_state(|s| s.keys.contains(&(vk as u16))) {
        -0x8000
    } else {
        0
    }
}

// ---------------------------------------------------------------- timers

pub unsafe fn SetTimer(_h: HWND, id: usize, ms: u32, _f: TIMERPROC) -> usize {
    let d = Duration::from_millis(ms.max(1) as u64);
    TIMERS.with(|t| t.borrow_mut().insert(id, (d, Instant::now() + d)));
    id
}

pub unsafe fn KillTimer(_h: HWND, id: usize) -> BOOL {
    TIMERS.with(|t| t.borrow_mut().remove(&id).is_some()) as BOOL
}

/// Timers that are due now (each is rescheduled for its next tick).
pub fn due_timers(now: Instant) -> Vec<usize> {
    TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        let mut due = Vec::new();
        for (id, (d, at)) in t.iter_mut() {
            if *at <= now {
                due.push(*id);
                *at = now + *d;
            }
        }
        due
    })
}

pub fn next_timer() -> Option<Instant> {
    TIMERS.with(|t| t.borrow().values().map(|(_, at)| *at).min())
}

// ---------------------------------------------------------------- cursors

/// A custom cursor picture (straight RGBA, `w * h`), with its hotspot.
pub struct CursorImage {
    pub rgba: Vec<u8>,
    pub w: u16,
    pub h: u16,
    pub hot: (u16, u16),
}

pub fn register_cursor(img: CursorImage) -> HCURSOR {
    let h = new_handle();
    CURSORS.with(|c| c.borrow_mut().insert(h, img));
    h as HCURSOR
}

pub fn with_cursor_image<R>(h: HCURSOR, f: impl FnOnce(&CursorImage) -> R) -> Option<R> {
    CURSORS.with(|c| c.borrow().get(&(h as usize)).map(f))
}

pub unsafe fn LoadCursorW(_inst: HINSTANCE, id: PCWSTR) -> HCURSOR {
    id as HCURSOR
}

pub unsafe fn SetCursor(h: HCURSOR) -> HCURSOR {
    with_state(|s| s.want_cursor = Some(h));
    h
}

pub unsafe fn DestroyCursor(h: HCURSOR) -> BOOL {
    CURSORS.with(|c| c.borrow_mut().remove(&(h as usize)));
    1
}

// ---------------------------------------------------------------- dropped files

pub fn make_drop(files: Vec<PathBuf>, at: POINT) -> HDROP {
    let h = new_handle();
    DROPS.with(|d| d.borrow_mut().insert(h, (files, at)));
    h as HDROP
}

pub fn drop_files(h: HDROP) -> Vec<PathBuf> {
    DROPS.with(|d| d.borrow().get(&(h as usize)).map(|x| x.0.clone()).unwrap_or_default())
}

pub unsafe fn DragQueryPoint(h: HDROP, pt: *mut POINT) -> BOOL {
    if let Some(p) = DROPS.with(|d| d.borrow().get(&(h as usize)).map(|x| x.1)) {
        *pt = p;
        1
    } else {
        0
    }
}

pub unsafe fn DragFinish(h: HDROP) {
    DROPS.with(|d| d.borrow_mut().remove(&(h as usize)));
}
