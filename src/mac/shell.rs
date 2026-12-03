//! The macOS shell: a winit window whose events become the app's window messages (the same
//! ones Windows sends), a softbuffer surface that shows the app's frames, timers, and the queue
//! of messages posted by background threads.
//!
//! Mac conventions: Cmd works like Ctrl does on Windows (Cmd+Z, Cmd+scroll to zoom...),
//! Control-click is a right click, trackpad scrolling pans and pinching zooms.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::macos::EventLoopBuilderExtMacOS;
use winit::window::{CursorIcon, CustomCursor, Theme, Window, WindowId};

use super::edit;
use super::text::Target;
use super::w32::{self, *};
use crate::app::{App, Out, BG, WM_APP_OPEN};
use crate::platform::Settings;

static START: OnceLock<Instant> = OnceLock::new();

/// When the process started (for startup-time tests).
pub fn started() -> Instant {
    *START.get_or_init(Instant::now)
}

struct Wake;

pub fn run() {
    started();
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
                    crate::update::pretend_version(v.to_string_lossy().into_owned());
                }
            }
            // Finder adds things like -psn_0_12345.
            Some(s) if s.starts_with('-') => {}
            _ if file_arg.is_none() => file_arg = Some(PathBuf::from(a)),
            _ => {}
        }
    }
    let settings = if startup_test.is_some() { Settings::default() } else { Settings::load() };
    let event_loop = match EventLoop::<Wake>::with_user_event().with_default_menu(false).build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("BetterPaint couldn't start: {e}");
            return;
        }
    };
    let proxy = event_loop.create_proxy();
    w32::set_waker(Box::new(move || {
        let _ = proxy.send_event(Wake);
    }));
    let mut shell = Shell {
        settings,
        startup_test,
        file_arg,
        restore,
        window: None,
        surface: None,
        surface_size: (0, 0),
        frame_bitmap: None,
        mouse: (0, 0),
        buttons: 0,
        mods: ModifiersState::empty(),
        ctrl_click: false,
        edit_down: false,
        wheel: (0.0, 0.0),
        cursor: IDC_ARROW as HCURSOR,
        cursor_shown: None,
        cursors: HashMap::new(),
        destroyed: false,
    };
    let _ = event_loop.run_app(&mut shell);
}

struct Shell {
    settings: Settings,
    startup_test: Option<PathBuf>,
    file_arg: Option<PathBuf>,
    restore: bool,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    surface_size: (u32, u32),
    /// The bitmap the app last blitted to the window.
    frame_bitmap: Option<usize>,
    mouse: (i32, i32),
    /// MK_*BUTTON flags of the buttons held.
    buttons: usize,
    mods: ModifiersState,
    /// The left button is down as a Control-click (a right click).
    ctrl_click: bool,
    /// The left button went down on an edit box.
    edit_down: bool,
    /// Fractions of wheel "notches" not sent yet (trackpads send tiny steps).
    wheel: (f64, f64),
    /// The cursor the app wants, and what is on screen now ((handle, over an edit box)).
    cursor: HCURSOR,
    cursor_shown: Option<(usize, bool)>,
    cursors: HashMap<usize, CustomCursor>,
    destroyed: bool,
}

fn pack(x: i32, y: i32) -> LPARAM {
    (((y as i16 as u16 as u32) << 16) | (x as i16 as u16 as u32)) as i32 as LPARAM
}

impl Shell {
    /// Send a message to the app's window procedure, then run any modal work it asks for.
    fn dispatch(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match crate::with_app(|a| a.handle(msg, wp, lp)) {
            Some(Out::Ret(v)) => v,
            Some(Out::Defer(d, v)) => {
                crate::run_deferred(main_hwnd(), d);
                v
            }
            _ => 0,
        }
    }

    /// MK_* flags for mouse messages.
    fn mk(&self) -> WPARAM {
        let mut f = self.buttons;
        if self.mods.shift_key() {
            f |= MK_SHIFT;
        }
        if self.mods.super_key() {
            f |= MK_CONTROL;
        }
        f
    }

