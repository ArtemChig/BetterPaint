//! Application state, input handling, editing operations and frame presentation.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Instant;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteObject, EndPaint, GdiFlush, GetDC,
    InvalidateRect, ReleaseDC, ScreenToClient, SelectObject, ValidateRect, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HDC, HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
};
#[cfg(windows)]
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_ESCAPE, VK_F1, VK_F10, VK_HOME, VK_LEFT, VK_MENU, VK_OEM_4, VK_OEM_6, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PLUS, VK_ADD,
    VK_DIVIDE, VK_OEM_2, SetFocus,
    VK_SUBTRACT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP,
};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryPoint, HDROP};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::*;
#[cfg(target_os = "macos")]
use crate::mac::w32::*;

/// Defined in Win32_UI_Controls, which we don't otherwise need.
const WM_MOUSELEAVE: u32 = 0x02A3;

use crate::canvas::*;
use crate::gfx::*;
use crate::platform::{self, wide, Image, Settings};
use crate::render;
use crate::ui::{MenuCmd, MenuHit, SAction, UpdateState};

// ------------------------------------------------------------------ theme
pub const BG: u32 = 0x1B1C1F;
pub const GRID: u32 = 0x26282D;
pub const PANEL: u32 = 0x2A2C31;
pub const BORDER: u32 = 0x3C3F46;
pub const HOVER: u32 = 0x3A3D44;
pub const ACCENT: u32 = 0x3D6BFF;
pub const ICON: u32 = 0xD8DBE0;
pub const TEXT: u32 = 0xE6E8EB;
pub const TEXT_DIM: u32 = 0x8B9099;

pub const PALETTE: [u32; 11] =
    [0xFFFFFF, 0x9CA3AF, 0xFF5C5C, 0xFF9F43, 0xFFD93D, 0x4ADE80, 0x2DD4BF, 0x38BDF8, 0x6E8BFF, 0xA78BFA, 0xF472B6];
pub const PALETTE_NAMES: [&str; 11] =
    ["White", "Gray", "Red", "Orange", "Yellow", "Green", "Teal", "Sky", "Blue", "Violet", "Pink"];
pub const BRUSH_PRESETS: [f32; 4] = [2.0, 4.0, 8.0, 16.0];
pub const ERASER_PRESETS: [f32; 4] = [10.0, 24.0, 48.0, 96.0];
const SIZE_STEPS: [f32; 26] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 20.0, 24.0, 28.0, 32.0, 40.0, 48.0, 56.0, 64.0, 80.0, 96.0,
    128.0, 160.0, 200.0, 256.0, 320.0,
];
const MIN_ZOOM: f64 = 0.05;
const MAX_ZOOM: f64 = 32.0;
const UNDO_CAP: usize = 768 * 1024 * 1024;
pub const WM_APP_OPEN: u32 = WM_APP + 1;
const TIP_TIMER: usize = 1;
const SPIN_TIMER: usize = 2;
const TOAST_TIMER: usize = 3;
/// Saves the board every minute while autosave is on and there are unsaved changes.
const AUTOSAVE_TIMER: usize = 4;
/// Color of answers written by "evaluate" (=).
pub const ANSWER: u32 = 0x4ADE80;

/// A selection sent to Claude that hasn't been answered yet.
pub struct PendingEval {
    pub id: u64,
    pub rect: WRect,
    pub started: Instant,
    /// The question asked with "/" (None for "=").
    pub question: Option<String>,
    /// How the sent image maps back to the canvas (see ai::Prepared).
    pub img_w: i32,
    pub img_h: i32,
    pub pad: i32,
    pub scale: i32,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
}

/// The "/" question box (a native edit control inside a drawn card).
pub struct AskPrompt {
    pub rect: WRect,
    pub edit: HWND,
    placed: Option<IRect>,
}

/// Claude's text reply to a "/" question, shown next to the selection (not on the canvas).
pub struct AnswerCard {
    pub anchor: WRect,
    pub question: String,
    pub reply: String,
    /// How many marks Claude also drew on the canvas.
    pub drawn: usize,
    pub scroll: f32,
}

/// Posted by an edit box (lParam = the box): wParam 1 = Enter, 0 = Esc.
pub const WM_APP_ASK: u32 = WM_APP + 5;

/// A board being renamed in the Library (a native edit box over its name).
pub struct Rename {
    pub path: PathBuf,
    pub edit: HWND,
    placed: Option<IRect>,
}
/// Background of the question input box.
pub const INPUT_BG: u32 = 0x1C1D21;

static EDIT_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Subclass of the question box: Enter asks, Shift+Enter adds a line, Esc cancels.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    let shift = GetKeyState(VK_SHIFT as i32) < 0;
    match msg {
        WM_KEYDOWN if wp == VK_RETURN as usize && !shift => {
            PostMessageW(GetParent(hwnd), WM_APP_ASK, 1, hwnd as isize);
            return 0;
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            PostMessageW(GetParent(hwnd), WM_APP_ASK, 0, hwnd as isize);
            return 0;
        }
        WM_CHAR if (wp == 13 && !shift) || wp == 27 => return 0,
        WM_CHAR if wp == 1 => {
            // Ctrl+A: select all
            SendMessageW(hwnd, 0x00B1 /* EM_SETSEL */, 0, -1);
            return 0;
        }
        _ => {}
    }
    let old = EDIT_PROC.load(std::sync::atomic::Ordering::Relaxed);
    let proc_: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
    CallWindowProcW(proc_, hwnd, msg, wp, lp)
}

/// Brush outlines up to this screen radius are real Windows cursors; bigger ones are drawn by the app.
pub const HW_RING_MAX: f32 = 120.0;

enum Cur {
    Sys(*const u16),
    Ring(f32),
    /// Free Transform's curved arrow.
    Rotate,
    Hidden,
}

/// Free Transform (Ctrl+T) in progress on the floating selection.
pub struct TransformState {
    /// The pixels before the transform (re-rendered from on every change).
    pub src: crate::transform::Source,
    /// Where they were, for Esc.
    pub orig: WRect,
    pub t: crate::transform::Xform,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tool {
    Select,
    Brush,
    Eraser,
    Line,
    Arrow,
    Rect,
    Ellipse,
}
pub const TOOLS: [Tool; 7] = [Tool::Select, Tool::Brush, Tool::Eraser, Tool::Line, Tool::Arrow, Tool::Rect, Tool::Ellipse];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum UiItem {
    Tool(Tool),
    Size(u8),
    Color(u8),
    Custom,
    Undo,
    Redo,
    Grid,
    Help,
    Settings,
    Library,
}

pub struct Floating {
    pub buf: Vec<u32>,
    pub rect: WRect,
    pub txn: Txn,
    /// Downscaled copies for zoomed-out rendering, built on demand (buf never changes).
    pub mips: Vec<(usize, usize, Vec<u32>)>,
}

pub(crate) enum Drag {
    None,
    Swallow,
    Ui(UiItem),
    Pan { last: (i32, i32) },
    Stroke { st: Stroke, last: (f64, f64), r: f64 },
    Shape { st: Stroke, start: (f64, f64), tool: Tool, prev: WRect },
    SelRect { start: (i32, i32), moved: bool },
    MoveSel { anchor: (i32, i32), orig: (i32, i32) },
    ColorSV,
    ColorHue,
    /// Dragging a Free Transform handle, the inside (move) or the outside (rotate).
    Transform { kind: crate::transform::Handle, start: crate::transform::Xform, m0: (f64, f64) },
}

pub enum Deferred {
    Save(bool),
    Open,
    New,
    Close,
    SetPos(RECT),
    Message(String),
    /// Export the board as PNG.
    Export,
    /// Switch to this board file (saving or asking about the current one first).
    OpenBoard(PathBuf),
    /// The update is in place: save/ask about the board, then restart into the new version.
    RestartForUpdate,
    /// Help > About.
    About,
}

pub enum Out {
    Def,
    Ret(isize),
    Defer(Deferred, isize),
}

impl Out {
    /// The deferred work, if any (for commands run from a menu).
    fn deferred(self) -> Option<Deferred> {
        match self {
            Out::Defer(d, _) => Some(d),
            _ => None,
        }
    }
}

pub struct Fonts {
    pub us: f32,
    pub normal: HFONT,
    pub bold: HFONT,
    pub big: HFONT,
    /// Text in the question box and answer card.
    pub input: HFONT,
}

pub struct App {
    pub hwnd: HWND,
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
    pub memdc: HDC,
    dib: HBITMAP,
    orig_bmp: HGDIOBJ,
    pub dib_px: *mut u32,
    pub fonts: Fonts,
    cache: Vec<u32>,
    cache_view: Option<(f64, f64, f64, bool)>,
    pub ox: f64,
    pub oy: f64,
    pub zoom: f64,
    pub canvas: Canvas,
    undo: VecDeque<UndoEntry>,
    redo: Vec<UndoEntry>,
    undo_bytes: usize,
    next_id: u64,
    saved_id: u64,
    pub file_path: Option<PathBuf>,
    pub tool: Tool,
    pub color: u32,
    pub custom: u32,
    pub brush: f32,
    pub eraser: f32,
    pub grid: bool,
    pub sel: Option<WRect>,
    pub floating: Option<Floating>,
    pub(crate) drag: Drag,
    drag_btn: u8,
    pub mouse: (i32, i32),
    pub mouse_in: bool,
    tracking: bool,
    pub space: bool,
    pub hover: Option<UiItem>,
    pub pressed: Option<UiItem>,
    pub tooltip: Option<UiItem>,
    tip_warm: bool,
    pub popup: bool,
    pub hsv: (f32, f32, f32),
    pub help: bool,
    world_dirty: WRect,
    full_dirty: bool,
    prev_ov: Vec<(u64, Vec<IRect>)>,
    threads: usize,
    last_frame: Instant,
    wheel_acc: (f64, f64),
    /// MK_* key flags from the current mouse message (more reliable than GetKeyState).
    mods: usize,
    pub evals: Vec<PendingEval>,
    next_eval: u64,
    /// Answers that arrived mid-stroke; applied once the stroke ends.
    queued_answers: Vec<(PendingEval, crate::ai::Answer)>,
    pub ask: Option<AskPrompt>,
    pub card: Option<AnswerCard>,
    pub toast: Option<Toast>,
    /// Cached outline cursor: (radius * 4, handle).
    ring_cursor: Option<(i32, HCURSOR)>,
    // Settings screen and preferences
    pub settings_open: bool,
    pub settings_hover: Option<SAction>,
    pub update_hover: bool,
    pub autosave: bool,
    pub auto_update: bool,
    pub provider: crate::settings::Provider,
    pub use_claude_code: bool,
    pub use_codex: bool,
    install_prompt: bool,
    // AI sign-in state
    pub claude: Option<crate::ai::CliStatus>,
    pub claude_checking: bool,
    pub codex: Option<crate::ai::CliStatus>,
    pub codex_checking: bool,
    /// Anthropic API key.
    pub api_key: Option<String>,
    pub openai_key: Option<String>,
    keys_loaded: bool,
    pub key_busy: bool,
    // Updates
    pub update: UpdateState,
    // Boards and the Library
    pub library: crate::library::Library,
    pub lib_open: bool,
    pub lib_items: Vec<crate::ui::LibItem>,
    pub lib_scroll: f32,
    pub lib_hover: Option<crate::ui::LibAct>,
    pub rename: Option<Rename>,
    // Menu bar
    /// Which menu is open (index into ui::MENUS).
    pub menu_open: Option<usize>,
    /// Row whose submenu is open.
    pub menu_sub: Option<usize>,
    /// Highlighted title or row (mouse or arrow keys).
    pub menu_hot: Option<MenuHit>,
    /// The left button went down on the menus; releasing it over a row runs it.
    menu_press: bool,
    /// Right-click menu (Free Transform) at this screen position.
    pub ctx_menu: Option<(f32, f32)>,
    pub transform: Option<TransformState>,
    rotate_cursor: Option<HCURSOR>,
    /// Last left click (time, x, y), to spot double-clicks.
    last_click: (Instant, i32, i32),
    /// Set by mouse handlers for work that must run outside the window procedure's borrow.
    defer: Option<Deferred>,
    /// Restore a canvas kept by an older version and open it (after updating from it).
    pub pending_restore: bool,
    pub pending_open: Option<PathBuf>,
    title_state: Option<(Option<PathBuf>, bool)>,
    pub startup_test: Option<PathBuf>,
}

#[inline]
fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;

#[inline]
fn lp_xy(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32)
}

fn make_font(px: f32, weight: i32) -> HFONT {
    let face = wide("Segoe UI");
    unsafe { CreateFontW(-(px.round() as i32), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

fn snap_angle(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    let step = std::f64::consts::PI / 12.0;
    let ang = (dy.atan2(dx) / step).round() * step;
    (a.0 + len * ang.cos(), a.1 + len * ang.sin())
}

fn square(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let m = dx.abs().max(dy.abs());
    (a.0 + m * dx.signum(), a.1 + m * dy.signum())
}

fn draw_shape(st: &mut Stroke, cv: &mut Canvas, tool: Tool, a: (f64, f64), b: (f64, f64), r: f64, shift: bool) -> WRect {
    let mut bb = WRect::EMPTY;
    match tool {
        Tool::Line | Tool::Arrow => {
            let b = if shift { snap_angle(a, b) } else { b };
            bb = st.capsule(cv, a, b, r);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            if tool == Tool::Arrow && len > 1.0 {
                let head = (14.0 + 5.0 * r).min(len * 0.6);
                let ang = (b.1 - a.1).atan2(b.0 - a.0);
                for s in [-1.0, 1.0] {
                    let th = ang + std::f64::consts::PI + s * 0.5;
                    let p = (b.0 + head * th.cos(), b.1 + head * th.sin());
                    bb = bb.union(&st.capsule(cv, b, p, r));
                }
            }
        }
        Tool::Rect => {
            let b = if shift { square(a, b) } else { b };
            let pts = [a, (b.0, a.1), b, (a.0, b.1), a];
            for s in pts.windows(2) {
                bb = bb.union(&st.capsule(cv, s[0], s[1], r));
            }
        }
        Tool::Ellipse => {
            let b = if shift { square(a, b) } else { b };
            let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let (rx, ry) = (((b.0 - a.0) / 2.0).abs(), ((b.1 - a.1) / 2.0).abs());
            if rx < 0.5 && ry < 0.5 {
                bb = st.capsule(cv, (cx, cy), (cx, cy), r);
            } else {
                let per = std::f64::consts::TAU * ((rx * rx + ry * ry) / 2.0).sqrt();
                let n = ((per / 3.0) as usize).clamp(16, 1500);
                let pt = |i: usize| {
                    let t = i as f64 / n as f64 * std::f64::consts::TAU;
                    (cx + rx * t.cos(), cy + ry * t.sin())
                };
                let mut p0 = pt(0);
                for i in 1..=n {
                    let p1 = pt(i);
                    bb = bb.union(&st.capsule(cv, p0, p1, r));
                    p0 = p1;
                }
            }
        }
        _ => {}
    }
    bb
}

impl App {
    pub fn new(hwnd: HWND, s: &Settings) -> Box<App> {
        let (memdc, dpi) = unsafe {
            let sdc = GetDC(hwnd);
            let m = CreateCompatibleDC(sdc);
            ReleaseDC(hwnd, sdc);
            (m, GetDpiForWindow(hwnd).max(96))
        };
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
        let mut app = Box::new(App {
            hwnd,
            w: 0,
            h: 0,
            dpi,
            memdc,
            dib: null_mut(),
            orig_bmp: null_mut(),
            dib_px: null_mut(),
            fonts: Fonts { us: 0.0, normal: null_mut(), bold: null_mut(), big: null_mut(), input: null_mut() },
            cache: Vec::new(),
            cache_view: None,
            ox: 0.0,
            oy: 0.0,
            zoom: 1.0,
            canvas: Canvas::default(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            next_id: 0,
            saved_id: 0,
            file_path: None,
            tool: Tool::Brush,
            color: s.color,
            custom: s.custom,
            brush: s.brush,
            eraser: s.eraser,
            grid: s.grid,
            sel: None,
            floating: None,
            drag: Drag::None,
            drag_btn: 0,
            mouse: (-1000, -1000),
            mouse_in: false,
            tracking: false,
            space: false,
            hover: None,
            pressed: None,
            tooltip: None,
            tip_warm: false,
            popup: false,
            hsv: rgb_to_hsv(s.custom),
            help: false,
            world_dirty: WRect::EMPTY,
            full_dirty: true,
            prev_ov: Vec::new(),
            threads,
            last_frame: Instant::now(),
            wheel_acc: (0.0, 0.0),
            mods: 0,
            evals: Vec::new(),
            next_eval: 0,
            queued_answers: Vec::new(),
            ask: None,
            card: None,
            toast: None,
            ring_cursor: None,
            settings_open: false,
            settings_hover: None,
            update_hover: false,
            autosave: s.autosave,
            auto_update: s.auto_update,
            provider: s.provider,
            use_claude_code: s.use_claude_code,
            use_codex: s.use_codex,
            install_prompt: s.install_prompt,
            claude: None,
            claude_checking: false,
            codex: None,
            codex_checking: false,
            api_key: None,
            openai_key: None,
            keys_loaded: false,
            key_busy: false,
            update: UpdateState::Idle,
            library: crate::library::Library::load(),
            lib_open: false,
            lib_items: Vec::new(),
            lib_scroll: 0.0,
            lib_hover: None,
            rename: None,
            menu_open: None,
            menu_sub: None,
            menu_hot: None,
            menu_press: false,
            ctx_menu: None,
            transform: None,
            rotate_cursor: None,
            last_click: (Instant::now(), -1000, -1000),
            defer: None,
            pending_restore: false,
            pending_open: None,
            title_state: None,
            startup_test: None,
        });
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(hwnd, &mut rc) };
        app.resize(rc.right - rc.left, rc.bottom - rc.top);
        app
    }

    // -------------------------------------------------------------- basics

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn invalidate(&self) {
        let r = RECT { left: 0, top: 0, right: 1, bottom: 1 };
        unsafe { InvalidateRect(self.hwnd, &r, 0) };
    }

    fn mark_world(&mut self, r: WRect) {
        if !r.is_empty() {
            self.world_dirty = self.world_dirty.union(&r);
            self.invalidate();
        }
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        if w == self.w && h == self.h && !self.dib_px.is_null() {
            return;
        }
        unsafe {
            if !self.dib.is_null() {
                SelectObject(self.memdc, self.orig_bmp);
                DeleteObject(self.dib);
                self.dib = null_mut();
                self.dib_px = null_mut();
            }
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            let mut bits = null_mut();
            let dib = CreateDIBSection(self.memdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dib.is_null() || bits.is_null() {
                return;
            }
            let old = SelectObject(self.memdc, dib);
            if self.orig_bmp.is_null() {
                self.orig_bmp = old;
            }
            self.dib = dib;
            self.dib_px = bits as *mut u32;
        }
        self.w = w;
        self.h = h;
        self.cache = vec![0u32; (w as usize) * (h as usize)];
        self.full_dirty = true;
        self.ensure_fonts();
        self.invalidate();
    }

    pub fn ensure_fonts(&mut self) {
        let us = self.layout().us;
        if (us - self.fonts.us).abs() < 0.01 && !self.fonts.normal.is_null() {
            return;
        }
        unsafe {
            for f in [self.fonts.normal, self.fonts.bold, self.fonts.big, self.fonts.input] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
        self.fonts = Fonts {
            us,
            normal: make_font(13.0 * us, 400),
            bold: make_font(13.0 * us, 600),
            big: make_font(17.0 * us, 600),
            input: make_font(15.0 * us, 400),
        };
        if let Some(a) = &mut self.ask {
            a.placed = None;
            unsafe { SendMessageW(a.edit, WM_SETFONT, self.fonts.input as usize, 1) };
        }
    }

    pub fn wxf(&self, sx: i32) -> f64 {
        (sx as f64 + 0.5 - self.ox) / self.zoom
    }
    pub fn wyf(&self, sy: i32) -> f64 {
        (sy as f64 + 0.5 - self.oy) / self.zoom
    }
    pub fn wxi(&self, sx: i32) -> i32 {
        self.wxf(sx).floor() as i32
    }
    pub fn wyi(&self, sy: i32) -> i32 {
        self.wyf(sy).floor() as i32
    }

    /// Screen pixels that may show world rect `r` (clipped to the window).
    pub fn world_to_screen(&self, r: WRect) -> IRect {
        let a = 1i32 << render::mip_level(self.zoom);
        let x0 = r.x0.div_euclid(a) * a;
        let y0 = r.y0.div_euclid(a) * a;
        let x1 = (r.x1.saturating_add(a - 1)).div_euclid(a) * a;
        let y1 = (r.y1.saturating_add(a - 1)).div_euclid(a) * a;
        let z = self.zoom;
        IRect::new(
            (self.ox + x0 as f64 * z).floor() as i32 - 2,
            (self.oy + y0 as f64 * z).floor() as i32 - 2,
            (self.ox + x1 as f64 * z).ceil() as i32 + 2,
            (self.oy + y1 as f64 * z).ceil() as i32 + 2,
        )
        .intersect(&IRect::new(0, 0, self.w, self.h))
    }

    /// Exact screen rectangle of a world rect (for outlines).
    pub fn sel_screen(&self, r: WRect) -> IRect {
        let z = self.zoom;
        IRect::new(
            (self.ox + r.x0 as f64 * z).round() as i32,
            (self.oy + r.y0 as f64 * z).round() as i32,
            (self.ox + r.x1 as f64 * z).round() as i32,
            (self.oy + r.y1 as f64 * z).round() as i32,
        )
    }

    pub fn cur_size(&self) -> f32 {
        if self.tool == Tool::Eraser {
            self.eraser
        } else {
            self.brush
        }
    }

    fn set_cur_size(&mut self, v: f32) {
        if self.tool == Tool::Eraser {
            self.eraser = v;
        } else {
            self.brush = v;
        }
        self.invalidate();
    }

    fn step_size(&mut self, dir: i32) {
        let cur = self.cur_size();
        let v = if dir > 0 {
            SIZE_STEPS.iter().copied().find(|&s| s > cur + 0.01).unwrap_or(cur)
        } else {
            SIZE_STEPS.iter().rev().copied().find(|&s| s < cur - 0.01).unwrap_or(cur)
        };
        self.set_cur_size(v);
    }

    fn top_id(&self) -> u64 {
        self.undo.back().map_or(0, |e| e.id)
    }

    pub fn has_content(&self) -> bool {
        !self.canvas.tiles.is_empty() || self.floating.is_some()
    }

    pub fn is_dirty(&self) -> bool {
        self.top_id() != self.saved_id || self.floating.is_some()
    }

    pub fn needs_save_prompt(&self) -> bool {
        self.is_dirty() && (self.has_content() || self.file_path.is_some())
    }

    pub fn doc_name(&self) -> String {
        self.file_path.as_deref().map(crate::board::name_of).unwrap_or_else(|| "Untitled board".into())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.floating.is_some()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Nothing in progress that a background autosave could disturb.
    fn drag_idle(&self) -> bool {
        matches!(self.drag, Drag::None) && self.floating.is_none() && self.ask.is_none()
    }

    fn ctrl(&self) -> bool {
        self.mods & MK_CONTROL != 0 || key_down(VK_CONTROL)
    }

    fn shift(&self) -> bool {
        self.mods & MK_SHIFT != 0 || key_down(VK_SHIFT)
    }

    fn is_drawing(&self) -> bool {
        matches!(self.drag, Drag::Stroke { .. } | Drag::Shape { .. })
    }

    // -------------------------------------------------------------- presenting

    fn compose(&mut self, sr: IRect) {
        if sr.is_empty() {
            return;
        }
        let level = render::mip_level(self.zoom);
        if level > 0 {
            let m = 2i32 << level;
            let wr = WRect::new(self.wxi(sr.x0) - m, self.wyi(sr.y0) - m, self.wxi(sr.x1) + m, self.wyi(sr.y1) + m);
            let (a, b, c, d) = wr.tiles();
            self.canvas.ensure_mips(a, b, c, d);
            if let Some(f) = &mut self.floating {
                if f.mips.len() < level as usize {
                    f.mips = render::build_image_mips(&f.buf, f.rect.w() as usize, f.rect.h() as usize, level);
                }
            }
        }
        let params = render::Params {
            canvas: &self.canvas,
            ox: self.ox,
            oy: self.oy,
            zoom: self.zoom,
            level,
            bg: BG,
            grid: if self.grid { Some((GRID, render::grid_spacing(self.zoom))) } else { None },
            floating: self.floating.as_ref().map(|f| render::Float { buf: &f.buf, rect: f.rect, mips: &f.mips }),
        };
        render::compose(&mut self.cache, self.w as usize, sr, &params, self.threads);
    }

    pub fn frame(&mut self, hdc: HDC, sys: Option<IRect>) {
        if self.w <= 0 || self.h <= 0 || self.dib_px.is_null() {
            return;
        }
        self.ensure_fonts();
        self.place_ask();
        self.place_rename();
        let screen = IRect::new(0, 0, self.w, self.h);
        let mut rects: Vec<IRect> = Vec::new();
        let mut full = false;
        match self.cache_view {
            Some((cox, coy, cz, cg)) if !self.full_dirty && cz == self.zoom && cg == self.grid => {
                let dx = (self.ox - cox).round() as i64;
                let dy = (self.oy - coy).round() as i64;
                if dx != 0 || dy != 0 {
                    full = true;
                    if dx.abs() >= self.w as i64 || dy.abs() >= self.h as i64 {
                        self.compose(screen);
                    } else {
                        for strip in render::scroll(&mut self.cache, self.w, self.h, dx as i32, dy as i32) {
                            self.compose(strip);
                        }
                    }
                }
            }
            _ => {
                self.compose(screen);
                full = true;
                self.world_dirty = WRect::EMPTY;
            }
        }
        self.full_dirty = false;
        self.cache_view = Some((self.ox, self.oy, self.zoom, self.grid));
        if !self.world_dirty.is_empty() {
            let sr = self.world_to_screen(self.world_dirty);
            self.world_dirty = WRect::EMPTY;
            if !sr.is_empty() {
                self.compose(sr);
                rects.push(sr);
            }
        }
        let ov = self.overlay_states();
        if full {
            rects.clear();
            rects.push(screen);
        } else {
            for (i, cur) in ov.iter().enumerate() {
                let prev = self.prev_ov.get(i);
                if prev.map(|p| p.0) != Some(cur.0) {
                    if let Some(p) = prev {
                        rects.extend_from_slice(&p.1);
                    }
                    rects.extend_from_slice(&cur.1);
                }
            }
            if let Some(r) = sys {
                rects.push(r);
            }
        }
        let w = self.w as usize;
        let mut drawn: Vec<IRect> = Vec::with_capacity(rects.len());
        for r in rects {
            let r = r.intersect(&screen);
            if r.is_empty() || drawn.iter().any(|d| d.union(&r) == *d) {
                continue;
            }
            unsafe {
                GdiFlush();
                let dib = std::slice::from_raw_parts_mut(self.dib_px, w * self.h as usize);
                for y in r.y0..r.y1 {
                    let o = y as usize * w;
                    dib[o + r.x0 as usize..o + r.x1 as usize].copy_from_slice(&self.cache[o + r.x0 as usize..o + r.x1 as usize]);
                }
            }
            self.draw_overlays(r);
            drawn.push(r);
        }
        unsafe {
            GdiFlush();
            for r in &drawn {
                BitBlt(hdc, r.x0, r.y0, r.w(), r.h(), self.memdc, r.x0, r.y0, SRCCOPY);
            }
        }
        self.prev_ov = ov;
        self.last_frame = Instant::now();
        self.update_title();
    }

    /// Save what the window shows as a PNG (for tests that check the UI without driving it).
    fn snapshot(&self, path: &Path) {
        let n = (self.w * self.h) as usize;
        let px: Vec<u32> = unsafe { std::slice::from_raw_parts(self.dib_px, n) }.iter().map(|p| p | 0xFF00_0000).collect();
        let _ = platform::save_png(path, self.w, self.h, &px);
    }

    fn present_now(&mut self) {
        unsafe {
            let hdc = GetDC(self.hwnd);
            self.frame(hdc, None);
            ReleaseDC(self.hwnd, hdc);
            ValidateRect(self.hwnd, std::ptr::null());
        }
    }

    pub fn update_title(&mut self) {
        let dirty = self.is_dirty() && (self.has_content() || self.file_path.is_some());
        let st = (self.file_path.clone(), dirty);
        if self.title_state.as_ref() == Some(&st) {
            return;
        }
        self.title_state = Some(st);
        let t = if self.file_path.is_none() && !dirty {
            "BetterPaint".to_string()
        } else {
            format!("{}{} - BetterPaint", self.doc_name(), if dirty { "*" } else { "" })
        };
        let wt = wide(&t);
        unsafe { SetWindowTextW(self.hwnd, wt.as_ptr()) };
    }

    // -------------------------------------------------------------- messages

    pub fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Out {
        let out = self.handle_msg(msg, wp, lp);
        match (self.defer.take(), out) {
            (Some(d), Out::Ret(v)) => Out::Defer(d, v),
            (Some(d), Out::Def) => Out::Defer(d, 0),
            (_, out) => out,
        }
    }

    fn handle_msg(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Out {
        match msg {
            WM_PAINT => {
                unsafe {
                    // BeginPaint's DC is clipped to the invalid region (we only invalidate a 1x1
                    // pixel as a "frame needed" signal), so validate here and blit through an
                    // unclipped window DC.
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    BeginPaint(self.hwnd, &mut ps);
                    let rc = ps.rcPaint;
                    EndPaint(self.hwnd, &ps);
                    let hdc = GetDC(self.hwnd);
                    self.frame(hdc, Some(IRect::new(rc.left, rc.top, rc.right, rc.bottom)));
                    ReleaseDC(self.hwnd, hdc);
                }
                // Snapshot tests of the Library wait for the previews to load.
                let waiting = self.lib_open && self.lib_items.iter().any(|i| !i.loaded);
                if let Some(p) = self.startup_test.take_if(|_| !waiting) {
                    if let Some(out) = std::env::var_os("BP_SNAPSHOT") {
                        self.snapshot(Path::new(&out));
                    }
                    let ms = crate::ms_since_process_start();
                    let _ = std::fs::write(p, format!("{ms:.1}"));
                    unsafe { PostQuitMessage(0) };
                }
                Out::Ret(0)
            }
            WM_ERASEBKGND => Out::Ret(1),
            WM_SIZE => {
                if wp as u32 != SIZE_MINIMIZED {
                    let (w, h) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
                    self.resize(w, h);
                }
                Out::Ret(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = lp_xy(lp);
                self.mods = wp;
                self.on_move(x, y);
                Out::Ret(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let (x, y) = lp_xy(lp);
                let b = match msg {
                    WM_LBUTTONDOWN => 1,
                    WM_RBUTTONDOWN => 2,
                    _ => 3,
                };
                self.mods = wp;
                self.on_down(b, x, y);
                self.apply_cursor();
                Out::Ret(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                let (x, y) = lp_xy(lp);
                let b = match msg {
                    WM_LBUTTONUP => 1,
                    WM_RBUTTONUP => 2,
                    _ => 3,
                };
                self.on_up(b, x, y);
                Out::Ret(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
                let (sx, sy) = lp_xy(lp);
                let mut pt = POINT { x: sx, y: sy };
                unsafe { ScreenToClient(self.hwnd, &mut pt) };
                self.mods = wp & 0xFFFF;
                self.on_wheel(delta, msg == WM_MOUSEHWHEEL, pt.x, pt.y);
                if self.mouse_in {
                    self.apply_cursor();
                }
                Out::Ret(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.mouse_in = false;
                self.hover = None;
                self.tooltip = None;
                self.invalidate();
                Out::Ret(0)
            }
            WM_SETCURSOR => {
                if (lp & 0xFFFF) as u32 == HTCLIENT {
                    self.apply_cursor();
                    Out::Ret(1)
                } else {
                    Out::Def
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let out = self.on_key(wp as u16, true, msg == WM_SYSKEYDOWN, lp);
                if self.mouse_in {
                    self.apply_cursor();
                }
                out
            }
            WM_KEYUP | WM_SYSKEYUP => self.on_key(wp as u16, false, msg == WM_SYSKEYUP, lp),
            // Alt+letter that opened a menu: no "ding".
            WM_SYSCHAR => {
                let c = (wp as u8 as char).to_ascii_uppercase();
                if self.menu_open.is_some() || crate::ui::MENUS.iter().any(|m| m.1 == c) {
                    Out::Ret(0)
                } else {
                    Out::Def
                }
            }
            WM_TIMER => {
                match wp {
                    TIP_TIMER => {
                        unsafe { KillTimer(self.hwnd, TIP_TIMER) };
                        if self.hover.is_some() && matches!(self.drag, Drag::None) {
                            self.tooltip = self.hover;
                            self.tip_warm = true;
                            self.invalidate();
                        }
                    }
                    SPIN_TIMER => {
                        if self.evals.is_empty() {
                            unsafe { KillTimer(self.hwnd, SPIN_TIMER) };
                        }
                        self.invalidate();
                    }
                    TOAST_TIMER => {
                        unsafe { KillTimer(self.hwnd, TOAST_TIMER) };
                        self.toast = None;
                        self.invalidate();
                    }
                    AUTOSAVE_TIMER => {
                        if self.autosave && self.drag_idle() {
                            if let Err(e) = self.autosave_now() {
                                self.show_toast(format!("Autosave failed: {e}"), true);
                            }
                        }
                    }
                    _ => {}
                }
                Out::Ret(0)
            }
            crate::bg::WM_APP_BG => self.receive_bg(),
            WM_APP_ASK => {
                if self.rename.as_ref().is_some_and(|r| r.edit as isize == lp) {
                    if wp == 1 {
                        self.commit_rename();
                    } else {
                        self.cancel_rename();
                    }
                } else if wp == 1 {
                    self.submit_ask();
                } else {
                    self.close_ask();
                }
                Out::Ret(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != self.hwnd {
                    self.finish_drag(false);
                }
                Out::Ret(0)
            }
            WM_KILLFOCUS => {
                self.space = false;
                self.finish_drag(false);
                Out::Def
            }
            WM_DPICHANGED => {
                self.dpi = ((wp & 0xFFFF) as u32).max(96);
                self.full_dirty = true;
                self.ensure_fonts();
                let r = unsafe { *(lp as *const RECT) };
                Out::Defer(Deferred::SetPos(r), 0)
            }
            WM_GETMINMAXINFO => {
                let mmi = lp as *mut MINMAXINFO;
                let s = self.scale();
                unsafe {
                    (*mmi).ptMinTrackSize = POINT { x: (420.0 * s) as i32, y: (300.0 * s) as i32 };
                }
                Out::Ret(0)
            }
            WM_DROPFILES => {
                let hdrop = wp as HDROP;
                let files = platform::dropped_files(hdrop);
                let mut pt = POINT { x: 0, y: 0 };
                unsafe {
                    DragQueryPoint(hdrop, &mut pt);
                    DragFinish(hdrop);
                }
                if let Some(b) = files.iter().find(|f| crate::board::is_board_path(f)) {
                    return Out::Defer(Deferred::OpenBoard(b.clone()), 0);
                }
                if let Some(p) = platform::first_image(&files) {
                    match platform::load_image_file(&p) {
                        Ok(img) => self.place_image(img, Some((pt.x, pt.y))),
                        Err(e) => return Out::Defer(Deferred::Message(e), 0),
                    }
                }
                Out::Ret(0)
            }
            WM_APP_OPEN => {
                // Canvases kept by older versions move into the Library (opened if we just updated).
                let open_recovered = std::mem::take(&mut self.pending_restore);
                self.migrate_kept_canvas(open_recovered);
                if let Some(p) = self.pending_open.take() {
                    let res = if crate::board::is_board_path(&p) {
                        self.open_board(&p)
                    } else {
                        let as_doc = !self.has_content();
                        self.open_path(p, as_doc)
                    };
                    if let Err(e) = res {
                        return Out::Defer(Deferred::Message(e), 0);
                    }
                }
                unsafe { SetTimer(self.hwnd, AUTOSAVE_TIMER, 60_000, None) };
                Out::Ret(0)
            }
            WM_CLOSE => Out::Defer(Deferred::Close, 0),
            WM_DESTROY => {
                self.save_settings();
                unsafe { PostQuitMessage(0) };
                Out::Ret(0)
            }
            _ => Out::Def,
        }
    }

    // -------------------------------------------------------------- cursor

    /// Screen-space radius of the brush outline under the mouse, when a drawing tool is active there.
    pub fn brush_radius(&self) -> Option<f32> {
        let (x, y) = self.mouse;
        let size = match &self.drag {
            Drag::Stroke { r, .. } => (*r * 2.0) as f32,
            Drag::Shape { .. } => self.brush,
            Drag::None => {
                if self.help || self.popup || self.settings_open || self.lib_open || self.space || self.over_ui(x, y) {
                    return None;
                }
                match self.tool {
                    Tool::Select => return None,
                    Tool::Eraser => self.eraser,
                    _ => self.brush,
                }
            }
            _ => return None,
        };
        // Tiny brushes still get a findable circle.
        Some((size * 0.5 * self.zoom as f32).max(3.0))
    }

    fn cursor_kind(&self) -> Cur {
        let (x, y) = self.mouse;
        let ring = |r: f32| if r <= HW_RING_MAX { Cur::Ring(r) } else { Cur::Hidden };
        match self.drag {
            Drag::Pan { .. } | Drag::MoveSel { .. } => return Cur::Sys(IDC_SIZEALL),
            Drag::Ui(_) | Drag::ColorSV | Drag::ColorHue | Drag::Swallow => return Cur::Sys(IDC_ARROW),
            Drag::SelRect { .. } => return Cur::Sys(IDC_CROSS),
            Drag::Transform { kind, .. } => return self.transform_cursor(kind),
            Drag::Stroke { .. } | Drag::Shape { .. } => return self.brush_radius().map_or(Cur::Sys(IDC_CROSS), ring),
            Drag::None => {}
        }
        if self.help || self.popup || self.settings_open || self.lib_open || self.over_ui(x, y) {
            let hand = self.update_hover || self.settings_hover.is_some() || (self.lib_open && self.lib_hover.is_some());
            return Cur::Sys(if hand { IDC_HAND } else { IDC_ARROW });
        }
        if self.space {
            return Cur::Sys(IDC_SIZEALL);
        }
        if self.transform.is_some() {
            return self.transform_cursor(self.transform_hit(x, y));
        }
        if self.tool == Tool::Select {
            let (wx, wy) = (self.wxi(x), self.wyi(y));
            let over_sel = self.floating.as_ref().is_some_and(|f| f.rect.contains(wx, wy))
                || self.sel.is_some_and(|r| r.contains(wx, wy));
            return Cur::Sys(if over_sel { IDC_SIZEALL } else { IDC_CROSS });
        }
        self.brush_radius().map_or(Cur::Sys(IDC_CROSS), ring)
    }

    /// Set the mouse cursor. Drawing tools get a Photoshop-style outline circle of the brush
    /// size, built as a real cursor (moves with zero lag); huge brushes are drawn by the app.
    pub fn apply_cursor(&mut self) {
        let h = match self.cursor_kind() {
            Cur::Sys(id) => unsafe { LoadCursorW(null_mut(), id) },
            Cur::Hidden => null_mut(),
            Cur::Rotate => *self.rotate_cursor.get_or_insert_with(platform::rotate_cursor),
            Cur::Ring(r) => {
                let key = (r * 4.0).round() as i32;
                match self.ring_cursor {
                    Some((k, h)) if k == key => h,
                    _ => {
                        let h = platform::ring_cursor(r);
                        if let Some((_, old)) = self.ring_cursor.replace((key, h)) {
                            unsafe { SetCursor(h) };
                            unsafe { DestroyCursor(old) };
                        }
                        h
                    }
                }
            }
        };
        unsafe { SetCursor(h) };
    }

    // -------------------------------------------------------------- mouse

    fn on_down(&mut self, btn: u8, x: i32, y: i32) {
        self.mouse = (x, y);
        if !matches!(self.drag, Drag::None) {
            return;
        }
        unsafe {
            SetCapture(self.hwnd);
            KillTimer(self.hwnd, TIP_TIMER);
        }
        self.drag_btn = btn;
        self.tooltip = None;
        self.invalidate();
        let ctrl = self.ctrl();
        let alt = key_down(VK_MENU);

        if self.settings_open {
            self.drag = Drag::Swallow;
            if btn == 1 {
                if let Some(a) = self.settings_hit(x, y) {
                    self.settings_action(a);
                } else if !self.settings_layout().panel.contains(x, y) {
                    self.settings_open = false;
                }
            }
            return;
        }
        if btn == 1 && self.update_pill().is_some_and(|(r, _)| r.contains(x, y)) {
            self.close_menu();
            self.drag = Drag::Swallow;
            self.install_update();
            return;
        }
        let mh = self.menu_hit(x, y);
        if self.menu_open.is_some() || self.ctx_menu.is_some() || mh.is_some() {
            self.drag = Drag::Swallow;
            if self.rename.is_some() {
                self.commit_rename();
            }
            match mh {
                Some(MenuHit::Title(i)) if btn == 1 => {
                    if self.menu_open == Some(i) {
                        self.close_menu();
                    } else {
                        self.open_menu(i, false);
                        self.menu_press = true;
                    }
                }
                Some(MenuHit::Item(_) | MenuHit::SubItem(_) | MenuHit::CtxItem(_) | MenuHit::Panel) => self.menu_press = btn == 1,
                // A click anywhere else closes the menu (and does nothing else).
                _ => self.close_menu(),
            }
            self.invalidate();
            return;
        }
        if self.lib_open {
            self.drag = Drag::Swallow;
            if self.rename.is_some() {
                // Clicking anywhere else finishes the rename (like Explorer).
                self.commit_rename();
                return;
            }
            if btn == 1 {
                if let Some(a) = self.lib_hit(x, y) {
                    self.lib_action(a);
                }
            }
            return;
        }
        if self.ask.is_some() {
            // Clicking away from the question box cancels it.
            if !self.ask_layout().is_some_and(|(card, _)| card.contains(x, y)) {
                self.close_ask();
            }
            self.drag = Drag::Swallow;
            return;
        }
        if let Some(l) = self.card_layout() {
            if l.panel.contains(x, y) {
                self.drag = Drag::Swallow;
                if btn == 1 && l.close.contains(x, y) {
                    self.card = None;
                } else if btn == 1 && l.copy.contains(x, y) {
                    let text = self.card.as_ref().map(|c| c.reply.clone()).unwrap_or_default();
                    if platform::clipboard_set_text(self.hwnd, &text) {
                        self.show_toast("Answer copied.".into(), false);
                    }
                }
                return;
            }
        }
        if self.help {
            self.help = false;
            self.drag = Drag::Swallow;
            return;
        }
        if self.popup {
            let (panel, sv, hue) = self.popup_rects();
            if btn == 1 && sv.contains(x, y) {
                self.drag = Drag::ColorSV;
                self.drag_color(x, y, false);
                return;
            }
            if btn == 1 && hue.contains(x, y) {
                self.drag = Drag::ColorHue;
                self.drag_color(x, y, true);
                return;
            }
            if panel.contains(x, y) {
                self.drag = Drag::Swallow;
                return;
            }
            self.popup = false;
            let hit = self.hit_ui(x, y);
            if hit.is_none() || hit == Some(UiItem::Custom) {
                self.drag = Drag::Swallow;
                return;
            }
        }
        if btn == 1 {
            if let Some(it) = self.hit_ui(x, y) {
                self.pressed = Some(it);
                self.drag = Drag::Ui(it);
                return;
            }
        }
        if self.layout().panel.contains(x, y) {
            self.drag = Drag::Swallow;
            return;
        }
        if btn == 1 && self.zoom_rect().contains(x, y) {
            self.set_zoom_center(1.0);
            self.drag = Drag::Swallow;
            return;
        }
        if self.transform.is_some() && btn != 3 && !(btn == 1 && self.space) {
            self.transform_down(btn, x, y);
            return;
        }
        if btn == 3 || (btn == 1 && self.space) || (btn == 2 && self.tool == Tool::Select) {
            self.drag = Drag::Pan { last: (x, y) };
            self.apply_cursor();
            return;
        }
        if btn == 1 && alt {
            self.eyedrop(x, y);
            self.drag = Drag::Swallow;
            return;
        }
        let p = (self.wxf(x), self.wyf(y));
        if btn == 2 {
            self.begin_stroke(true, p);
            return;
        }
        if btn != 1 {
            self.drag = Drag::Swallow;
            return;
        }
        match self.tool {
            Tool::Select => self.select_down(x, y, ctrl),
            Tool::Brush => self.begin_stroke(false, p),
            Tool::Eraser => self.begin_stroke(true, p),
            t => {
                self.commit_floating();
                self.sel = None;
                let r = self.brush as f64 / 2.0;
                let mut st = Stroke::new(false, 0xFF00_0000 | self.color);
                let bb = draw_shape(&mut st, &mut self.canvas, t, p, p, r, false);
                self.mark_world(bb);
                self.drag = Drag::Shape { st, start: p, tool: t, prev: bb };
            }
        }
    }

    fn begin_stroke(&mut self, erase: bool, p: (f64, f64)) {
        self.commit_floating();
        self.sel = None;
        let size = if erase { self.eraser } else { self.brush } as f64;
        let r = size / 2.0;
        let mut st = Stroke::new(erase, 0xFF00_0000 | self.color);
        let bb = st.capsule(&mut self.canvas, p, p, r);
        self.mark_world(bb);
        self.drag = Drag::Stroke { st, last: p, r };
    }

    fn select_down(&mut self, x: i32, y: i32, ctrl: bool) {
        let (wx, wy) = (self.wxi(x), self.wyi(y));
        if let Some(f) = &mut self.floating {
            if f.rect.contains(wx, wy) {
                if ctrl {
                    let Floating { buf, rect, txn, .. } = &mut *f;
                    self.canvas.stamp(txn, buf, *rect);
                    self.world_dirty = self.world_dirty.union(rect);
                }
                self.drag = Drag::MoveSel { anchor: (x, y), orig: (f.rect.x0, f.rect.y0) };
                self.apply_cursor();
                return;
            }
        }
        if let Some(r) = self.sel {
            if r.contains(wx, wy) {
                self.lift(r, ctrl);
                self.drag = Drag::MoveSel { anchor: (x, y), orig: (r.x0, r.y0) };
                self.apply_cursor();
                return;
            }
        }
        self.commit_floating();
        self.sel = None;
        self.drag = Drag::SelRect { start: (wx, wy), moved: false };
    }

    fn on_move(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        self.mouse_in = true;
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe { TrackMouseEvent(&mut t) };
            self.tracking = true;
        }
        if matches!(self.drag, Drag::None) || self.menu_press {
            self.menu_hover(x, y);
        }
        if matches!(self.drag, Drag::None) {
            let sh = if self.settings_open { self.settings_hit(x, y) } else { None };
            let uh = !self.settings_open && self.update_pill().is_some_and(|(r, _)| r.contains(x, y));
            if sh != self.settings_hover || uh != self.update_hover {
                self.settings_hover = sh;
                self.update_hover = uh;
            }
            self.lib_hover = if self.lib_open && !self.settings_open { self.lib_hit(x, y) } else { None };
            let h = if self.settings_open || self.lib_open || self.menu_open.is_some() { None } else { self.hit_ui(x, y) };
            if h != self.hover {
                self.hover = h;
                self.tooltip = None;
                unsafe {
                    if h.is_some() {
                        SetTimer(self.hwnd, TIP_TIMER, if self.tip_warm { 60 } else { 550 }, None);
                    } else {
                        KillTimer(self.hwnd, TIP_TIMER);
                        if !self.layout().panel.contains(x, y) {
                            self.tip_warm = false;
                        }
                    }
                }
            }
            self.invalidate();
            return;
        }
        let (wxf, wyf) = (self.wxf(x), self.wyf(y));
        let (wx, wy) = (self.wxi(x), self.wyi(y));
        let shift = self.shift();
        let hit = if matches!(self.drag, Drag::Ui(_)) { self.hit_ui(x, y) } else { None };
        let zoom = self.zoom;
        let mut dirty = WRect::EMPTY;
        let mut color_drag = None;
        let mut xf_drag = None;
        match &mut self.drag {
            Drag::Pan { last } => {
                let (dx, dy) = (x - last.0, y - last.1);
                *last = (x, y);
                self.ox += dx as f64;
                self.oy += dy as f64;
            }
            Drag::Stroke { st, last, r } => {
                if (wxf, wyf) != *last {
                    dirty = st.capsule(&mut self.canvas, *last, (wxf, wyf), *r);
                    *last = (wxf, wyf);
                }
            }
            Drag::Shape { st, start, tool, prev } => {
                st.reset_region(&mut self.canvas, *prev);
                let r = self.brush as f64 / 2.0;
                let bb = draw_shape(st, &mut self.canvas, *tool, *start, (wxf, wyf), r, shift);
                dirty = prev.union(&bb);
                *prev = bb;
            }
            Drag::SelRect { start, moved } => {
                if (wx, wy) != *start {
                    *moved = true;
                }
                if *moved {
                    self.sel = Some(WRect::new(start.0.min(wx), start.1.min(wy), start.0.max(wx) + 1, start.1.max(wy) + 1));
                }
            }
            Drag::MoveSel { anchor, orig } => {
                if let Some(f) = &mut self.floating {
                    let nx = orig.0 + ((x - anchor.0) as f64 / zoom).round() as i32;
                    let ny = orig.1 + ((y - anchor.1) as f64 / zoom).round() as i32;
                    if nx != f.rect.x0 || ny != f.rect.y0 {
                        let old = f.rect;
                        f.rect = old.offset(nx - old.x0, ny - old.y0);
                        dirty = old.union(&f.rect);
                    }
                }
            }
            Drag::ColorSV => color_drag = Some(false),
            Drag::ColorHue => color_drag = Some(true),
            Drag::Transform { kind, start, m0 } => xf_drag = Some((*kind, *start, *m0)),
            Drag::Ui(it) => {
                self.pressed = if hit == Some(*it) { Some(*it) } else { None };
            }
            Drag::Swallow | Drag::None => {}
        }
        if let Some(h) = color_drag {
            self.drag_color(x, y, h);
        }
        if let Some((kind, start, m0)) = xf_drag {
            self.transform_drag(kind, start, m0, (wxf, wyf));
        }
        self.mark_world(dirty);
        self.invalidate();
        if self.last_frame.elapsed().as_millis() > 30 {
            self.present_now();
        }
    }

    fn on_up(&mut self, btn: u8, x: i32, y: i32) {
        self.mouse = (x, y);
        if btn == 1 && std::mem::take(&mut self.menu_press) {
            match self.menu_hit(x, y) {
                Some(MenuHit::Item(i)) => self.menu_run(i, false),
                Some(MenuHit::SubItem(i)) => self.menu_run(i, true),
                Some(MenuHit::CtxItem(i)) => {
                    let item = self.ctx_items().get(i).filter(|it| it.actionable()).and_then(|it| it.cmd);
                    self.close_menu();
                    if let Some(c) = item {
                        self.run_command(c);
                    }
                }
                _ => {}
            }
        }
        if matches!(self.drag, Drag::None) {
            unsafe { ReleaseCapture() };
            return;
        }
        if btn != self.drag_btn {
            return;
        }
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        unsafe { ReleaseCapture() };
        self.end(drag, Some((x, y)));
    }

    fn finish_drag(&mut self, _activate: bool) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        self.end(drag, None);
    }

    fn end(&mut self, drag: Drag, at: Option<(i32, i32)>) {
        match drag {
            Drag::Ui(it) => {
                self.pressed = None;
                if let Some((x, y)) = at {
                    if self.hit_ui(x, y) == Some(it) {
                        self.activate(it);
                    }
                }
            }
            Drag::Stroke { st, .. } | Drag::Shape { st, .. } => self.commit(st.txn),
            Drag::SelRect { moved, .. } => {
                if !moved {
                    self.sel = None;
                }
            }
            _ => {}
        }
        for (pe, a) in std::mem::take(&mut self.queued_answers) {
            self.apply_answer(pe, a);
        }
        self.apply_cursor();
        self.invalidate();
    }

    fn on_wheel(&mut self, delta: i32, horizontal: bool, sx: i32, sy: i32) {
        if self.lib_open {
            if !horizontal && !self.settings_open {
                let l = self.lib_layout();
                self.lib_scroll = (self.lib_scroll.min(l.max_scroll) - delta as f32 / 120.0 * 90.0 * l.us).clamp(0.0, l.max_scroll);
                self.lib_hover = self.lib_hit(sx, sy);
                self.invalidate();
            }
            return;
        }
        if !horizontal && self.scroll_card(delta, sx, sy) {
            return;
        }
        let notches = delta as f64 / 120.0;
        if !horizontal && self.ctrl() {
            self.zoom_at(1.2f64.powf(notches), sx, sy);
            return;
        }
        if !horizontal && key_down(VK_MENU) {
            self.step_size(if delta > 0 { 1 } else { -1 });
            return;
        }
        let amt = notches * 100.0 * self.scale() as f64;
        if horizontal {
            self.wheel_acc.0 -= amt;
        } else if self.shift() {
            self.wheel_acc.0 += amt;
        } else {
            self.wheel_acc.1 += amt;
        }
        let dx = self.wheel_acc.0.trunc();
        let dy = self.wheel_acc.1.trunc();
        self.wheel_acc.0 -= dx;
        self.wheel_acc.1 -= dy;
        self.ox += dx;
        self.oy += dy;
        self.invalidate();
    }

    pub fn zoom_at(&mut self, factor: f64, sx: i32, sy: i32) {
        let mut nz = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (nz - 1.0).abs() < 0.03 {
            nz = 1.0;
        }
        if nz == self.zoom {
            return;
        }
        let (cx, cy) = (sx as f64, sy as f64);
        self.ox = (cx - (cx - self.ox) * nz / self.zoom).round();
        self.oy = (cy - (cy - self.oy) * nz / self.zoom).round();
        self.zoom = nz;
        self.invalidate();
    }

    fn set_zoom_center(&mut self, z: f64) {
        let f = z / self.zoom;
        self.zoom_at(f, self.w / 2, self.h / 2);
    }

    fn drag_color(&mut self, x: i32, y: i32, hue: bool) {
        let (_, sv, hb) = self.popup_rects();
        if hue {
            self.hsv.0 = ((y as f32 + 0.5 - hb.y) / hb.h).clamp(0.0, 0.999);
        } else {
            self.hsv.1 = ((x as f32 + 0.5 - sv.x) / sv.w).clamp(0.0, 1.0);
            self.hsv.2 = 1.0 - ((y as f32 + 0.5 - sv.y) / sv.h).clamp(0.0, 1.0);
        }
        self.custom = hsv_to_rgb(self.hsv.0, self.hsv.1, self.hsv.2);
        self.color = self.custom;
        self.invalidate();
    }

    fn eyedrop(&mut self, x: i32, y: i32) {
        let (wx, wy) = (self.wxi(x), self.wyi(y));
        let mut p = self.canvas.pixel(wx, wy);
        if let Some(f) = &self.floating {
            if f.rect.contains(wx, wy) {
                let v = f.buf[((wy - f.rect.y0) * f.rect.w() + (wx - f.rect.x0)) as usize];
                p = over(v, p);
            }
        }
        let a = p >> 24;
        if a == 0 {
            return;
        }
        let u = |c: u32| ((c * 255 + a / 2) / a).min(255);
        let c = (u((p >> 16) & 255) << 16) | (u((p >> 8) & 255) << 8) | u(p & 255);
        if !PALETTE.contains(&c) {
            self.custom = c;
            self.hsv = rgb_to_hsv(c);
        }
        self.color = c;
        if self.tool == Tool::Eraser || self.tool == Tool::Select {
            self.tool = Tool::Brush;
        }
    }

    fn activate(&mut self, it: UiItem) {
        match it {
            UiItem::Tool(t) => self.set_tool(t),
            UiItem::Size(i) => {
                let p = if self.tool == Tool::Eraser { ERASER_PRESETS } else { BRUSH_PRESETS };
                self.set_cur_size(p[i as usize]);
            }
            UiItem::Color(i) => {
                self.color = PALETTE[i as usize];
                if self.tool == Tool::Eraser || self.tool == Tool::Select {
                    self.set_tool(Tool::Brush);
                }
            }
            UiItem::Custom => {
                self.popup = !self.popup;
                self.color = self.custom;
                self.hsv = rgb_to_hsv(self.custom);
                if self.tool == Tool::Eraser || self.tool == Tool::Select {
                    self.set_tool(Tool::Brush);
                }
            }
            UiItem::Undo => self.undo(),
            UiItem::Redo => self.redo(),
            UiItem::Grid => {
                self.grid = !self.grid;
            }
            UiItem::Help => self.help = !self.help,
            UiItem::Settings => self.open_settings(),
            UiItem::Library => self.toggle_library(),
        }
        self.invalidate();
    }

    pub fn set_tool(&mut self, t: Tool) {
        if self.is_drawing() {
            return;
        }
        if t != Tool::Select {
            self.commit_floating();
            self.sel = None;
        }
        self.tool = t;
        self.invalidate();
    }

    // -------------------------------------------------------------- keyboard

    fn on_key(&mut self, vk: u16, down: bool, sys: bool, lp: LPARAM) -> Out {
        let repeat = (lp >> 30) & 1 == 1;
        if !down {
            if vk == VK_SPACE {
                self.space = false;
                self.apply_cursor();
            }
            if vk == VK_MENU || vk == VK_F10 {
                return Out::Ret(0);
            }
            return if sys { Out::Def } else { Out::Ret(0) };
        }
        let ctrl = key_down(VK_CONTROL);
        let shift = key_down(VK_SHIFT);
        if let Some(out) = self.menu_key(vk, ctrl, sys || key_down(VK_MENU)) {
            return out;
        }
        if let Some(out) = self.transform_key(vk, ctrl, shift) {
            return out;
        }
        if sys && vk != VK_MENU && vk != VK_F10 {
            return Out::Def; // Alt+F4 etc.
        }
        let ch = vk as u8 as char;
        // The Library screen only takes board shortcuts.
        if self.lib_open && !(ctrl && (matches!(ch, 'O' | 'N' | 'L') || vk == VK_OEM_COMMA)) && vk != VK_ESCAPE && vk != VK_F1 {
            return Out::Ret(0);
        }
        if ctrl {
            match ch {
                'Z' if shift => self.redo(),
                'Z' => self.undo(),
                'Y' => self.redo(),
                'C' => return self.copy(false, shift),
                'X' => return self.copy(true, false),
                'V' => return self.paste(),
                'A' => self.select_all(),
                'D' => self.deselect(),
                'T' => {
                    self.start_transform();
                }
                'S' => return Out::Defer(Deferred::Save(shift), 0),
                'E' => return Out::Defer(Deferred::Export, 0),
                'O' => return Out::Defer(Deferred::Open, 0),
                'N' => return Out::Defer(Deferred::New, 0),
                'L' => self.toggle_library(),
                '0' => self.set_zoom_center(1.0),
                _ if vk == VK_OEM_COMMA => self.open_settings(),
                _ => match vk {
                    VK_OEM_PLUS | VK_ADD => self.zoom_at(1.25, self.w / 2, self.h / 2),
                    VK_OEM_MINUS | VK_SUBTRACT => self.zoom_at(0.8, self.w / 2, self.h / 2),
                    _ => {}
                },
            }
            self.invalidate();
            return Out::Ret(0);
        }
        match vk {
            VK_SPACE => {
                if !repeat {
                    self.space = true;
                    self.apply_cursor();
                }
            }
            VK_OEM_PLUS => return self.evaluate_selection(),
            VK_OEM_2 | VK_DIVIDE => return self.open_ask(),
            VK_ESCAPE => {
                self.toast = None;
                if self.menu_open.is_some() {
                    self.close_menu();
                } else if self.settings_open {
                    self.settings_open = false;
                } else if self.lib_open {
                    self.close_library();
                } else if self.card.is_some() {
                    self.card = None;
                } else if self.help {
                    self.help = false;
                } else if self.popup {
                    self.popup = false;
                } else if !self.is_drawing() {
                    self.commit_floating();
                    self.sel = None;
                }
            }
            VK_RETURN => {
                self.commit_floating();
                self.sel = None;
            }
            VK_DELETE | VK_BACK => self.delete_selection(),
            VK_F1 => self.help = !self.help,
            VK_OEM_4 => self.step_size(-1),
            VK_OEM_6 => self.step_size(1),
            VK_HOME => {
                self.zoom = 1.0;
                self.ox = 0.0;
                self.oy = 0.0;
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                let (dx, dy) = match vk {
                    VK_LEFT => (-1, 0),
                    VK_RIGHT => (1, 0),
                    VK_UP => (0, -1),
                    _ => (0, 1),
                };
                if self.floating.is_some() || self.sel.is_some() {
                    let step = if shift { 10 } else { 1 };
                    self.nudge(dx * step, dy * step);
                } else {
                    let step = (if shift { 400.0 } else { 80.0 }) * self.scale() as f64;
                    self.ox -= dx as f64 * step.round();
                    self.oy -= dy as f64 * step.round();
                }
            }
            _ => match ch {
                'B' | 'P' => self.set_tool(Tool::Brush),
                'E' => self.set_tool(Tool::Eraser),
                'S' | 'V' | 'M' => self.set_tool(Tool::Select),
                'L' => self.set_tool(Tool::Line),
                'A' => self.set_tool(Tool::Arrow),
                'R' => self.set_tool(Tool::Rect),
                'O' | 'C' => self.set_tool(Tool::Ellipse),
                'G' => self.grid = !self.grid,
                'F' => self.fit_all(),
                '1'..='9' | '0' => {
                    let i = if ch == '0' { 9 } else { ch as usize - '1' as usize };
                    self.activate(UiItem::Color(i as u8));
                }
                _ => return Out::Def,
            },
        }
        self.invalidate();
        Out::Ret(0)
    }

    // -------------------------------------------------------------- editing

    fn commit(&mut self, txn: Txn) {
        let tiles = self.canvas.commit_txn(txn);
        if tiles.is_empty() {
            return;
        }
        let bytes = snapshot_bytes(&tiles);
        self.next_id += 1;
        self.undo.push_back(UndoEntry { id: self.next_id, tiles, bytes });
        self.undo_bytes += bytes;
        for e in self.redo.drain(..) {
            self.undo_bytes -= e.bytes;
        }
        while self.undo_bytes > UNDO_CAP && self.undo.len() > 1 {
            let e = self.undo.pop_front().unwrap();
            self.undo_bytes -= e.bytes;
        }
    }

    pub fn undo(&mut self) {
        if self.is_drawing() {
            return;
        }
        if self.transform.is_some() {
            // Undo during Free Transform takes the transform back.
            self.cancel_transform();
            return;
        }
        self.commit_floating();
        self.sel = None;
        if let Some(mut e) = self.undo.pop_back() {
            self.undo_bytes -= e.bytes;
            let r = self.canvas.swap_snapshots(&mut e.tiles);
            e.bytes = snapshot_bytes(&e.tiles);
            self.undo_bytes += e.bytes;
            self.mark_world(r);
            self.redo.push(e);
        }
    }

    pub fn redo(&mut self) {
        if self.is_drawing() {
            return;
        }
        self.commit_floating();
        self.sel = None;
        if let Some(mut e) = self.redo.pop() {
            self.undo_bytes -= e.bytes;
            let r = self.canvas.swap_snapshots(&mut e.tiles);
            e.bytes = snapshot_bytes(&e.tiles);
            self.undo_bytes += e.bytes;
            self.mark_world(r);
            self.undo.push_back(e);
        }
    }

    fn lift(&mut self, r: WRect, copy: bool) {
        let buf = self.canvas.read_rect(r);
        let mut txn = Txn::default();
        if !copy {
            self.canvas.clear_rect(&mut txn, r);
        }
        self.floating = Some(Floating { buf, rect: r, txn, mips: Vec::new() });
        self.sel = None;
        self.mark_world(r);
    }

    pub fn commit_floating(&mut self) {
        self.end_transform();
        if let Some(mut f) = self.floating.take() {
            self.canvas.stamp(&mut f.txn, &f.buf, f.rect);
            self.mark_world(f.rect);
            self.commit(f.txn);
        }
    }

    fn delete_selection(&mut self) {
        if self.is_drawing() {
            return;
        }
        self.end_transform();
        if let Some(f) = self.floating.take() {
            self.mark_world(f.rect);
            self.commit(f.txn);
        } else if let Some(r) = self.sel.take() {
            let mut txn = Txn::default();
            self.canvas.clear_rect(&mut txn, r);
            self.mark_world(r);
            self.commit(txn);
        }
    }

    fn nudge(&mut self, dx: i32, dy: i32) {
        if let Some(r) = self.sel {
            self.lift(r, false);
        }
        if let Some(f) = &mut self.floating {
            let old = f.rect;
            f.rect = old.offset(dx, dy);
            let d = old.union(&f.rect);
            self.mark_world(d);
        }
    }

    fn select_all(&mut self) {
        if self.is_drawing() {
            return;
        }
        self.commit_floating();
        if let Some(b) = self.canvas.bounds() {
            self.tool = Tool::Select;
            self.sel = Some(b);
        }
    }

    /// Copy the selection. Other apps get it on the dark canvas color (what you see); with
    /// `transparent` they get a transparent PNG instead. BetterPaint itself always pastes it
    /// back transparent.
    fn copy(&mut self, cut: bool, transparent: bool) -> Out {
        let bg = if transparent { None } else { Some(BG) };
        let res = if let Some(f) = &self.floating {
            Some(platform::clipboard_set_image(self.hwnd, f.rect.w(), f.rect.h(), &f.buf, bg))
        } else if let Some(r) = self.sel {
            let buf = self.canvas.read_rect(r);
            Some(platform::clipboard_set_image(self.hwnd, r.w(), r.h(), &buf, bg))
        } else {
            None
        };
        match res {
            Some(Err(e)) => Out::Defer(Deferred::Message(e), 0),
            Some(Ok(())) => {
                if cut {
                    self.delete_selection();
                } else if transparent {
                    self.show_toast("Copied with a transparent background.".into(), false);
                }
                Out::Ret(0)
            }
            None => Out::Ret(0),
        }
    }

    fn paste(&mut self) -> Out {
        if self.is_drawing() {
            return Out::Ret(0);
        }
        match platform::clipboard_get_image(self.hwnd) {
            None => Out::Ret(0),
            Some(Ok(img)) => {
                let (mx, my) = self.mouse;
                let at = if self.mouse_in && mx >= 0 && my >= 0 && mx < self.w && my < self.h && !self.over_ui(mx, my) {
                    Some((mx, my))
                } else {
                    None
                };
                self.place_image(img, at);
                Out::Ret(0)
            }
            Some(Err(e)) => Out::Defer(Deferred::Message(e), 0),
        }
    }

    pub fn show_toast(&mut self, text: String, error: bool) {
        self.toast = Some(Toast { text, error });
        unsafe { SetTimer(self.hwnd, TOAST_TIMER, if error { 10_000 } else { 7_000 }, None) };
        self.invalidate();
    }

    /// The selected area for AI features, or a hint toast explaining what to do.
    fn ai_selection(&mut self, key: &str) -> Option<WRect> {
        let r = match (&self.floating, self.sel) {
            (Some(f), _) => f.rect,
            (None, Some(r)) => r,
            (None, None) => {
                let what = if key == "=" { "your handwriting" } else { "an area" };
                self.show_toast(format!("Select {what} first (S, then drag around it), then press {key}"), false);
                return None;
            }
        };
        if (r.w() as i64) * (r.h() as i64) > 40_000_000 {
            self.show_toast("That selection is too large to send. Select a smaller area.".into(), true);
            return None;
        }
        Some(r)
    }

    /// Which account answers (for the AI chosen in Settings), or None after pointing the user to Settings.
    fn ai_backend(&mut self) -> Option<crate::ai::Backend> {
        use crate::ai::Backend;
        use crate::settings::Provider;
        self.load_key_once();
        let b = match self.provider {
            Provider::Claude => match &self.api_key {
                Some(k) => Some(Backend::AnthropicKey(k.clone())),
                None if self.use_claude_code && crate::ai::find_claude().is_some() => Some(Backend::ClaudeCode),
                None => None,
            },
            Provider::OpenAI => match &self.openai_key {
                Some(k) => Some(Backend::OpenAIKey(k.clone())),
                None if self.use_codex && crate::ai::find_codex().is_some() => Some(Backend::Codex),
                None => None,
            },
        };
        if b.is_none() {
            let who = self.ai_label();
            self.show_toast(format!("Sign in to use AI: sign in with {who} or paste an API key in Settings."), false);
            self.open_settings();
        }
        b
    }

    /// Send the area `r` to Claude for `question` (None = "=" evaluate).
    fn send_to_ai(&mut self, r: WRect, question: Option<String>) {
        let buf = match &self.floating {
            Some(f) if f.rect == r => f.buf.clone(),
            _ => self.canvas.read_rect(r),
        };
        if question.is_none() && buf.iter().all(|&p| p == 0) {
            self.show_toast("The selected area is empty.".into(), false);
            return;
        }
        let prep = match crate::ai::prepare_png(&buf, r.w(), r.h(), BG) {
            Ok(p) => p,
            Err(e) => {
                self.show_toast(e, true);
                return;
            }
        };
        let Some(backend) = self.ai_backend() else { return };
        let task = match &question {
            Some(q) => crate::ai::Task::Ask { question: q.clone(), img_w: prep.w, img_h: prep.h, pad: prep.pad },
            None => crate::ai::Task::Evaluate,
        };
        self.next_eval += 1;
        let id = self.next_eval;
        self.evals.push(PendingEval {
            id,
            rect: r,
            started: Instant::now(),
            question,
            img_w: prep.w,
            img_h: prep.h,
            pad: prep.pad,
            scale: prep.scale,
        });
        crate::ai::spawn(self.win(), id, prep.png, backend, task);
        unsafe { SetTimer(self.hwnd, SPIN_TIMER, 80, None) };
        self.invalidate();
    }

    /// "=": send the selected handwriting to Claude and write the answer on the canvas.
    fn evaluate_selection(&mut self) -> Out {
        if !self.is_drawing() {
            if let Some(r) = self.ai_selection("=") {
                self.send_to_ai(r, None);
            }
        }
        Out::Ret(0)
    }

    /// "/": open the question box for the selected area.
    fn open_ask(&mut self) -> Out {
        if self.is_drawing() {
            return Out::Ret(0);
        }
        let Some(r) = self.ai_selection("/") else { return Out::Ret(0) };
        self.close_ask();
        let edit = unsafe {
            let class = wide("EDIT");
            let empty = wide("");
            let style = WS_CHILD | WS_VISIBLE | 0x0004 /* ES_MULTILINE */ | 0x0040 /* ES_AUTOVSCROLL */;
            let h = CreateWindowExW(0, class.as_ptr(), empty.as_ptr(), style, 0, 0, 10, 10, self.hwnd, null_mut(), null_mut(), std::ptr::null());
            if h.is_null() {
                self.show_toast("Couldn't open the question box.".into(), true);
                return Out::Ret(0);
            }
            let old = SetWindowLongPtrW(h, GWLP_WNDPROC, edit_proc as *const () as isize);
            EDIT_PROC.store(old, std::sync::atomic::Ordering::Relaxed);
            SendMessageW(h, WM_SETFONT, self.fonts.input as usize, 0);
            SendMessageW(h, 0x00D3 /* EM_SETMARGINS */, 3, (6 << 16) | 6);
            h
        };
        self.ask = Some(AskPrompt { rect: r, edit, placed: None });
        self.place_ask();
        unsafe { SetFocus(edit) };
        self.apply_cursor();
        self.invalidate();
        Out::Ret(0)
    }

    /// Keep the native edit box inside its drawn card (the card follows the selection).
    pub fn place_ask(&mut self) {
        let Some((_, e)) = self.ask_layout() else { return };
        let r = e.to_irect();
        let Some(ask) = &mut self.ask else { return };
        if ask.placed != Some(r) {
            ask.placed = Some(r);
            unsafe { SetWindowPos(ask.edit, null_mut(), r.x0, r.y0, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }

    pub fn close_ask(&mut self) {
        if let Some(a) = self.ask.take() {
            unsafe {
                DestroyWindow(a.edit);
                SetFocus(self.hwnd);
            }
            self.invalidate();
        }
    }

    /// Enter in the question box.
    fn submit_ask(&mut self) {
        let Some(a) = &self.ask else { return };
        let (edit, rect) = (a.edit, a.rect);
        let question = unsafe {
            let n = GetWindowTextLengthW(edit);
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..got.max(0) as usize])
        };
        let question = question.trim().to_string();
        if question.is_empty() {
            return;
        }
        self.close_ask();
        self.card = None;
        self.send_to_ai(rect, Some(question));
    }

    fn apply_answer(&mut self, pe: PendingEval, a: crate::ai::Answer) {
        match a {
            crate::ai::Answer::Eval(o) => self.write_answer(pe.rect, o),
            crate::ai::Answer::Ask(o) => {
                let drawn = self.draw_items(&pe, &o.drawing);
                if o.reply.is_empty() {
                    let who = self.ai_label();
                    let msg = if drawn > 0 { format!("{who} drew on the canvas. Ctrl+Z removes it.") } else { format!("{who} had nothing to add.") };
                    self.show_toast(msg, false);
                    return;
                }
                self.card = Some(AnswerCard {
                    anchor: pe.rect,
                    question: pe.question.unwrap_or_default(),
                    reply: o.reply,
                    drawn,
                    scroll: 0.0,
                });
                self.invalidate();
            }
        }
    }

    /// Put Claude's drawing on the canvas (one undo step). Returns how many marks were drawn.
    fn draw_items(&mut self, pe: &PendingEval, items: &[crate::ai::DrawItem]) -> usize {
        use crate::ai::DrawKind;
        if items.is_empty() {
            return 0;
        }
        let k = pe.scale.max(1) as f64;
        let pad = pe.pad as f64;
        let (iw, ih) = (pe.img_w.max(1) as f64, pe.img_h.max(1) as f64);
        let (ox, oy) = (pe.rect.x0 as f64, pe.rect.y0 as f64);
        let map = |(x, y): (f64, f64)| {
            let x = x.clamp(-4.0 * iw, 5.0 * iw);
            let y = y.clamp(-4.0 * ih, 5.0 * ih);
            (ox + (x - pad) * k, oy + (y - pad) * k)
        };
        let mut txn = Txn::default();
        let mut dirty = WRect::EMPTY;
        let mut n = 0;
        for it in items {
            let color = it.color.unwrap_or(ANSWER) & 0xFF_FFFF;
            if it.kind == DrawKind::Text {
                let size = if it.size > 0.0 { it.size } else { 28.0 };
                let px = (size * k).clamp(10.0, 400.0) as i32;
                if let Some(img) = crate::ai::render_text(&it.text, px, color) {
                    let (x, y) = map(it.points[0]);
                    let (x, y) = (x.round() as i32, y.round() as i32);
                    let dest = WRect::new(x, y, x + img.w, y + img.h);
                    self.canvas.stamp(&mut txn, &img.px, dest);
                    dirty = dirty.union(&dest);
                    n += 1;
                }
                continue;
            }
            let width = if it.size > 0.0 { it.size } else { 3.0 };
            let r = (width.clamp(1.0, 40.0) * k / 2.0).max(0.75);
            let mut st = Stroke::new(false, 0xFF00_0000 | color);
            let (a, b) = (map(it.points[0]), map(it.points[1]));
            let bb = match it.kind {
                DrawKind::Line => draw_shape(&mut st, &mut self.canvas, Tool::Line, a, b, r, false),
                DrawKind::Arrow => draw_shape(&mut st, &mut self.canvas, Tool::Arrow, a, b, r, false),
                DrawKind::Rect => draw_shape(&mut st, &mut self.canvas, Tool::Rect, a, b, r, false),
                DrawKind::Ellipse => draw_shape(&mut st, &mut self.canvas, Tool::Ellipse, a, b, r, false),
                _ => {
                    let mut bb = WRect::EMPTY;
                    for w in it.points.windows(2) {
                        bb = bb.union(&st.capsule(&mut self.canvas, map(w[0]), map(w[1]), r));
                    }
                    bb
                }
            };
            for (key, orig) in st.txn.orig {
                txn.orig.entry(key).or_insert(orig);
            }
            dirty = dirty.union(&bb);
            n += 1;
        }
        self.mark_world(dirty);
        self.commit(txn);
        n
    }

    /// Wheel over the answer card scrolls it. Returns true if handled.
    fn scroll_card(&mut self, delta: i32, x: i32, y: i32) -> bool {
        let Some(l) = self.card_layout() else { return false };
        if !l.panel.contains(x, y) {
            return false;
        }
        let max = (l.content_h - l.text.h).max(0.0);
        if let Some(c) = &mut self.card {
            c.scroll = (c.scroll - delta as f32 / 120.0 * 60.0 * l.us).clamp(0.0, max);
        }
        self.invalidate();
        true
    }

    fn win(&self) -> crate::bg::Win {
        self.hwnd as isize
    }

    /// Handle results that background threads finished.
    fn receive_bg(&mut self) -> Out {
        use crate::bg::Event;
        let mut out = Out::Ret(0);
        for ev in crate::bg::take() {
            match ev {
                Event::Eval(id, res) => {
                    let Some(i) = self.evals.iter().position(|e| e.id == id) else { continue };
                    let pe = self.evals.remove(i);
                    match res {
                        Ok(a) if self.is_drawing() => self.queued_answers.push((pe, a)),
                        Ok(a) => self.apply_answer(pe, a),
                        Err(e) => self.show_toast(e, true),
                    }
                }
                Event::Claude(st) => {
                    self.claude = Some(st);
                    self.claude_checking = false;
                }
                Event::Release(res, manual) => {
                    self.update = match res {
                        Ok(Some(r)) => UpdateState::Available(r),
                        Ok(None) if manual => UpdateState::UpToDate,
                        Ok(None) => UpdateState::Idle,
                        Err(e) if manual => UpdateState::Failed(e),
                        Err(_) => UpdateState::Idle,
                    };
                }
                // Saving the board (or asking) happens outside this handler, then we restart into it.
                Event::UpdateReady(Ok(())) => out = Out::Defer(Deferred::RestartForUpdate, 0),
                Event::UpdateReady(Err(e)) => {
                    self.update = UpdateState::Failed(e.clone());
                    self.show_toast(e, true);
                }
                Event::KeyChecked(provider, res) => {
                    self.key_busy = false;
                    match res.and_then(|k| crate::ai::save_api_key(provider, &k).map(|_| k)) {
                        Ok(k) => {
                            match provider {
                                crate::settings::Provider::Claude => self.api_key = Some(k),
                                crate::settings::Provider::OpenAI => self.openai_key = Some(k),
                            }
                            self.show_toast("API key saved. Select handwriting and press = to try it.".into(), false);
                        }
                        Err(e) => self.show_toast(e, true),
                    }
                }
                Event::Codex(st) => {
                    self.codex = Some(st);
                    self.codex_checking = false;
                }
                Event::Thumbs(list) => {
                    for (path, exists, img) in list {
                        if let Some(it) = self.lib_items.iter_mut().find(|i| i.path == path) {
                            it.exists = exists;
                            it.thumb = img;
                            it.loaded = true;
                        }
                    }
                }
            }
        }
        if self.evals.is_empty() {
            unsafe { KillTimer(self.hwnd, SPIN_TIMER) };
        }
        self.invalidate();
        out
    }

    // -------------------------------------------------------------- settings, sign-in, updates

    pub fn open_settings(&mut self) {
        self.close_menu();
        self.settings_open = true;
        self.help = false;
        self.popup = false;
        self.load_key_once();
        self.refresh_cli_status();
        self.apply_cursor();
        self.invalidate();
    }

    /// Re-check the sign-in state of the CLI for the chosen AI (in the background).
    fn refresh_cli_status(&mut self) {
        match self.provider {
            crate::settings::Provider::Claude if !self.claude_checking => {
                self.claude_checking = true;
                crate::bg::spawn(self.win(), || crate::bg::Event::Claude(crate::ai::claude_status()));
            }
            crate::settings::Provider::OpenAI if !self.codex_checking => {
                self.codex_checking = true;
                crate::bg::spawn(self.win(), || crate::bg::Event::Codex(crate::ai::codex_status()));
            }
            _ => {}
        }
    }

    fn load_key_once(&mut self) {
        if !self.keys_loaded {
            self.api_key = crate::ai::load_api_key(crate::settings::Provider::Claude);
            self.openai_key = crate::ai::load_api_key(crate::settings::Provider::OpenAI);
            self.keys_loaded = true;
        }
    }

    fn settings_action(&mut self, a: SAction) {
        use crate::settings::Provider;
        let claude = self.provider == Provider::Claude;
        match a {
            SAction::Close => self.settings_open = false,
            SAction::SetProvider(p) => {
                self.provider = p;
                self.refresh_cli_status();
            }
            SAction::CliGet => platform::open_url(if claude {
                "https://code.claude.com/docs/en/setup"
            } else {
                "https://github.com/openai/codex#quickstart"
            }),
            SAction::CliSignIn => {
                if claude {
                    self.claude_checking = true;
                    crate::ai::claude_login(self.win());
                } else {
                    self.codex_checking = true;
                    crate::ai::codex_login(self.win());
                }
            }
            SAction::CliToggle => {
                if claude {
                    self.use_claude_code = !self.use_claude_code;
                } else {
                    self.use_codex = !self.use_codex;
                }
            }
            SAction::PasteKey => match platform::clipboard_get_text(self.hwnd) {
                Some(t) if !t.trim().is_empty() => {
                    let k = t.trim().to_string();
                    let p = self.provider;
                    self.key_busy = true;
                    crate::bg::spawn(self.win(), move || crate::bg::Event::KeyChecked(p, crate::ai::validate_api_key(p, &k).map(|_| k)));
                }
                _ => {
                    let site = if claude { "console.anthropic.com" } else { "platform.openai.com" };
                    self.show_toast(format!("Copy your API key first ({site} > API keys), then click Paste."), false)
                }
            },
            SAction::RemoveKey => {
                crate::ai::delete_api_key(self.provider);
                if claude {
                    self.api_key = None;
                } else {
                    self.openai_key = None;
                }
                self.show_toast("API key removed from this computer.".into(), false);
            }
            SAction::ToggleAutosave => self.autosave = !self.autosave,
            SAction::OpenBoardsFolder => {
                let d = platform::boards_dir();
                let _ = std::fs::create_dir_all(&d);
                platform::open_url(&d.to_string_lossy());
            }
            SAction::ToggleGrid => self.grid = !self.grid,
            SAction::ToggleAutoUpdate => self.auto_update = !self.auto_update,
            SAction::CheckUpdate => self.check_updates(true),
            SAction::InstallUpdate => self.install_update(),
            SAction::OpenGithub => platform::open_url(&crate::update::repo_url()),
            SAction::OpenRelease => {
                if let UpdateState::Available(r) = &self.update {
                    let url = if r.page_url.is_empty() { crate::update::repo_url() } else { r.page_url.clone() };
                    platform::open_url(&url);
                }
            }
        }
        self.save_settings();
        self.invalidate();
    }

    pub fn check_updates(&mut self, manual: bool) {
        if matches!(self.update, UpdateState::Checking | UpdateState::Downloading) {
            return;
        }
        self.update = UpdateState::Checking;
        crate::bg::spawn(self.win(), move || crate::bg::Event::Release(crate::update::check(), manual));
    }

    fn install_update(&mut self) {
        let UpdateState::Available(rel) = self.update.clone() else { return };
        self.update = UpdateState::Downloading;
        self.invalidate();
        crate::bg::spawn(self.win(), move || crate::bg::Event::UpdateReady(crate::update::download_and_swap(&rel)));
    }

    /// Startup work that must not delay the first frame.
    pub fn start_background_tasks(&mut self) {
        let check = self.auto_update && !crate::install::is_dev_build();
        if check {
            self.update = UpdateState::Checking;
        }
        let win = self.win();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            crate::update::cleanup_old_versions();
            crate::install::sync_registration();
            if check {
                crate::bg::post(win, crate::bg::Event::Release(crate::update::check(), false));
            }
        });
    }

    /// UI snapshot tests (with --startup-test): set up what the picture should show.
    /// BP_SNAPSHOT_MOUSE=x,y puts the mouse there, BP_SNAPSHOT_LIBRARY=1 shows the Library,
    /// BP_SNAPSHOT_MENU=n opens menu n (File = 0).
    pub fn snapshot_setup(&mut self) {
        if let Some((x, y)) = std::env::var("BP_SNAPSHOT_MOUSE").ok().and_then(|m| {
            let (x, y) = m.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        }) {
            self.mouse = (x, y);
        }
        if std::env::var_os("BP_SNAPSHOT_LIBRARY").is_some() {
            self.open_library();
        }
        // BP_SNAPSHOT_TRANSFORM=degrees,scale: some text on the board, under Free Transform.
        if let Some((deg, k)) = std::env::var("BP_SNAPSHOT_TRANSFORM").ok().and_then(|m| {
            let (a, b) = m.split_once(',')?;
            Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
        }) {
            if let Some(img) = crate::ai::render_text("x\u{b2} + 3x = 10", 56, 0xFFFFFF) {
                let r = WRect::new(300, 260, 300 + img.w, 260 + img.h);
                let mut txn = Txn::default();
                self.canvas.stamp(&mut txn, &img.px, r);
                self.commit(txn);
                self.sel = Some(WRect::new(r.x0 - 12, r.y0 - 12, r.x1 + 12, r.y1 + 12));
                self.start_transform();
                if let Some(ts) = &self.transform {
                    let mut t = ts.t;
                    t.angle = deg.to_radians();
                    t.sx = k;
                    t.sy = k;
                    self.set_xform(t);
                }
            }
        }
        if let Some((x, y)) = std::env::var("BP_SNAPSHOT_CONTEXT").ok().and_then(|m| {
            let (x, y) = m.split_once(',')?;
            Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
        }) {
            self.ctx_menu = Some((x, y));
        }
        if let Some(i) = std::env::var("BP_SNAPSHOT_MENU").ok().and_then(|m| m.parse::<usize>().ok()) {
            self.open_menu(i.min(crate::ui::MENUS.len() - 1), false);
            let (x, y) = self.mouse;
            self.menu_hover(x, y);
        }
    }

    // -------------------------------------------------------------- menu bar

    fn open_menu(&mut self, i: usize, keyboard: bool) {
        self.close_ask();
        self.popup = false;
        self.tooltip = None;
        self.hover = None;
        self.menu_open = Some(i);
        self.menu_sub = None;
        // From the keyboard, highlight the first row that can be chosen.
        self.menu_hot = if keyboard {
            self.menu_items(i).iter().position(|it| it.enabled && !it.is_sep()).map(MenuHit::Item)
        } else {
            Some(MenuHit::Title(i))
        };
        self.apply_cursor();
        self.invalidate();
    }

    pub fn close_menu(&mut self) {
        if self.menu_open.is_some() || self.menu_hot.is_some() || self.ctx_menu.is_some() {
            self.ctx_menu = None;
            self.menu_open = None;
            self.menu_sub = None;
            self.menu_hot = None;
            self.menu_press = false;
            self.invalidate();
        }
    }

    /// Mouse over the menu bar / menus: highlight, switch between open menus, open submenus.
    fn menu_hover(&mut self, x: i32, y: i32) {
        let hit = self.menu_hit(x, y);
        let before = (self.menu_open, self.menu_sub, self.menu_hot);
        match hit {
            Some(MenuHit::Title(i)) if self.menu_open.is_some() && self.menu_open != Some(i) => self.open_menu(i, false),
            Some(MenuHit::Item(i)) => {
                let has_sub = self.menu_open.map(|m| self.menu_items(m)).and_then(|it| it.get(i).map(|r| !r.sub.is_empty() && r.enabled)).unwrap_or(false);
                self.menu_sub = if has_sub { Some(i) } else { None };
            }
            _ => {}
        }
        // (The open submenu's parent row stays lit by itself; see ui::draw_menus.)
        self.menu_hot = match hit {
            Some(h @ (MenuHit::Title(_) | MenuHit::Item(_) | MenuHit::SubItem(_) | MenuHit::CtxItem(_))) => Some(h),
            _ => None,
        };
        if (self.menu_open, self.menu_sub, self.menu_hot) != before {
            self.invalidate();
        }
    }

    /// Run row `i` of the open menu (or of its submenu).
    fn menu_run(&mut self, i: usize, sub: bool) {
        let l = self.menu_layout();
        let item = if sub { l.sub_items.get(i) } else { l.items.get(i) };
        let Some(item) = item.filter(|it| it.actionable()) else { return };
        let cmd = item.cmd.unwrap();
        self.close_menu();
        self.run_command(cmd);
    }

    /// Menu keys: Alt+F/E/V/A/H (or F10) open menus; arrows, Enter and Esc work in them.
    fn menu_key(&mut self, vk: u16, ctrl: bool, alt: bool) -> Option<Out> {
        if self.settings_open || self.ask.is_some() {
            return None;
        }
        if self.ctx_menu.is_some() {
            let items = self.ctx_items();
            let pos = match self.menu_hot {
                Some(MenuHit::CtxItem(i)) => Some(i),
                _ => None,
            };
            match vk {
                VK_ESCAPE => self.close_menu(),
                VK_DOWN | VK_UP => {
                    let dir: isize = if vk == VK_DOWN { 1 } else { -1 };
                    let n = items.len() as isize;
                    let mut i = pos.map_or(if dir > 0 { -1 } else { n }, |p| p as isize);
                    for _ in 0..n {
                        i = (i + dir).rem_euclid(n);
                        if items[i as usize].actionable() {
                            self.menu_hot = Some(MenuHit::CtxItem(i as usize));
                            break;
                        }
                    }
                }
                VK_RETURN | VK_SPACE => {
                    let cmd = pos.and_then(|p| items.get(p)).filter(|it| it.actionable()).and_then(|it| it.cmd);
                    self.close_menu();
                    if let Some(c) = cmd {
                        self.run_command(c);
                    }
                }
                _ => {
                    self.close_menu();
                    return None;
                }
            }
            self.invalidate();
            return Some(Out::Ret(0));
        }
        let letter = (vk as u8 as char).to_ascii_uppercase();
        let mnemonic = crate::ui::MENUS.iter().position(|m| m.1 == letter && vk < 0x80);
        let Some(open) = self.menu_open else {
            if alt && !ctrl {
                if let Some(i) = mnemonic {
                    self.open_menu(i, true);
                    return Some(Out::Ret(0));
                }
            }
            if vk == VK_F10 && !ctrl {
                self.open_menu(0, true);
                return Some(Out::Ret(0));
            }
            return None;
        };
        if ctrl {
            // A shortcut: close the menu and let it run.
            self.close_menu();
            return None;
        }
        let in_sub = matches!(self.menu_hot, Some(MenuHit::SubItem(_)));
        let l = self.menu_layout();
        let list = if in_sub { &l.sub_items } else { &l.items };
        let pos = match self.menu_hot {
            Some(MenuHit::Item(i)) if !in_sub => Some(i),
            Some(MenuHit::SubItem(i)) if in_sub => Some(i),
            _ => None,
        };
        let step = |from: Option<usize>, dir: isize| -> Option<usize> {
            let n = list.len() as isize;
            let mut i = from.map_or(if dir > 0 { -1 } else { n }, |p| p as isize);
            for _ in 0..n {
                i = (i + dir).rem_euclid(n);
                if list[i as usize].enabled && !list[i as usize].is_sep() {
                    return Some(i as usize);
                }
            }
            None
        };
        let wrap = |i: usize, d: isize| (i as isize + d).rem_euclid(crate::ui::MENUS.len() as isize) as usize;
        let hot = |i: usize| if in_sub { MenuHit::SubItem(i) } else { MenuHit::Item(i) };
        match vk {
            VK_ESCAPE => {
                if in_sub {
                    self.menu_hot = self.menu_sub.map(MenuHit::Item);
                    self.menu_sub = None;
                } else {
                    self.close_menu();
                }
            }
            VK_DOWN | VK_UP => self.menu_hot = step(pos, if vk == VK_DOWN { 1 } else { -1 }).map(hot).or(self.menu_hot),
            VK_RIGHT => match pos.and_then(|p| l.items.get(p)).filter(|it| !in_sub && !it.sub.is_empty() && it.enabled) {
                Some(it) => {
                    self.menu_sub = pos;
                    self.menu_hot = it.sub.iter().position(|s| s.enabled).map(MenuHit::SubItem);
                }
                None => self.open_menu(wrap(open, 1), true),
            },
            VK_LEFT => {
                if in_sub {
                    self.menu_hot = self.menu_sub.map(MenuHit::Item);
                    self.menu_sub = None;
                } else {
                    self.open_menu(wrap(open, -1), true);
                }
            }
            VK_RETURN | VK_SPACE => {
                if let Some(p) = pos {
                    if !in_sub && l.items.get(p).is_some_and(|it| !it.sub.is_empty()) {
                        return self.menu_key(VK_RIGHT, false, false);
                    }
                    self.menu_run(p, in_sub);
                }
            }
            VK_MENU | VK_SHIFT => {}
            _ => match mnemonic {
                Some(i) if alt => self.open_menu(i, true),
                _ => {}
            },
        }
        self.invalidate();
        Some(Out::Ret(0))
    }

    /// What a menu row does (most of it is the same as a shortcut or toolbar button).
    fn run_command(&mut self, cmd: MenuCmd) {
        use crate::settings::Provider;
        let center = (self.w / 2, self.h / 2);
        let view_only = matches!(cmd, MenuCmd::ZoomIn | MenuCmd::ZoomOut | MenuCmd::ActualSize | MenuCmd::FitAll | MenuCmd::ResetView | MenuCmd::ToggleGrid | MenuCmd::Shortcuts);
        if self.transform.is_some() && !cmd.is_transform() && !view_only {
            if cmd == MenuCmd::Undo {
                self.cancel_transform();
                return;
            }
            self.apply_transform();
        }
        let out = match cmd {
            MenuCmd::FreeTransform => {
                self.start_transform();
                None
            }
            MenuCmd::FlipH | MenuCmd::FlipV | MenuCmd::Rotate180 | MenuCmd::Rotate90 | MenuCmd::Rotate90Back | MenuCmd::ResetTransform => {
                self.transform_op(cmd);
                None
            }
            MenuCmd::ApplyTransform => {
                self.apply_transform();
                None
            }
            MenuCmd::CancelTransform => {
                self.cancel_transform();
                None
            }
            MenuCmd::NewBoard => Some(Deferred::New),
            MenuCmd::Open => Some(Deferred::Open),
            MenuCmd::Recent(i) => self.library.sorted().get(i).map(|e| Deferred::OpenBoard(e.path.clone())),
            MenuCmd::Library => {
                if !self.lib_open {
                    self.open_library();
                }
                None
            }
            MenuCmd::Save => Some(Deferred::Save(false)),
            MenuCmd::SaveAs => Some(Deferred::Save(true)),
            MenuCmd::Export => Some(Deferred::Export),
            MenuCmd::ShowInFolder => {
                if let Some(p) = &self.file_path {
                    platform::show_in_folder(p);
                }
                None
            }
            MenuCmd::Settings | MenuCmd::AiAccounts => {
                self.open_settings();
                None
            }
            MenuCmd::Exit => Some(Deferred::Close),
            MenuCmd::Undo => {
                self.undo();
                None
            }
            MenuCmd::Redo => {
                self.redo();
                None
            }
            MenuCmd::Cut => self.copy(true, false).deferred(),
            MenuCmd::Copy => self.copy(false, false).deferred(),
            MenuCmd::CopyTransparent => self.copy(false, true).deferred(),
            MenuCmd::Paste => self.paste().deferred(),
            MenuCmd::Delete => {
                self.delete_selection();
                None
            }
            MenuCmd::SelectAll => {
                self.select_all();
                None
            }
            MenuCmd::Deselect => {
                self.deselect();
                None
            }
            MenuCmd::ZoomIn => {
                self.zoom_at(1.25, center.0, center.1);
                None
            }
            MenuCmd::ZoomOut => {
                self.zoom_at(0.8, center.0, center.1);
                None
            }
            MenuCmd::ActualSize => {
                self.set_zoom_center(1.0);
                None
            }
            MenuCmd::FitAll => {
                self.fit_all();
                None
            }
            MenuCmd::ResetView => {
                (self.zoom, self.ox, self.oy) = (1.0, 0.0, 0.0);
                None
            }
            MenuCmd::ToggleGrid => {
                self.grid = !self.grid;
                self.save_settings();
                None
            }
            MenuCmd::Evaluate => self.evaluate_selection().deferred(),
            MenuCmd::Ask => self.open_ask().deferred(),
            MenuCmd::UseClaude | MenuCmd::UseChatGPT => {
                self.provider = if cmd == MenuCmd::UseClaude { Provider::Claude } else { Provider::OpenAI };
                self.save_settings();
                self.show_toast(format!("{} will answer = and /.", self.ai_label()), false);
                None
            }
            MenuCmd::Shortcuts => {
                self.help = true;
                None
            }
            MenuCmd::CheckUpdates => {
                self.open_settings();
                self.check_updates(true);
                None
            }
            MenuCmd::WhatsNew => {
                platform::open_url(&format!("{}/releases", crate::update::repo_url()));
                None
            }
            MenuCmd::Github => {
                platform::open_url(&crate::update::repo_url());
                None
            }
            MenuCmd::About => Some(Deferred::About),
        };
        if let Some(d) = out {
            self.defer = Some(d);
        }
        self.invalidate();
    }

    // -------------------------------------------------------------- free transform

    /// Ctrl+T: put a transform box on the selection (lifting it first). False if nothing is selected.
    pub fn start_transform(&mut self) -> bool {
        if self.is_drawing() {
            return false;
        }
        if self.transform.is_some() {
            return true;
        }
        if self.floating.is_none() {
            match self.sel {
                Some(r) => self.lift(r, false),
                None => {
                    self.show_toast("Select an area first (S, then drag), then press Ctrl+T.".into(), false);
                    return false;
                }
            }
        }
        let Some(f) = &self.floating else { return false };
        let r = f.rect;
        self.transform = Some(TransformState {
            src: crate::transform::Source::new(r.w(), r.h(), f.buf.clone()),
            orig: r,
            t: crate::transform::Xform::identity(r.x0, r.y0, r.w(), r.h()),
        });
        self.tool = Tool::Select;
        self.popup = false;
        self.close_ask();
        self.apply_cursor();
        self.invalidate();
        true
    }

    /// Show the floating selection with transform `t`.
    fn set_xform(&mut self, t: crate::transform::Xform) {
        let threads = self.threads;
        let Some(ts) = &mut self.transform else { return };
        if ts.t == t {
            return;
        }
        ts.t = t;
        let (r, px) = crate::transform::render(&mut ts.src, &t, threads);
        if let Some(f) = &mut self.floating {
            let old = f.rect;
            f.buf = px;
            f.rect = r;
            f.mips.clear();
            self.mark_world(old.union(&r));
        }
    }

    /// Enter: keep the result (still selected, so it can be moved or dropped).
    pub fn apply_transform(&mut self) {
        if self.transform.is_some() {
            self.end_transform();
            self.apply_cursor();
            self.invalidate();
        }
    }

    fn end_transform(&mut self) {
        self.transform = None;
        self.ctx_menu = None;
        if matches!(self.drag, Drag::Transform { .. }) {
            self.drag = Drag::Swallow;
        }
    }

    /// Esc: put the selection back the way it was before Ctrl+T.
    pub fn cancel_transform(&mut self) {
        let Some(ts) = self.transform.take() else { return };
        self.ctx_menu = None;
        if matches!(self.drag, Drag::Transform { .. }) {
            self.drag = Drag::Swallow;
        }
        if let Some(f) = &mut self.floating {
            let old = f.rect;
            f.buf = ts.src.px;
            f.rect = ts.orig;
            f.mips.clear();
            self.mark_world(old.union(&ts.orig));
        }
        self.apply_cursor();
        self.invalidate();
    }

    /// Flip / turn / reset. Without a transform box (Edit > Transform), it happens right away.
    fn transform_op(&mut self, cmd: MenuCmd) {
        let quick = self.transform.is_none();
        if quick && !self.start_transform() {
            return;
        }
        let Some(ts) = &self.transform else { return };
        let mut t = ts.t;
        match cmd {
            MenuCmd::FlipH => t.flip_h(),
            MenuCmd::FlipV => t.flip_v(),
            MenuCmd::Rotate180 => t.turn(2),
            MenuCmd::Rotate90 => t.turn(1),
            MenuCmd::Rotate90Back => t.turn(-1),
            MenuCmd::ResetTransform => t = crate::transform::Xform::identity(ts.orig.x0, ts.orig.y0, ts.orig.w(), ts.orig.h()),
            _ => {}
        }
        self.set_xform(t);
        if quick {
            self.apply_transform();
        }
        self.invalidate();
    }

    /// What's under the mouse: a handle, the inside (move) or the outside (rotate).
    pub fn transform_hit(&self, x: i32, y: i32) -> crate::transform::Handle {
        use crate::transform::{Handle, HANDLES};
        let Some(ts) = &self.transform else { return Handle::Move };
        let (w, h) = (ts.src.w, ts.src.h);
        let reach = 7.0 * self.fonts.us.max(0.5) as f64 + 2.0;
        for (hx, hy) in HANDLES {
            let (px, py) = ts.t.point(w, h, hx as f64, hy as f64);
            let (sx, sy) = (self.ox + px * self.zoom, self.oy + py * self.zoom);
            if (sx - x as f64).abs() <= reach && (sy - y as f64).abs() <= reach {
                return Handle::Scale(hx, hy);
            }
        }
        if ts.t.contains(w, h, (self.wxf(x), self.wyf(y))) {
            Handle::Move
        } else {
            Handle::Rotate
        }
    }

    fn transform_cursor(&self, kind: crate::transform::Handle) -> Cur {
        use crate::transform::Handle;
        match kind {
            Handle::Move => Cur::Sys(IDC_SIZEALL),
            Handle::Rotate => Cur::Rotate,
            Handle::Scale(hx, hy) => {
                let Some(ts) = &self.transform else { return Cur::Sys(IDC_SIZEALL) };
                // Which way the handle points on screen.
                let (a, b) = (ts.t.point(ts.src.w, ts.src.h, hx as f64, hy as f64), (ts.t.cx, ts.t.cy));
                let deg = (a.1 - b.1).atan2(a.0 - b.0).to_degrees().rem_euclid(180.0);
                Cur::Sys(match ((deg + 22.5) / 45.0) as i32 % 4 {
                    0 => IDC_SIZEWE,
                    1 => IDC_SIZENWSE,
                    2 => IDC_SIZENS,
                    _ => IDC_SIZENESW,
                })
            }
        }
    }

    /// A click while transforming: start a drag, open the right-click menu, or (double-click
    /// inside) apply.
    fn transform_down(&mut self, btn: u8, x: i32, y: i32) {
        use crate::transform::Handle;
        self.drag = Drag::Swallow;
        if btn == 2 {
            self.ctx_menu = Some((x as f32, y as f32));
            self.menu_hot = None;
            self.invalidate();
            return;
        }
        if btn != 1 {
            return;
        }
        let kind = self.transform_hit(x, y);
        let (t0, x0, y0) = self.last_click;
        self.last_click = (Instant::now(), x, y);
        if kind == Handle::Move && t0.elapsed().as_millis() < 450 && (x - x0).abs() <= 4 && (y - y0).abs() <= 4 {
            self.apply_transform();
            return;
        }
        let Some(ts) = &self.transform else { return };
        self.drag = Drag::Transform { kind, start: ts.t, m0: (self.wxf(x), self.wyf(y)) };
        self.apply_cursor();
    }

    fn transform_drag(&mut self, kind: crate::transform::Handle, start: crate::transform::Xform, m0: (f64, f64), m: (f64, f64)) {
        use crate::transform::{drag_rotate, drag_scale, Handle};
        let Some(ts) = &self.transform else { return };
        let (w, h) = (ts.src.w, ts.src.h);
        let shift = self.shift();
        let t = match kind {
            // Whole pixels, so an unscaled selection stays sharp.
            Handle::Move => {
                let mut t = start;
                t.cx += (m.0 - m0.0).round();
                t.cy += (m.1 - m0.1).round();
                t
            }
            // Corners keep proportions (Shift: free); Alt scales around the center.
            Handle::Scale(hx, hy) => drag_scale(&start, w, h, (hx, hy), m, shift, key_down(VK_MENU)),
            Handle::Rotate => drag_rotate(&start, m0, m, shift),
        };
        self.set_xform(t);
    }

    /// Keys while transforming: Enter applies, Esc cancels, arrows nudge, Ctrl+Z undoes the
    /// transform. Anything else applies it first and then does its usual thing.
    fn transform_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> Option<Out> {
        self.transform.as_ref()?;
        let ch = vk as u8 as char;
        match vk {
            VK_RETURN => self.apply_transform(),
            VK_ESCAPE => self.cancel_transform(),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if !ctrl => {
                let step = if shift { 10.0 } else { 1.0 };
                let (dx, dy) = match vk {
                    VK_LEFT => (-step, 0.0),
                    VK_RIGHT => (step, 0.0),
                    VK_UP => (0.0, -step),
                    _ => (0.0, step),
                };
                if let Some(ts) = &self.transform {
                    let mut t = ts.t;
                    t.cx += dx;
                    t.cy += dy;
                    self.set_xform(t);
                }
            }
            VK_SPACE | VK_SHIFT | VK_CONTROL | VK_MENU => return None,
            _ if ctrl && ch == 'Z' => self.cancel_transform(),
            _ if ctrl && ch == 'T' => self.apply_transform(),
            _ if ctrl && matches!(vk, VK_OEM_PLUS | VK_OEM_MINUS | VK_ADD | VK_SUBTRACT) || (ctrl && ch == '0') => return None,
            _ => {
                self.apply_transform();
                return None;
            }
        }
        self.invalidate();
        Some(Out::Ret(0))
    }

    fn deselect(&mut self) {
        if !self.is_drawing() {
            self.commit_floating();
            self.sel = None;
            self.invalidate();
        }
    }

    // -------------------------------------------------------------- library screen

    pub fn toggle_library(&mut self) {
        if self.lib_open {
            self.close_library();
        } else {
            self.open_library();
        }
    }

    pub fn open_library(&mut self) {
        if self.is_drawing() {
            return;
        }
        self.close_ask();
        self.popup = false;
        self.help = false;
        self.settings_open = false;
        self.tooltip = None;
        self.hover = None;
        self.pressed = None;
        // Save first, so the current board is listed with an up-to-date preview.
        if self.autosave {
            if let Err(e) = self.autosave_now() {
                self.show_toast(format!("Autosave failed: {e}"), true);
            }
        }
        self.lib_open = true;
        self.lib_scroll = 0.0;
        self.refresh_lib_items();
        self.lib_hover = self.lib_hit(self.mouse.0, self.mouse.1);
        self.apply_cursor();
        self.invalidate();
    }

    pub fn close_library(&mut self) {
        if !self.lib_open {
            return;
        }
        self.cancel_rename();
        self.lib_open = false;
        self.lib_hover = None;
        self.apply_cursor();
        self.invalidate();
    }

    /// Rebuild the Library's list from its index; previews load in the background.
    fn refresh_lib_items(&mut self) {
        let mut old: std::collections::HashMap<PathBuf, crate::ui::LibItem> =
            std::mem::take(&mut self.lib_items).into_iter().map(|i| (i.path.clone(), i)).collect();
        let items: Vec<crate::ui::LibItem> = self
            .library
            .sorted()
            .into_iter()
            .map(|e| {
                let prev = old.remove(&e.path);
                crate::ui::LibItem {
                    path: e.path.clone(),
                    name: crate::board::name_of(&e.path),
                    opened: e.opened,
                    exists: prev.as_ref().map_or(true, |p| p.exists),
                    loaded: false,
                    // Keep the old preview until the new one arrives (no flicker).
                    thumb: prev.and_then(|p| p.thumb),
                }
            })
            .collect();
        let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
        self.lib_items = items;
        if paths.is_empty() {
            return;
        }
        crate::bg::spawn(self.win(), move || {
            let list = paths
                .into_iter()
                .map(|p| {
                    let exists = p.is_file();
                    let img = if exists { crate::board::read_thumb(&p).and_then(|b| platform::decode_bytes(&b).ok()) } else { None };
                    (p, exists, img)
                })
                .collect();
            crate::bg::Event::Thumbs(list)
        });
    }

    fn lib_action(&mut self, a: crate::ui::LibAct) {
        use crate::ui::LibAct;
        match a {
            LibAct::Close => self.close_library(),
            LibAct::NewBoard => self.defer = Some(Deferred::New),
            LibAct::OpenFile => self.defer = Some(Deferred::Open),
            LibAct::Open(i) => {
                let Some(it) = self.lib_items.get(i) else { return };
                if self.is_current_board(&it.path) {
                    self.close_library();
                } else if !it.exists {
                    self.show_toast("This board was moved or deleted. Open it from its new place with Open file.".into(), true);
                } else {
                    self.defer = Some(Deferred::OpenBoard(it.path.clone()));
                }
            }
            LibAct::Rename(i) => self.start_rename(i),
            LibAct::Folder(i) => {
                if let Some(it) = self.lib_items.get(i) {
                    platform::show_in_folder(&it.path);
                }
            }
            LibAct::Remove(i) => {
                let Some(it) = self.lib_items.get(i) else { return };
                let (path, name, exists) = (it.path.clone(), it.name.clone(), it.exists);
                if exists {
                    if !platform::confirm(self.hwnd, &format!("Move \"{name}\" to the Recycle Bin?\n\nYou can restore it from there.")) {
                        return;
                    }
                    if let Err(e) = platform::recycle(&path) {
                        self.show_toast(e, true);
                        return;
                    }
                    if self.is_current_board(&path) {
                        // Its file is gone; start fresh rather than silently saving it again.
                        self.saved_id = self.top_id();
                        self.file_path = None;
                        self.new_doc();
                        self.open_library();
                    }
                }
                self.library.remove(&path);
                self.library.save();
                self.lib_items.retain(|it| it.path != path);
                let msg = if exists { format!("\"{name}\" moved to the Recycle Bin.") } else { format!("Removed \"{name}\" from the Library.") };
                self.show_toast(msg, false);
            }
        }
        self.lib_hover = None;
        self.invalidate();
    }

    fn start_rename(&mut self, i: usize) {
        self.cancel_rename();
        let Some(it) = self.lib_items.get(i) else { return };
        let path = it.path.clone();
        let text = wide(&it.name);
        let edit = unsafe {
            let class = wide("EDIT");
            let style = WS_CHILD | WS_VISIBLE | 0x0080 /* ES_AUTOHSCROLL */;
            let h = CreateWindowExW(0, class.as_ptr(), text.as_ptr(), style, -1000, -1000, 10, 10, self.hwnd, null_mut(), null_mut(), std::ptr::null());
            if h.is_null() {
                return;
            }
            let old = SetWindowLongPtrW(h, GWLP_WNDPROC, edit_proc as *const () as isize);
            EDIT_PROC.store(old, std::sync::atomic::Ordering::Relaxed);
            SendMessageW(h, WM_SETFONT, self.fonts.bold as usize, 0);
            SendMessageW(h, 0x00D3 /* EM_SETMARGINS */, 3, (5 << 16) | 5);
            SendMessageW(h, 0x00B1 /* EM_SETSEL */, 0, -1);
            h
        };
        self.rename = Some(Rename { path, edit, placed: None });
        self.place_rename();
        unsafe { SetFocus(edit) };
        self.invalidate();
    }

    /// Keep the rename box over the board's name (the list can scroll).
    pub fn place_rename(&mut self) {
        let Some(r) = self.rename_rect() else { return };
        let Some(rn) = &mut self.rename else { return };
        if rn.placed != Some(r) {
            rn.placed = Some(r);
            unsafe { SetWindowPos(rn.edit, null_mut(), r.x0, r.y0, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }

    pub fn cancel_rename(&mut self) {
        if let Some(r) = self.rename.take() {
            unsafe {
                DestroyWindow(r.edit);
                SetFocus(self.hwnd);
            }
            self.invalidate();
        }
    }

    /// Enter in the rename box: rename the board's file.
    fn commit_rename(&mut self) {
        let Some(r) = self.rename.as_ref() else { return };
        let (old, edit) = (r.path.clone(), r.edit);
        let text = unsafe {
            let n = GetWindowTextLengthW(edit);
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..got.max(0) as usize])
        };
        self.cancel_rename();
        let name = crate::board::clean_name(&text);
        if name.is_empty() || name == crate::board::name_of(&old) {
            return;
        }
        let new = old.with_file_name(format!("{name}.{}", crate::board::EXT));
        let case_only = new.to_string_lossy().eq_ignore_ascii_case(&old.to_string_lossy());
        if new.exists() && !case_only {
            self.show_toast(format!("There is already a board called \"{name}\" in that folder."), true);
            return;
        }
        if let Err(e) = std::fs::rename(&old, &new) {
            self.show_toast(format!("Couldn't rename the board: {e}"), true);
            return;
        }
        self.library.rename(&old, &new);
        self.library.save();
        if self.is_current_board(&old) {
            self.file_path = Some(new.clone());
        }
        if let Some(it) = self.lib_items.iter_mut().find(|i| i.path == old) {
            it.path = new;
            it.name = name;
        }
        self.invalidate();
    }

    // -------------------------------------------------------------- boards

    pub fn is_current_board(&self, p: &Path) -> bool {
        self.file_path.as_deref().is_some_and(|c| c.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()))
    }

    /// Small preview of the board (for the Library), as PNG. Empty boards have none.
    fn thumbnail_png(&mut self) -> Vec<u8> {
        let Some(b) = self.canvas.bounds() else { return Vec::new() };
        let (tw, th) = (480i32, 300i32);
        let pad = 18.0;
        let z = ((tw as f64 - 2.0 * pad) / b.w() as f64).min((th as f64 - 2.0 * pad) / b.h() as f64).min(2.0);
        let ox = (tw as f64 / 2.0 - (b.x0 as f64 + b.w() as f64 / 2.0) * z).round();
        let oy = (th as f64 / 2.0 - (b.y0 as f64 + b.h() as f64 / 2.0) * z).round();
        let level = render::mip_level(z);
        if level > 0 {
            let (a, c, d, e) = b.tiles();
            self.canvas.ensure_mips(a, c, d, e);
        }
        let params = render::Params { canvas: &self.canvas, ox, oy, zoom: z, level, bg: BG, grid: None, floating: None };
        let mut buf = vec![0u32; (tw * th) as usize];
        render::compose(&mut buf, tw as usize, IRect::new(0, 0, tw, th), &params, self.threads);
        for p in buf.iter_mut() {
            *p |= 0xFF00_0000;
        }
        platform::encode_png(tw, th, &buf, true).unwrap_or_default()
    }

    /// Save the board as a .bpaint file at `path` (it becomes the board's file).
    pub fn save_board_to(&mut self, path: &Path) -> Result<(), String> {
        self.commit_floating();
        let thumb = self.thumbnail_png();
        crate::board::save(path, &self.canvas, self.ox, self.oy, self.zoom, &thumb)?;
        self.file_path = Some(path.to_path_buf());
        self.saved_id = self.top_id();
        self.library.touch(path);
        self.library.save();
        self.invalidate();
        Ok(())
    }

    /// Save unsaved changes to the board's file. A board that was never saved has no file yet,
    /// so nothing happens (it gets one when the user picks a place with Save).
    pub fn autosave_now(&mut self) -> Result<(), String> {
        if self.is_drawing() || !self.is_dirty() {
            return Ok(());
        }
        match self.file_path.clone() {
            Some(p) => self.save_board_to(&p),
            None => Ok(()),
        }
    }

    /// Replace the current board with the one in `path` (the caller saves the current one first).
    pub fn open_board(&mut self, path: &Path) -> Result<(), String> {
        let b = crate::board::load(path)?;
        self.new_doc();
        self.canvas = b.canvas;
        self.ox = b.ox.round();
        self.oy = b.oy.round();
        self.zoom = b.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.file_path = Some(path.to_path_buf());
        self.library.touch(path);
        self.library.save();
        self.close_library();
        self.full_dirty = true;
        self.invalidate();
        Ok(())
    }

    /// Canvases kept by older versions ("keep my canvas") become boards in the Library.
    /// With `open`, the recovered board is opened (used after updating from such a version).
    pub fn migrate_kept_canvas(&mut self, open: bool) {
        let Some(s) = crate::session::load() else { return };
        if s.canvas.tiles.is_empty() {
            crate::session::clear();
            return;
        }
        let path = crate::board::unused_path(&platform::boards_dir(), "Recovered board");
        let prev = std::mem::replace(&mut self.canvas, s.canvas);
        let view = (self.ox, self.oy, self.zoom);
        (self.ox, self.oy, self.zoom) = (s.ox, s.oy, s.zoom);
        let thumb = self.thumbnail_png();
        let saved = crate::board::save(&path, &self.canvas, self.ox, self.oy, self.zoom, &thumb);
        if saved.is_ok() {
            crate::session::clear();
            self.library.touch(&path);
            self.library.save();
        }
        if open && saved.is_ok() {
            self.file_path = Some(path);
            self.full_dirty = true;
            self.invalidate();
        } else {
            self.canvas = prev;
            (self.ox, self.oy, self.zoom) = view;
        }
    }

    /// Export what's on the board as a PNG (transparent background); the board itself is unchanged.
    pub fn export_png(&mut self, path: &Path) -> Result<(), String> {
        self.commit_floating();
        let b = self.canvas.bounds().ok_or_else(|| "The board is empty - nothing to export.".to_string())?;
        let px = self.canvas.read_rect(b);
        platform::save_png(path, b.w(), b.h(), &px)?;
        self.show_toast(format!("Exported {}", path.display()), false);
        Ok(())
    }

    /// Write Claude's answer on the canvas just after the evaluated area (one undoable step).
    fn write_answer(&mut self, rect: WRect, o: crate::ai::EvalOut) {
        if o.result.is_empty() {
            let msg = if o.note.is_empty() { format!("{} didn't find anything to evaluate there.", self.ai_label()) } else { o.note };
            self.show_toast(msg, false);
            return;
        }
        let text = crate::ai::answer_text(&o);
        let h = rect.h();
        let px = ((h as f32) * 0.5).clamp(22.0, 72.0) as i32;
        let Some(img) = crate::ai::render_text(&text, px, ANSWER) else { return };
        let gap = px * 2 / 5 + 4;
        let x = rect.x1 + gap;
        let y = if h <= 3 * px { rect.y0 + (h - img.h) / 2 } else { rect.y1 - img.h };
        let dest = WRect::new(x, y, x + img.w, y + img.h);
        let mut txn = Txn::default();
        self.canvas.stamp(&mut txn, &img.px, dest);
        self.mark_world(dest);
        self.commit(txn);
        let mut msg = format!("{} read:  {}", self.ai_label(), o.expression);
        if !o.note.is_empty() {
            msg.push_str("   \u{b7}   ");
            msg.push_str(&o.note);
        }
        self.show_toast(msg, false);
    }

    /// Insert an image as a floating selection (like Paint's paste).
    pub fn place_image(&mut self, img: Image, at: Option<(i32, i32)>) {
        if img.w <= 0 || img.h <= 0 {
            return;
        }
        self.commit_floating();
        self.sel = None;
        self.tool = Tool::Select;
        let lay = self.layout();
        let m = (16.0 * self.scale()) as i32;
        let top = (lay.panel.y + lay.panel.h) as i32 + m;
        let (vx0, vy0) = (self.wxi(m), self.wyi(top));
        let (vx1, vy1) = (self.wxi(self.w - m), self.wyi(self.h - m));
        let (mut x, mut y) = match at {
            Some((sx, sy)) => (self.wxi(sx), self.wyi(sy)),
            None => (vx0, vy0),
        };
        x = x.min(vx1 - img.w).max(vx0);
        y = y.min(vy1 - img.h).max(vy0);
        let r = WRect::new(x, y, x + img.w, y + img.h);
        self.floating = Some(Floating { buf: img.px, rect: r, txn: Txn::default(), mips: Vec::new() });
        self.mark_world(r);
        self.apply_cursor();
    }

    pub fn new_doc(&mut self) {
        self.drag = Drag::None;
        self.end_transform();
        self.canvas = Canvas::default();
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
        self.saved_id = 0;
        self.file_path = None;
        self.floating = None;
        self.sel = None;
        self.zoom = 1.0;
        self.ox = 0.0;
        self.oy = 0.0;
        self.card = None;
        self.close_ask();
        self.close_library();
        self.full_dirty = true;
        self.invalidate();
    }

    pub fn open_path(&mut self, path: PathBuf, as_document: bool) -> Result<(), String> {
        let img = platform::load_image_file(&path)?;
        if as_document || !self.has_content() {
            // The image starts a new (unsaved) board; boards are saved as .bpaint, never over the image.
            self.new_doc();
            let r = WRect::new(0, 0, img.w, img.h);
            let mut txn = Txn::default();
            self.canvas.stamp(&mut txn, &img.px, r);
            self.commit(txn);
            self.fit_rect(r, 1.0);
            let _ = path;
        } else {
            self.close_library();
            self.place_image(img, None);
        }
        self.invalidate();
        Ok(())
    }

    fn fit_rect(&mut self, r: WRect, max_zoom: f64) {
        let s = self.scale() as f64;
        let lay = self.layout();
        let top = (lay.panel.y + lay.panel.h) as f64 + 16.0 * s;
        let aw = (self.w as f64 - 48.0 * s).max(50.0);
        let ah = (self.h as f64 - top - 24.0 * s).max(50.0);
        let mut z = (aw / r.w() as f64).min(ah / r.h() as f64).min(max_zoom).clamp(MIN_ZOOM, MAX_ZOOM);
        if (z - 1.0).abs() < 0.03 {
            z = 1.0;
        }
        self.zoom = z;
        self.ox = (self.w as f64 / 2.0 - (r.x0 as f64 + r.w() as f64 / 2.0) * z).round();
        self.oy = (top + ah / 2.0 - (r.y0 as f64 + r.h() as f64 / 2.0) * z).round();
        self.invalidate();
    }

    fn fit_all(&mut self) {
        let mut b = self.canvas.bounds().unwrap_or(WRect::EMPTY);
        if let Some(f) = &self.floating {
            b = b.union(&f.rect);
        }
        if b.is_empty() {
            self.zoom = 1.0;
            self.ox = 0.0;
            self.oy = 0.0;
            self.invalidate();
        } else {
            self.fit_rect(b, 2.0);
        }
    }

    pub fn save_settings(&self) {
        let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        let ok = unsafe { GetWindowPlacement(self.hwnd, &mut wp) } != 0;
        let r = wp.rcNormalPosition;
        Settings {
            rect: if ok { Some((r.left, r.top, r.right, r.bottom)) } else { None },
            maximized: ok && (wp.showCmd as i32 == SW_SHOWMAXIMIZED || (wp.flags & WPF_RESTORETOMAXIMIZED) != 0),
            color: self.color,
            custom: self.custom,
            brush: self.brush,
            eraser: self.eraser,
            grid: self.grid,
            autosave: self.autosave,
            auto_update: self.auto_update,
            provider: self.provider,
            use_claude_code: self.use_claude_code,
            use_codex: self.use_codex,
            install_prompt: self.install_prompt,
        }
        .save();
    }
}