    fn start(&mut self, el: &ActiveEventLoop) {
        let mut attrs = Window::default_attributes()
            .with_title("BetterPaint")
            .with_min_inner_size(LogicalSize::new(420.0, 300.0))
            .with_theme(Some(Theme::Dark))
            .with_visible(false);
        let screen = el.primary_monitor().map(|m| m.size().to_logical::<f64>(m.scale_factor()));
        match self.settings.rect {
            Some((l, t, r, b)) if r - l >= 200 && b - t >= 150 => {
                attrs = attrs.with_inner_size(LogicalSize::new((r - l) as f64, (b - t) as f64));
                let on_screen = screen.is_none_or(|s| (l as f64) < s.width - 60.0 && (t as f64) < s.height - 60.0 && r > 60 && b > 30);
                if on_screen {
                    attrs = attrs.with_position(LogicalPosition::new(l as f64, t as f64));
                }
            }
            _ => {
                let (w, h) = screen.map(|s| (s.width * 0.8, s.height * 0.85)).unwrap_or((1280.0, 800.0));
                attrs = attrs.with_inner_size(LogicalSize::new(w, h));
            }
        }
        if self.settings.maximized {
            attrs = attrs.with_maximized(true);
        }
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("BetterPaint couldn't open its window: {e}");
                el.exit();
                return;
            }
        };
        let surface = softbuffer::Context::new(window.clone()).and_then(|c| softbuffer::Surface::new(&c, window.clone()));
        match surface {
            Ok(s) => self.surface = Some(s),
            Err(e) => {
                eprintln!("BetterPaint couldn't draw to its window: {e}");
                el.exit();
                return;
            }
        }
        let size = window.inner_size();
        w32::with_state(|s| {
            s.window = Some(window.clone());
            s.size = (size.width as i32, size.height as i32);
            s.scale = window.scale_factor();
        });
        self.window = Some(window.clone());

        let testing = self.startup_test.is_some();
        let mut app = App::new(main_hwnd(), &self.settings);
        app.startup_test = self.startup_test.take();
        crate::set_app(app);
        if testing && std::env::var_os("BP_SNAPSHOT_LIBRARY").is_some() {
            crate::with_app(|a| {
                if let Some((x, y)) = std::env::var("BP_SNAPSHOT_MOUSE").ok().and_then(|m| {
                    let (x, y) = m.split_once(',')?;
                    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                }) {
                    a.mouse = (x, y);
                }
                a.open_library();
            });
        }
        if !testing {
            // Always start on a fresh board; open a board/image given on the command line, and
            // move a canvas kept by an older version into the Library.
            let (restore, file) = (self.restore, self.file_arg.take());
            crate::with_app(|a| {
                a.pending_restore = restore && file.is_none();
                a.pending_open = file;
            });
            unsafe { PostMessageW(main_hwnd(), WM_APP_OPEN, 0, 0) };
            crate::with_app(|a| a.start_background_tasks());
        }
        window.set_visible(true);
        window.focus_window();
        window.request_redraw();
    }

    /// Show the app's latest frame (plus edit boxes) in the window.
    fn present(&mut self) {
        let (Some(window), Some(surface), Some(bmp)) = (&self.window, &mut self.surface, self.frame_bitmap) else { return };
        let Some((px, w, h)) = w32::bitmap_pixels(bmp) else { return };
        let size = window.inner_size();
        let (Some(sw), Some(sh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if self.surface_size != (size.width, size.height) {
            if surface.resize(sw, sh).is_err() {
                return;
            }
            self.surface_size = (size.width, size.height);
        }
        let Ok(mut buf) = surface.buffer_mut() else { return };
        let (bw, bh) = (size.width as i32, size.height as i32);
        let src = unsafe { std::slice::from_raw_parts(px, (w * h) as usize) };
        for y in 0..bh {
            let row = &mut buf[(y * bw) as usize..((y + 1) * bw) as usize];
            if y < h {
                let n = w.min(bw) as usize;
                for (d, s) in row[..n].iter_mut().zip(&src[(y * w) as usize..(y * w) as usize + n]) {
                    *d = s & 0xFF_FFFF;
                }
                row[n..].fill(BG);
            } else {
                row.fill(BG);
            }
        }
        edit::draw_all(Target { px: buf.as_mut_ptr(), w: bw, h: bh }, window.scale_factor());
        let _ = buf.present();
    }

    fn apply_cursor(&mut self, el: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else { return };
        let over_edit = edit::edit_at(self.mouse.0, self.mouse.1).is_some();
        let key = (self.cursor as usize, over_edit);
        if self.cursor_shown == Some(key) {
            return;
        }
        self.cursor_shown = Some(key);
        if over_edit {
            window.set_cursor_visible(true);
            window.set_cursor(CursorIcon::Text);
            return;
        }
        let h = self.cursor as usize;
        if h == 0 {
            window.set_cursor_visible(false);
            return;
        }
        window.set_cursor_visible(true);
        if h < 0x10000 {
            window.set_cursor(match h {
                32513 => CursorIcon::Text,
                32515 => CursorIcon::Crosshair,
                32646 => CursorIcon::Move,
                32649 => CursorIcon::Pointer,
                _ => CursorIcon::Default,
            });
            return;
        }
        if !self.cursors.contains_key(&h) {
            // Forget cursors the app has destroyed.
            self.cursors.retain(|k, _| w32::with_cursor_image(*k as HCURSOR, |_| ()).is_some());
            let src = w32::with_cursor_image(self.cursor, |img| {
                winit::window::CustomCursor::from_rgba(img.rgba.clone(), img.w, img.h, img.hot.0, img.hot.1)
            });
            match src {
                Some(Ok(s)) => {
                    self.cursors.insert(h, el.create_custom_cursor(s));
                }
                _ => {
                    window.set_cursor(CursorIcon::Crosshair);
                    return;
                }
            }
        }
        if let Some(c) = self.cursors.get(&h) {
            window.set_cursor(c.clone());
        }
    }

    /// After handling anything: cursor, presenting, closing.
    fn after(&mut self, el: &ActiveEventLoop) {
        if let Some(c) = w32::with_state(|s| s.want_cursor.take()) {
            self.cursor = c;
        }
        self.apply_cursor(el);
        let (from, dirty) = w32::with_state(|s| (s.present_from.take(), std::mem::take(&mut s.edits_dirty)));
        if from.is_some() {
            self.frame_bitmap = from;
        }
        if from.is_some() || dirty {
            self.present();
        }
        if w32::with_state(|s| s.destroy) && !self.destroyed {
            self.destroyed = true;
            self.dispatch(WM_DESTROY, 0, 0);
        }
        if w32::with_state(|s| s.quit) {
            el.exit();
        }
    }

    /// Messages background threads and edit boxes posted (PostMessageW).
    fn deliver_posted(&mut self) {
        for (h, msg, wp, lp) in w32::take_posted() {
            if h == main_hwnd() {
                self.dispatch(msg, wp, lp);
            } else {
                unsafe { call_edit(h, msg, wp, lp) };
            }
        }
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let mut b = match button {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 3,
            _ => return,
        };
        // Control-click is a right click on the Mac.
        if b == 1 && pressed && self.mods.control_key() {
            self.ctrl_click = true;
        }
        if b == 1 && self.ctrl_click {
            b = 2;
            if !pressed {
                self.ctrl_click = false;
            }
        }
        let flag = [0, MK_LBUTTON, MK_RBUTTON, MK_MBUTTON][b];
        if pressed {
            self.buttons |= flag;
        } else {
            self.buttons &= !flag;
        }
        let (x, y) = self.mouse;
        // Clicks on an edit box go to it, like a child window on Windows.
        if b == 1 && pressed {
            if let Some(e) = edit::edit_at(x, y) {
                unsafe { SetFocus(e) };
                w32::with_edit(e, |ed| ed.click(x, y));
                self.edit_down = true;
                return;
            }
        }
        if b == 1 && !pressed && self.edit_down {
            self.edit_down = false;
            return;
        }
        let msg = match (b, pressed) {
            (1, true) => WM_LBUTTONDOWN,
            (1, false) => WM_LBUTTONUP,
            (2, true) => WM_RBUTTONDOWN,
            (2, false) => WM_RBUTTONUP,
            (_, true) => WM_MBUTTONDOWN,
            (_, false) => WM_MBUTTONUP,
        };
        let mk = self.mk();
        self.dispatch(msg, mk, pack(x, y));
    }

    fn wheel(&mut self, dx: f64, dy: f64, ctrl: bool) {
        // Whole steps of 1/120 notch; keep the rest for next time.
        self.wheel.0 += dx;
        self.wheel.1 += dy;
        let (sx, sy) = (self.wheel.0.trunc(), self.wheel.1.trunc());
        self.wheel.0 -= sx;
        self.wheel.1 -= sy;
        let mut mk = self.mk();
        if ctrl {
            mk |= MK_CONTROL;
        }
        let lp = pack(self.mouse.0, self.mouse.1);
        let word = |v: f64| ((v.clamp(-32000.0, 32000.0) as i16 as u16 as usize) << 16) | (mk & 0xFFFF);
        if sy != 0.0 {
            self.dispatch(WM_MOUSEWHEEL, word(sy), lp);
        }
        if sx != 0.0 {
            self.dispatch(WM_MOUSEHWHEEL, word(sx), lp);
        }
    }

    fn key(&mut self, ev: KeyEvent) {
        let pressed = ev.state == ElementState::Pressed;
        let cmd = self.mods.super_key();
        // Mac window shortcuts.
        if pressed && cmd {
            if let PhysicalKey::Code(code) = ev.physical_key {
                match code {
                    KeyCode::KeyQ | KeyCode::KeyW => {
                        self.dispatch(WM_CLOSE, 0, 0);
                        return;
                    }
                    KeyCode::KeyM => {
                        if let Some(w) = &self.window {
                            w.set_minimized(true);
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
        let vk = vk_for(&ev, self.mods.alt_key());
        if let Some(vk) = vk {
            if !matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU) {
                w32::with_state(|s| {
                    if pressed {
                        s.keys.insert(vk);
                    } else {
                        s.keys.remove(&vk);
                    }
                });
            }
        }
        let mut lp: LPARAM = if ev.repeat { 1 << 30 } else { 0 };
        if !pressed {
            lp |= (1 << 30) | (1 << 31);
        }
        let focus = w32::with_state(|s| s.focus) as HWND;
        if focus != main_hwnd() && w32::with_edit(focus, |_| ()).is_some() {
            unsafe {
                if let Some(vk) = vk {
                    call_edit(focus, if pressed { WM_KEYDOWN } else { WM_KEYUP }, vk as usize, lp);
                }
                if pressed {
                    for c in chars_for(&ev, cmd) {
                        if w32::with_edit(focus, |_| ()).is_none() {
                            break;
                        }
                        call_edit(focus, WM_CHAR, c as usize, lp);
                    }
                }
            }
            return;
        }
        if let Some(vk) = vk {
            self.dispatch(if pressed { WM_KEYDOWN } else { WM_KEYUP }, vk as usize, lp);
        }
    }
}

/// Virtual-key code for a key press (letters and symbols by what they type, so other keyboard
/// layouts work; with Option held, by position, since Option changes what keys type).
fn vk_for(ev: &KeyEvent, alt: bool) -> Option<u16> {
    if let Key::Named(n) = &ev.logical_key {
        let v = match n {
            NamedKey::Enter => VK_RETURN,
            NamedKey::Escape => VK_ESCAPE,
            NamedKey::Backspace => VK_BACK,
            NamedKey::Delete => VK_DELETE,
            NamedKey::Tab => VK_TAB,
            NamedKey::Space => VK_SPACE,
            NamedKey::ArrowLeft => VK_LEFT,
            NamedKey::ArrowRight => VK_RIGHT,
            NamedKey::ArrowUp => VK_UP,
            NamedKey::ArrowDown => VK_DOWN,
            NamedKey::Home => VK_HOME,
            NamedKey::End => VK_END,
            NamedKey::PageUp => VK_PRIOR,
            NamedKey::PageDown => VK_NEXT,
            NamedKey::Shift => VK_SHIFT,
            NamedKey::Super => VK_CONTROL,
            NamedKey::Alt => VK_MENU,
            NamedKey::F1 => VK_F1,
            NamedKey::F10 => VK_F10,
            _ => return None,
        };
        return Some(v);
    }
    let by_char = |c: char| -> Option<u16> {
        Some(match c.to_ascii_uppercase() {
            c @ ('A'..='Z' | '0'..='9') => c as u16,
            '=' | '+' => VK_OEM_PLUS,
            '-' | '_' => VK_OEM_MINUS,
            ',' | '<' => VK_OEM_COMMA,
            '/' | '?' => VK_OEM_2,
            '[' | '{' => VK_OEM_4,
            ']' | '}' => VK_OEM_6,
            ' ' => VK_SPACE,
            _ => return None,
        })
    };
    if !alt {
        if let Key::Character(s) = &ev.logical_key {
            if let Some(v) = s.chars().next().and_then(by_char) {
                return Some(v);
            }
        }
    }
    let PhysicalKey::Code(code) = ev.physical_key else { return None };
    let name = format!("{code:?}");
    if let Some(l) = name.strip_prefix("Key") {
        return l.chars().next().map(|c| c as u16);
    }
    if let Some(d) = name.strip_prefix("Digit") {
        return d.chars().next().map(|c| c as u16);
    }
    Some(match code {
        KeyCode::Equal => VK_OEM_PLUS,
        KeyCode::Minus => VK_OEM_MINUS,
        KeyCode::Comma => VK_OEM_COMMA,
        KeyCode::Slash => VK_OEM_2,
        KeyCode::BracketLeft => VK_OEM_4,
        KeyCode::BracketRight => VK_OEM_6,
        KeyCode::NumpadAdd => VK_ADD,
        KeyCode::NumpadSubtract => VK_SUBTRACT,
        KeyCode::NumpadDivide => VK_DIVIDE,
        _ => return None,
    })
}

/// Characters a key press types into an edit box (WM_CHAR), including the control characters
/// Windows sends for Backspace, Enter and Ctrl+letter (here Cmd+letter: Cmd+A, Cmd+C, Cmd+V...).
fn chars_for(ev: &KeyEvent, cmd: bool) -> Vec<char> {
    if cmd {
        if let PhysicalKey::Code(code) = ev.physical_key {
            let name = format!("{code:?}");
            if let Some(l) = name.strip_prefix("Key").and_then(|l| l.chars().next()) {
                return vec![char::from(l as u8 - b'A' + 1)];
            }
        }
        return Vec::new();
    }
    match &ev.logical_key {
        Key::Named(NamedKey::Enter) => return vec!['\r'],
        Key::Named(NamedKey::Backspace) => return vec!['\u{8}'],
        Key::Named(NamedKey::Escape) => return vec!['\u{1b}'],
        Key::Named(NamedKey::Tab) => return Vec::new(),
        _ => {}
    }
    ev.text.as_ref().map(|t| t.chars().filter(|c| *c >= ' ' && *c != '\u{7f}').collect()).unwrap_or_default()
}

impl ApplicationHandler<Wake> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            self.start(el);
            self.after(el);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.dispatch(WM_CLOSE, 0, 0);
            }
            WindowEvent::Resized(size) => {
                w32::with_state(|s| s.size = (size.width as i32, size.height as i32));
                let lp = (((size.height.min(0xFFFF)) << 16) | size.width.min(0xFFFF)) as LPARAM;
                self.dispatch(WM_SIZE, SIZE_RESTORED as usize, lp);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                w32::with_state(|s| s.scale = scale_factor);
                let dpi = (96.0 * scale_factor).round() as usize;
                let (w, h) = w32::with_state(|s| s.size);
                let r = RECT { left: 0, top: 0, right: w, bottom: h };
                self.dispatch(WM_DPICHANGED, dpi | (dpi << 16), &r as *const RECT as LPARAM);
            }
            WindowEvent::RedrawRequested => {
                self.dispatch(WM_PAINT, 0, 0);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = (position.x.round() as i32, position.y.round() as i32);
                let mk = self.mk();
                self.dispatch(WM_MOUSEMOVE, mk, pack(self.mouse.0, self.mouse.1));
            }
            WindowEvent::CursorLeft { .. } => {
                if self.buttons == 0 {
                    self.dispatch(WM_MOUSELEAVE, 0, 0);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(button, state == ElementState::Pressed),
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                // 120 = one wheel notch, which scrolls 100 points in the app.
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-(x as f64) * 120.0, y as f64 * 120.0),
                    MouseScrollDelta::PixelDelta(p) => (-p.x * 1.2 / scale, p.y * 1.2 / scale),
                };
                self.wheel(dx, dy, false);
            }
            WindowEvent::PinchGesture { delta, .. } => {
                if delta.is_finite() && delta > -0.99 {
                    // The app zooms 1.2x per notch with Ctrl held.
                    let notches = (1.0 + delta).ln() / 1.2f64.ln();
                    self.wheel(0.0, notches * 120.0, true);
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                let mods = self.mods;
                w32::with_state(|s| {
                    for (vk, on) in [(VK_SHIFT, mods.shift_key()), (VK_CONTROL, mods.super_key()), (VK_MENU, mods.alt_key())] {
                        if on {
                            s.keys.insert(vk);
                        } else {
                            s.keys.remove(&vk);
                        }
                    }
                });
            }
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                if !is_synthetic {
                    self.key(event);
                }
            }
            WindowEvent::DroppedFile(path) => {
                let h = w32::make_drop(vec![path], POINT { x: self.mouse.0, y: self.mouse.1 });
                self.dispatch(WM_DROPFILES, h as usize, 0);
            }
            WindowEvent::Focused(false) => {
                w32::with_state(|s| s.keys.clear());
                self.dispatch(WM_KILLFOCUS, 0, 0);
            }
            _ => {}
        }
        self.after(el);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _e: Wake) {
        self.deliver_posted();
        self.after(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Messages posted while we were busy, then timers that are due.
        self.deliver_posted();
        for id in w32::due_timers(Instant::now()) {
            self.dispatch(WM_TIMER, id, 0);
        }
        self.after(el);
        el.set_control_flow(match w32::next_timer() {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if !self.destroyed {
            // Quit from outside the app (e.g. logging out): keep the work.
            crate::with_app(|a| {
                if a.autosave {
                    let _ = a.autosave_now();
                }
                a.save_settings();
            });
        }
    }
}
