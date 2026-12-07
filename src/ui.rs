//! Toolbar layout, hit testing and overlay drawing.

use std::hash::{Hash, Hasher};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{RECT, SIZE};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    DrawTextW, GdiFlush, GetTextExtentPoint32W, IntersectClipRect, RestoreDC, SaveDC, SelectObject, SetBkMode, SetTextColor, TextOutW,
    DT_CALCRECT, DT_EDITCONTROL, DT_NOPREFIX, DT_WORDBREAK, HFONT, TRANSPARENT,
};
#[cfg(target_os = "macos")]
use crate::mac::w32::*;

use crate::app::*;
use crate::gfx::*;

/// Clickable things on the Settings screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SAction {
    Close,
    /// Which AI answers "=" and "/".
    SetProvider(crate::settings::Provider),
    /// Get / sign in to / turn on-off the chosen AI's CLI (Claude Code or Codex).
    CliGet,
    CliSignIn,
    CliToggle,
    PasteKey,
    RemoveKey,
    ToggleAutosave,
    OpenBoardsFolder,
    ToggleGrid,
    ToggleAutoUpdate,
    CheckUpdate,
    InstallUpdate,
    OpenRelease,
    OpenGithub,
}

/// A board shown in the Library.
pub struct LibItem {
    pub path: std::path::PathBuf,
    pub name: String,
    pub opened: u64,
    pub exists: bool,
    /// Preview loaded (or found missing).
    pub loaded: bool,
    pub thumb: Option<crate::platform::Image>,
}

/// Clickable things in the Library.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LibAct {
    Close,
    NewBoard,
    OpenFile,
    Open(usize),
    Rename(usize),
    Folder(usize),
    Remove(usize),
}

pub struct LibLayout {
    pub us: f32,
    pub header_h: f32,
    /// (item index, card, preview area, name row)
    pub cards: Vec<(usize, FRect, FRect, FRect)>,
    /// (action, rect, label, primary). Header buttons first, then the hovered card's buttons.
    pub buttons: Vec<(LibAct, FRect, &'static str, bool)>,
    pub max_scroll: f32,
}

pub enum SItem {
    Text { x: f32, y: f32, text: String, font: u8, color: u32 },
    Button { act: SAction, rect: FRect, text: String, primary: bool },
    Toggle { act: SAction, rect: FRect, on: bool },
    Line { x0: f32, x1: f32, y: f32 },
}

pub struct SLayout {
    pub panel: FRect,
    pub items: Vec<SItem>,
    pub hits: Vec<(SAction, FRect)>,
}

/// What the "update" area shows.
#[derive(Clone, Debug)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(crate::update::Release),
    Downloading,
    Failed(String),
}

/// Where the parts of the answer card are on screen.
pub struct CardLayout {
    pub us: f32,
    pub panel: FRect,
    /// Visible area of the (scrollable) reply text.
    pub text: FRect,
    pub content_h: f32,
    pub close: FRect,
    pub copy: FRect,
    pub question: String,
    pub footer: String,
}

/// What a menu item does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MenuCmd {
    NewBoard,
    Open,
    Recent(usize),
    Library,
    Save,
    SaveAs,
    Export,
    ShowInFolder,
    Settings,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    CopyTransparent,
    Paste,
    Delete,
    SelectAll,
    Deselect,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FitAll,
    ResetView,
    ToggleGrid,
    Evaluate,
    Ask,
    UseClaude,
    UseChatGPT,
    AiAccounts,
    Shortcuts,
    CheckUpdates,
    WhatsNew,
    Github,
    About,
    FreeTransform,
    FlipH,
    FlipV,
    Rotate180,
    /// 90 degrees clockwise.
    Rotate90,
    /// 90 degrees counter-clockwise.
    Rotate90Back,
    ResetTransform,
    ApplyTransform,
    CancelTransform,
}

impl MenuCmd {
    /// Commands that work on the Free Transform itself (everything else applies it first).
    pub fn is_transform(self) -> bool {
        use MenuCmd::*;
        matches!(self, FreeTransform | FlipH | FlipV | Rotate180 | Rotate90 | Rotate90Back | ResetTransform | ApplyTransform | CancelTransform)
    }
}

/// One row of a drop-down menu (an empty label is a separator).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct MenuItem {
    pub label: String,
    pub keys: &'static str,
    pub cmd: Option<MenuCmd>,
    pub enabled: bool,
    pub checked: bool,
    pub sub: Vec<MenuItem>,
}

impl MenuItem {
    fn new(label: &str, keys: &'static str, cmd: MenuCmd, enabled: bool) -> MenuItem {
        MenuItem { label: label.into(), keys, cmd: Some(cmd), enabled, checked: false, sub: Vec::new() }
    }
    fn check(mut self, on: bool) -> MenuItem {
        self.checked = on;
        self
    }
    fn sep() -> MenuItem {
        MenuItem { label: String::new(), keys: "", cmd: None, enabled: false, checked: false, sub: Vec::new() }
    }
    pub fn is_sep(&self) -> bool {
        self.label.is_empty()
    }
    /// Can be clicked / chosen with Enter (separators, disabled rows and submenus can't).
    pub fn actionable(&self) -> bool {
        self.enabled && self.cmd.is_some() && self.sub.is_empty()
    }
}

/// The menu bar's titles and their Alt+letter keys.
pub const MENUS: [(&str, char); 5] = [("File", 'F'), ("Edit", 'E'), ("View", 'V'), ("AI", 'A'), ("Help", 'H')];

/// Where the menu bar and the open menu are.
pub struct MenuLayout {
    pub us: f32,
    pub bar: FRect,
    pub titles: Vec<FRect>,
    pub items: Vec<MenuItem>,
    pub drop: Option<FRect>,
    pub rows: Vec<FRect>,
    pub sub_items: Vec<MenuItem>,
    pub sub: Option<FRect>,
    pub sub_rows: Vec<FRect>,
    /// The right-click menu.
    pub ctx_items: Vec<MenuItem>,
    pub ctx: Option<FRect>,
    pub ctx_rows: Vec<FRect>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MenuHit {
    /// The empty part of the menu bar.
    Bar,
    Title(usize),
    Item(usize),
    SubItem(usize),
    /// A row of the right-click menu.
    CtxItem(usize),
    /// Inside an open menu, but not on a row that does anything.
    Panel,
}

pub struct Layout {
    pub us: f32,
    /// The menu bar across the top.
    pub bar: FRect,
    pub panel: FRect,
    pub items: Vec<(UiItem, FRect)>,
    pub seps: Vec<f32>,
    pub label: FRect,
}

/// Text as shown: on the Mac, shortcuts use the Command / Option symbols instead of Ctrl / Alt
/// (the keys work that way there too).
#[cfg(target_os = "macos")]
fn shown(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("Ctrl") && !s.contains("Alt") {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(
        s.replace("Ctrl+Shift+", "\u{21e7}\u{2318}")
            .replace("Ctrl+drag", "\u{2318}-drag")
            .replace("Ctrl+wheel", "\u{2318}+scroll")
            .replace("Ctrl+", "\u{2318}")
            .replace("Alt + mouse wheel", "\u{2325} + scroll")
            .replace("Alt+", "\u{2325}"),
    )
}

#[cfg(not(target_os = "macos"))]
fn shown(s: &str) -> &str {
    s
}

fn hsh<T: Hash>(t: T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

fn colorref(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}


const ASK_HINT: &str = "Enter to ask  \u{b7}  Shift+Enter for a new line  \u{b7}  Esc to cancel";

const HELP: [(&str, &str); 24] = [
    ("=", "With an area selected: the AI reads the handwriting and writes the answer"),
    ("/", "With an area selected: ask the AI a question (it draws only if you ask it to)"),
    ("Ctrl+L", "Library: all your boards   \u{b7}   Ctrl+N = new board"),
    ("Alt+F  E  V  A  H", "Open the File, Edit, View, AI and Help menus"),
    ("Ctrl+T", "Free Transform: drag handles to resize, outside to rotate, right-click to flip"),
    ("Ctrl+Shift+C", "Copy the selection with a transparent background"),
    ("Ctrl+,", "Settings: sign in to AI, preferences, updates"),
    ("B", "Brush"),
    ("E", "Eraser   \u{b7}   right-drag erases with any drawing tool"),
    ("S", "Select   \u{b7}   drag inside to move, Ctrl+drag to duplicate"),
    ("L  A  R  O", "Line, Arrow, Rectangle, Ellipse   \u{b7}   hold Shift to snap"),
    ("1 \u{2026} 0", "Palette colors   \u{b7}   Alt+click picks a color from the canvas"),
    ("[   ]", "Smaller / bigger brush   \u{b7}   or Alt + mouse wheel"),
    ("Wheel", "Scroll   \u{b7}   Shift+wheel scrolls sideways"),
    ("Ctrl+wheel", "Zoom at the cursor   \u{b7}   Ctrl+0 = 100%   \u{b7}   F = fit everything"),
    ("Middle-drag", "Pan   \u{b7}   or hold Space and drag"),
    ("Ctrl+V", "Paste an image (screenshots, copied images, image files)"),
    ("Ctrl+C / X", "Copy / cut the selection   \u{b7}   Ctrl+A selects everything, Ctrl+D deselects"),
    ("Delete", "Delete the selection   \u{b7}   Enter or Esc drops it in place"),
    ("Arrows", "Nudge the selection (Shift = 10 px)"),
    ("Ctrl+Z / Y", "Undo / redo"),
    ("Ctrl+S", "Save (asks where the first time)   \u{b7}   Ctrl+Shift+S = save as   \u{b7}   Ctrl+E = PNG"),
    ("Ctrl+O", "Open a board, or insert an image"),
    ("G", "Toggle the grid"),
];

/// Height of the menu bar (in UI units).
const MENU_BAR_H: f32 = 30.0;

const HINT: &str = "Draw anywhere   \u{b7}   Ctrl+V pastes an image   \u{b7}   F1 shows all shortcuts";

impl App {
    /// Name of the AI that answers "=" and "/".
    pub fn ai_label(&self) -> &'static str {
        match self.provider {
            crate::settings::Provider::Claude => "Claude",
            crate::settings::Provider::OpenAI => "ChatGPT",
        }
    }

    fn eval_text(&self) -> String {
        format!("Asking {}\u{2026}", self.ai_label())
    }

    pub fn layout(&self) -> Layout {
        const PAD: f32 = 6.0;
        const BTN: f32 = 32.0;
        const GAP: f32 = 2.0;
        const SEP: f32 = 15.0;
        const SW: f32 = 26.0;
        const LBL: f32 = 44.0;
        let mut items: Vec<(UiItem, f32, f32)> = Vec::with_capacity(32);
        let mut seps = Vec::new();
        let mut x = PAD;
        items.push((UiItem::Library, x, BTN));
        x += BTN + SEP;
        seps.push(x - SEP / 2.0);
        for t in TOOLS {
            items.push((UiItem::Tool(t), x, BTN));
            x += BTN + GAP;
        }
        x += SEP - GAP;
        seps.push(x - SEP / 2.0);
        for i in 0..4u8 {
            items.push((UiItem::Size(i), x, BTN));
            x += BTN + GAP;
        }
        let label_x = x + 2.0;
        x = label_x + LBL;
        x += SEP;
        seps.push(x - SEP / 2.0);
        for i in 0..PALETTE.len() as u8 {
            items.push((UiItem::Color(i), x, SW));
            x += SW;
        }
        items.push((UiItem::Custom, x, SW));
        x += SW;
        x += SEP;
        seps.push(x - SEP / 2.0);
        for it in [UiItem::Undo, UiItem::Redo, UiItem::Grid, UiItem::Help, UiItem::Settings] {
            items.push((it, x, BTN));
            x += BTN + GAP;
        }
        let total = x - GAP + PAD;
        let s = self.scale();
        let us = s.min((self.w as f32 - 16.0) / total).max(0.45);
        let pw = (total * us).round();
        let px = ((self.w as f32 - pw) / 2.0).round();
        let bar_h = (MENU_BAR_H * us).round();
        let py = (bar_h + 8.0 * us).round();
        let ph = ((BTN + 2.0 * PAD) * us).round();
        let by = (py + PAD * us).round();
        let bh = (BTN * us).round();
        let items = items
            .into_iter()
            .map(|(it, lx, lw)| {
                let x0 = (px + lx * us).round();
                let x1 = (px + (lx + lw) * us).round();
                (it, FRect::new(x0, by, x1 - x0, bh))
            })
            .collect();
        Layout {
            us,
            bar: FRect::new(0.0, 0.0, self.w as f32, bar_h),
            panel: FRect::new(px, py, pw, ph),
            items,
            seps: seps.into_iter().map(|s| (px + s * us).round()).collect(),
            label: FRect::new(px + label_x * us, by, LBL * us, bh),
        }
    }

    pub fn hit_ui(&self, x: i32, y: i32) -> Option<UiItem> {
        let lay = self.layout();
        if !lay.panel.contains(x, y) {
            return None;
        }
        lay.items.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i)
    }

    /// The "/" question card and the edit box inside it.
    pub fn ask_layout(&self) -> Option<(FRect, FRect)> {
        let a = self.ask.as_ref()?;
        let lay = self.layout();
        let us = lay.us;
        let w = (460.0 * us).min(self.w as f32 - 16.0).round();
        let edit_h = (3.0 * 20.0 * us + 12.0 * us).round();
        let h = (14.0 + 20.0 + 8.0 + 8.0 + 18.0 + 14.0) * us + edit_h;
        let s = self.sel_screen(a.rect);
        let top_min = lay.panel.y + lay.panel.h + 8.0;
        let x = (s.x0 as f32).clamp(8.0, (self.w as f32 - w - 8.0).max(8.0)).round();
        let mut y = s.y1 as f32 + 10.0 * us;
        if y + h > self.h as f32 - 8.0 {
            y = s.y0 as f32 - 10.0 * us - h;
        }
        let y = y.clamp(top_min, (self.h as f32 - h - 8.0).max(top_min)).round();
        let card = FRect::new(x, y, w, h.round());
        let input = FRect::new(x + 14.0 * us, y + 42.0 * us, w - 28.0 * us, edit_h);
        Some((card, input.inflate(-5.0 * us)))
    }

    /// Height of `s` word-wrapped to `width` px.
    pub fn text_wrap_height(&self, s: &str, width: i32, font: HFONT) -> i32 {
        let w: Vec<u16> = shown(s).encode_utf16().collect();
        let mut r = RECT { left: 0, top: 0, right: width.max(10), bottom: 0 };
        unsafe {
            SelectObject(self.memdc, font);
            DrawTextW(self.memdc, w.as_ptr(), w.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
        }
        r.bottom - r.top
    }

    /// Draw `s` word-wrapped inside `area`, scrolled up by `scroll` px.
    pub fn text_wrapped(&self, clip: IRect, area: FRect, scroll: f32, s: &str, color: u32, font: HFONT) {
        let w: Vec<u16> = shown(s).encode_utf16().collect();
        let c = area.to_irect().intersect(&clip);
        if c.is_empty() {
            return;
        }
        unsafe {
            let dc = self.memdc;
            SaveDC(dc);
            IntersectClipRect(dc, c.x0, c.y0, c.x1, c.y1);
            SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, colorref(color));
            let top = (area.y - scroll) as i32;
            let mut r = RECT {
                left: area.x as i32,
                top,
                right: (area.x + area.w) as i32,
                bottom: top + 1_000_000,
            };
            DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
            RestoreDC(dc, -1);
            GdiFlush();
        }
    }

    /// The answer card for a "/" question, next to its selection.
    pub fn card_layout(&self) -> Option<CardLayout> {
        let c = self.card.as_ref()?;
        let lay = self.layout();
        let us = lay.us;
        let w = (420.0 * us).min(self.w as f32 - 16.0).round();
        let pad = (16.0 * us).round();
        let tw = w - 2.0 * pad;
        let content_h = self.text_wrap_height(&c.reply, tw as i32, self.fonts.input) as f32;
        let header_h = (62.0 * us).round();
        let footer_h = if c.drawn > 0 { (28.0 * us).round() } else { 0.0 };
        let max_text = (self.h as f32 * 0.55).max(80.0 * us);
        let text_h = content_h.min(max_text).max(20.0 * us);
        let h = header_h + text_h + footer_h + pad;
        let s = self.sel_screen(c.anchor);
        let gap = 14.0 * us;
        let top_min = lay.panel.y + lay.panel.h + 8.0;
        let mut x = s.x1 as f32 + gap;
        if x + w > self.w as f32 - 8.0 {
            x = s.x0 as f32 - gap - w;
        }
        if x < 8.0 {
            x = self.w as f32 - w - 8.0;
        }
        let x = x.clamp(8.0, (self.w as f32 - w - 8.0).max(8.0)).round();
        let y = (s.y0 as f32).clamp(top_min, (self.h as f32 - h - 8.0).max(top_min)).round();
        let panel = FRect::new(x, y, w, h);
        let close = FRect::new((x + w - 12.0 * us - 28.0 * us).round(), (y + 10.0 * us).round(), (28.0 * us).round(), (26.0 * us).round());
        let copy_w = (self.text_size("Copy", self.fonts.normal).0 as f32 + 22.0 * us).round();
        let copy = FRect::new(close.x - 6.0 * us - copy_w, close.y, copy_w, close.h);
        let question = self.fit_text(&format!("You asked: {}", c.question.replace(['\r', '\n'], " ")), tw, self.fonts.normal);
        let footer = if c.drawn > 0 {
            format!("Also drew {} mark{} on the canvas \u{b7} Ctrl+Z removes {}", c.drawn, if c.drawn == 1 { "" } else { "s" }, if c.drawn == 1 { "it" } else { "them" })
        } else {
            String::new()
        };
        Some(CardLayout { us, panel, text: FRect::new(x + pad, y + header_h, tw, text_h), content_h, close, copy, question, footer })
    }

    fn draw_ask(&self, p: &mut Painter, us: f32, clip: IRect) {
        let Some((card, edit)) = self.ask_layout() else { return };
        if card.inflate(16.0 * us).to_irect().intersect(&clip).is_empty() {
            return;
        }
        p.shadow(card, 10.0 * us, 14.0 * us, 0.45);
        p.rrect(card, 10.0 * us, PANEL, 1.0);
        p.rrect_stroke(card.inflate(-0.5), 10.0 * us, 1.0, BORDER, 0.9);
        let label = format!("Ask {} about this selection", self.ai_label());
        self.text(clip, (card.x + 14.0 * us) as i32, (card.y + 14.0 * us) as i32, &label, TEXT, self.fonts.bold);
        let input = edit.inflate(5.0 * us);
        p.rrect(input, 7.0 * us, crate::app::INPUT_BG, 1.0);
        p.rrect_stroke(input.inflate(-0.5), 7.0 * us, 1.5 * us, ACCENT, 0.9);
        self.text(clip, (card.x + 14.0 * us) as i32, (input.y + input.h + 8.0 * us) as i32, ASK_HINT, TEXT_DIM, self.fonts.normal);
    }

    fn draw_card(&self, p: &mut Painter, clip: IRect) {
        let Some(l) = self.card_layout() else { return };
        let Some(c) = self.card.as_ref() else { return };
        let us = l.us;
        let r = l.panel;
        if r.inflate(16.0 * us).to_irect().intersect(&clip).is_empty() {
            return;
        }
        p.shadow(r, 10.0 * us, 14.0 * us, 0.45);
        p.rrect(r, 10.0 * us, PANEL, 1.0);
        p.rrect_stroke(r.inflate(-0.5), 10.0 * us, 1.0, BORDER, 0.9);
        let pad = 16.0 * us;
        self.text(clip, (r.x + pad) as i32, (r.y + 13.0 * us) as i32, self.ai_label(), 0x8FB0FF, self.fonts.bold);
        self.text(clip, (r.x + pad) as i32, (r.y + 36.0 * us) as i32, &l.question, TEXT_DIM, self.fonts.normal);
        for (b, t) in [(l.copy, "Copy"), (l.close, "\u{2715}")] {
            p.rrect(b, 6.0 * us, 0x34373E, 1.0);
            let (tw, th) = self.text_size(t, self.fonts.normal);
            self.text(clip, (b.cx() - tw as f32 / 2.0) as i32, (b.cy() - th as f32 / 2.0) as i32, t, TEXT, self.fonts.normal);
        }
        self.text_wrapped(clip, l.text, c.scroll, &c.reply, TEXT, self.fonts.input);
        if l.content_h > l.text.h + 1.0 {
            // scrollbar
            let track = FRect::new(r.x + r.w - 6.0 * us, l.text.y, 3.0 * us, l.text.h);
            let th = (l.text.h * l.text.h / l.content_h).max(16.0 * us);
            let ty = track.y + (track.h - th) * (c.scroll / (l.content_h - l.text.h)).clamp(0.0, 1.0);
            p.rrect(FRect::new(track.x, ty, track.w, th), track.w / 2.0, 0x5A5F68, 1.0);
        }
        if !l.footer.is_empty() {
            let fy = l.text.y + l.text.h + 8.0 * us;
            self.text(clip, (r.x + pad) as i32, fy as i32, &l.footer, ANSWER, self.fonts.normal);
        }
    }

    pub fn over_ui(&self, x: i32, y: i32) -> bool {
        let lay = self.layout();
        self.lib_open
            || lay.bar.contains(x, y)
            || self.menu_hit(x, y).is_some()
            || lay.panel.contains(x, y)
            || self.zoom_rect().contains(x, y)
            || self.ask_layout().is_some_and(|(c, _)| c.contains(x, y))
            || self.card_layout().is_some_and(|l| l.panel.contains(x, y))
            || self.update_pill().is_some_and(|(r, _)| r.contains(x, y))
            || (self.popup && self.popup_rects().0.contains(x, y))
            || (self.help && self.help_rect(&lay).contains(x, y))
    }

    /// Small "Update to vX" button at the top right, when a newer release exists.
    pub fn update_pill(&self) -> Option<(FRect, String)> {
        let text = match &self.update {
            UpdateState::Available(r) => format!("\u{2191}  Update to v{}", r.version),
            UpdateState::Downloading => "Updating\u{2026}".to_string(),
            _ => return None,
        };
        // At the right end of the menu bar.
        let lay = self.layout();
        let us = lay.us;
        let tw = self.text_size(&text, self.fonts.bold).0;
        let w = (tw as f32 + 28.0 * us).round();
        let h = (lay.bar.h - 8.0 * us).round();
        let x = (self.w as f32 - 8.0 * us - w).round();
        let y = (lay.bar.y + 4.0 * us).round();
        Some((FRect::new(x, y, w, h), text))
    }

    fn fit_text(&self, s: &str, maxw: f32, font: HFONT) -> String {
        let mut s = s.to_string();
        let mut tw = self.text_size(&s, font).0 as f32;
        for _ in 0..8 {
            if tw <= maxw || s.chars().count() <= 2 {
                break;
            }
            let n = s.chars().count();
            let keep = ((n as f32 * maxw / tw) as usize).saturating_sub(2).max(1);
            s = s.chars().take(keep).collect::<String>() + "\u{2026}";
            tw = self.text_size(&s, font).0 as f32;
        }
        s
    }

    /// Layout of the Settings screen (computed on demand; also used for hit testing).
    pub fn settings_layout(&self) -> SLayout {
        let lay = self.layout();
        let us = lay.us;
        let w = (620.0 * us).min(self.w as f32 - 24.0).round();
        let pad = 28.0 * us;
        let (x0, x1) = (pad, w - pad);
        let mut items: Vec<SItem> = Vec::new();
        let mut hits: Vec<(SAction, FRect)> = Vec::new();
        let bh = (30.0 * us).round();
        let button = |items: &mut Vec<SItem>, hits: &mut Vec<(SAction, FRect)>, right: f32, cy: f32, act: SAction, text: &str, primary: bool| -> f32 {
            let tw = self.text_size(text, self.fonts.normal).0 as f32;
            let bw = (tw + 28.0 * us).round();
            let r = FRect::new((right - bw).round(), (cy - bh / 2.0).round(), bw, bh);
            items.push(SItem::Button { act, rect: r, text: text.to_string(), primary });
            hits.push((act, r));
            r.x - 8.0 * us
        };
        let mut y = 22.0 * us;
        items.push(SItem::Text { x: x0, y, text: "Settings".into(), font: 2, color: TEXT });
        let close = FRect::new(w - 50.0 * us, 14.0 * us, 34.0 * us, 34.0 * us);
        items.push(SItem::Button { act: SAction::Close, rect: close, text: "\u{2715}".into(), primary: false });
        hits.push((SAction::Close, close));
        y += 52.0 * us;

        // ---- AI
        use crate::settings::Provider;
        let claude = self.provider == Provider::Claude;
        items.push(SItem::Text { x: x0, y, text: "AI  \u{b7}  = evaluates a selection, / asks a question about it".into(), font: 1, color: 0x8FB0FF });
        y += 34.0 * us;
        {
            // Which AI answers: a two-button switch.
            let cy = y + 13.0 * us;
            let right = button(&mut items, &mut hits, x1, cy, SAction::SetProvider(Provider::OpenAI), "ChatGPT", !claude);
            button(&mut items, &mut hits, right + 4.0 * us, cy, SAction::SetProvider(Provider::Claude), "Claude", claude);
            items.push(SItem::Text { x: x0, y: y + 4.0 * us, text: "Answer with".into(), font: 1, color: TEXT });
            y += 46.0 * us;
        }
        let row = |items: &mut Vec<SItem>, hits: &mut Vec<(SAction, FRect)>, y: f32, label: &str, status: &str, buttons: &[(SAction, &str, bool)]| {
            let cy = y + 20.0 * us;
            let mut right = x1;
            for &(act, text, primary) in buttons.iter().rev() {
                right = button(items, hits, right, cy, act, text, primary);
            }
            items.push(SItem::Text { x: x0, y, text: label.to_string(), font: 1, color: TEXT });
            let st = self.fit_text(status, right - x0 - 8.0 * us, self.fonts.normal);
            items.push(SItem::Text { x: x0, y: y + 21.0 * us, text: st, font: 0, color: TEXT_DIM });
        };
        let plan = |c: &crate::ai::CliStatus| {
            let p = if c.plan.is_empty() { c.method.clone() } else { c.plan.clone() };
            let mut ch = p.chars();
            ch.next().map(|f| f.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default()
        };
        let (cli, checking, enabled) = if claude {
            (&self.claude, self.claude_checking, self.use_claude_code)
        } else {
            (&self.codex, self.codex_checking, self.use_codex)
        };
        let (tool, plan_name, sign_in) = if claude {
            ("Claude Code", "Claude Pro/Max", "Sign in with Claude")
        } else {
            ("the Codex CLI", "ChatGPT", "Sign in with ChatGPT")
        };
        let (cstatus, cbtn): (String, Vec<(SAction, &str, bool)>) = match cli {
            _ if checking => ("Checking\u{2026}".into(), vec![]),
            None => ("Checking\u{2026}".into(), vec![]),
            Some(c) if !c.installed => (
                format!("Uses your {plan_name} plan through {tool} (not installed)."),
                vec![(SAction::CliGet, if claude { "Get Claude Code" } else { "Get Codex" }, false)],
            ),
            Some(c) if !c.logged_in => {
                let who = if claude { "Claude Code" } else { "The Codex CLI" };
                (format!("{who} is installed but not signed in."), vec![(SAction::CliSignIn, sign_in, true)])
            }
            Some(c) if !enabled => (format!("Signed in ({}) \u{b7} turned off in BetterPaint", plan(c)), vec![(SAction::CliToggle, "Turn on", false)]),
            Some(c) => {
                let who = if c.email.is_empty() { String::new() } else { format!(" \u{b7} {}", c.email) };
                let p = plan(c);
                let p = if p.is_empty() { String::new() } else { format!(" \u{b7} {p}") };
                (format!("Signed in{p}{who}"), vec![(SAction::CliToggle, "Turn off", false)])
            }
        };
        row(&mut items, &mut hits, y, if claude { "Claude subscription" } else { "ChatGPT subscription" }, &cstatus, &cbtn);
        y += 60.0 * us;
        let key = if claude { &self.api_key } else { &self.openai_key };
        let (kstatus, kbtn): (String, Vec<(SAction, &str, bool)>) = if self.key_busy {
            ("Checking the key\u{2026}".into(), vec![])
        } else if let Some(k) = key {
            (format!("{} \u{b7} used for answers", crate::ai::mask_key(k)), vec![(SAction::PasteKey, "Replace", false), (SAction::RemoveKey, "Remove", false)])
        } else {
            let site = if claude { "console.anthropic.com" } else { "platform.openai.com" };
            (format!("Optional: copy a key from {site}, then paste it here."), vec![(SAction::PasteKey, "Paste API key", false)])
        };
        row(&mut items, &mut hits, y, if claude { "Anthropic API key" } else { "OpenAI API key" }, &kstatus, &kbtn);
        y += 58.0 * us;
        let note = self.fit_text(
            "Uses the API key if one is saved, otherwise your subscription. Keys are stored encrypted.",
            x1 - x0,
            self.fonts.normal,
        );
        items.push(SItem::Text { x: x0, y, text: note, font: 0, color: 0x6B7078 });
        y += 34.0 * us;
        items.push(SItem::Line { x0, x1, y });
        y += 18.0 * us;

        // ---- General
        items.push(SItem::Text { x: x0, y, text: "General".into(), font: 1, color: 0x8FB0FF });
        y += 32.0 * us;
        let folder = crate::platform::boards_dir();
        let folder_s = folder.to_string_lossy().into_owned();
        row(&mut items, &mut hits, y - 4.0 * us, "Boards folder", &format!("New boards are saved in {folder_s}"), &[(SAction::OpenBoardsFolder, "Open folder", false)]);
        y += 54.0 * us;
        for (act, label, on) in [
            (SAction::ToggleAutosave, "Save changes to saved boards automatically", self.autosave),
            (SAction::ToggleGrid, "Show the grid", self.grid),
            (SAction::ToggleAutoUpdate, "Check for updates automatically", self.auto_update),
        ] {
            let sw = FRect::new((x1 - 40.0 * us).round(), (y + 1.0 * us).round(), (40.0 * us).round(), (22.0 * us).round());
            let label = self.fit_text(label, sw.x - x0 - 12.0 * us, self.fonts.normal);
            items.push(SItem::Text { x: x0, y: y + 2.0 * us, text: label, font: 0, color: TEXT });
            items.push(SItem::Toggle { act, rect: sw, on });
            hits.push((act, FRect::new(x0, y - 6.0 * us, x1 - x0, 36.0 * us)));
            y += 38.0 * us;
        }
        y += 4.0 * us;
        items.push(SItem::Line { x0, x1, y });
        y += 18.0 * us;

        // ---- About / updates
        items.push(SItem::Text { x: x0, y, text: "About".into(), font: 1, color: 0x8FB0FF });
        y += 32.0 * us;
        let ver = format!("BetterPaint {}", crate::update::current_version());
        let (ustatus, ubtn): (String, Vec<(SAction, &str, bool)>) = match &self.update {
            UpdateState::Idle => ("A better Paint for solving math problems.".into(), vec![(SAction::CheckUpdate, "Check for updates", false)]),
            UpdateState::Checking => ("Checking for updates\u{2026}".into(), vec![]),
            UpdateState::UpToDate => ("You have the latest version.".into(), vec![(SAction::CheckUpdate, "Check again", false)]),
            UpdateState::Available(r) => (
                format!("Version {} is available.", r.version),
                vec![(SAction::OpenRelease, "What's new", false), (SAction::InstallUpdate, "Update now", true)],
            ),
            UpdateState::Downloading => ("Downloading the update\u{2026}".into(), vec![]),
            UpdateState::Failed(e) => (e.clone(), vec![(SAction::CheckUpdate, "Try again", false)]),
        };
        let mut ub = ubtn;
        if !matches!(self.update, UpdateState::Available(_)) {
            ub.push((SAction::OpenGithub, "GitHub", false));
        }
        row(&mut items, &mut hits, y, &ver, &ustatus, &ub);
        y += 50.0 * us + pad * 0.6;

        let h = y.round();
        let px = ((self.w as f32 - w) / 2.0).round();
        let py = ((self.h as f32 - h) / 2.0).max(lay.panel.y + lay.panel.h + 8.0).round();
        let off = |r: FRect| FRect::new(r.x + px, r.y + py, r.w, r.h);
        for it in items.iter_mut() {
            match it {
                SItem::Text { x, y, .. } => {
                    *x += px;
                    *y += py;
                }
                SItem::Button { rect, .. } | SItem::Toggle { rect, .. } => *rect = off(*rect),
                SItem::Line { x0, x1, y } => {
                    *x0 += px;
                    *x1 += px;
                    *y += py;
                }
            }
        }
        for (_, r) in hits.iter_mut() {
            *r = off(*r);
        }
        SLayout { panel: FRect::new(px, py, w, h), items, hits }
    }

    pub fn settings_hit(&self, x: i32, y: i32) -> Option<SAction> {
        self.settings_layout().hits.iter().find(|(_, r)| r.contains(x, y)).map(|(a, _)| *a)
    }

    fn draw_settings(&self, p: &mut Painter, us: f32, clip: IRect) {
        let sl = self.settings_layout();
        p.fill_rect(IRect::new(0, 0, self.w, self.h), 0x000000, 110);
        let r = sl.panel;
        p.shadow(r, 12.0 * us, 18.0 * us, 0.5);
        p.rrect(r, 12.0 * us, PANEL, 1.0);
        p.rrect_stroke(r.inflate(-0.5), 12.0 * us, 1.0, BORDER, 0.9);
        for it in &sl.items {
            match it {
                SItem::Text { x, y, text, font, color } => {
                    let f = match font {
                        1 => self.fonts.bold,
                        2 => self.fonts.big,
                        _ => self.fonts.normal,
                    };
                    self.text(clip, *x as i32, *y as i32, text, *color, f);
                }
                SItem::Button { act, rect, text, primary } => {
                    let hover = self.settings_hover == Some(*act);
                    let bg = match (primary, hover) {
                        (true, false) => ACCENT,
                        (true, true) => 0x5A82FF,
                        (false, false) => 0x34373E,
                        (false, true) => 0x41454D,
                    };
                    if *act == SAction::Close && !hover {
                        // plain icon button
                    } else {
                        p.rrect(*rect, 7.0 * us, bg, 1.0);
                    }
                    let (tw, th) = self.text_size(text, self.fonts.normal);
                    let color = if *primary { 0xFFFFFF } else { TEXT };
                    self.text(clip, (rect.cx() - tw as f32 / 2.0) as i32, (rect.cy() - th as f32 / 2.0) as i32, text, color, self.fonts.normal);
                }
                SItem::Toggle { act, rect, on } => {
                    let hover = self.settings_hover == Some(*act);
                    let track = if *on { ACCENT } else if hover { 0x55595F } else { 0x45484F };
                    p.rrect(*rect, rect.h / 2.0, track, 1.0);
                    let kr = rect.h / 2.0 - 3.0 * us;
                    let kx = if *on { rect.x + rect.w - rect.h / 2.0 } else { rect.x + rect.h / 2.0 };
                    p.circle(kx, rect.cy(), kr, 0xFFFFFF, 1.0);
                }
                SItem::Line { x0, x1, y } => {
                    p.fill_rect(IRect::new(*x0 as i32, *y as i32, *x1 as i32, *y as i32 + 1), BORDER, 255);
                }
            }
        }
    }

    fn settings_hash(&self) -> u64 {
        let cli = |s: &Option<crate::ai::CliStatus>| s.as_ref().map(|c| (c.installed, c.logged_in, c.plan.clone(), c.email.clone(), c.method.clone()));
        let c = (cli(&self.claude), cli(&self.codex), self.codex_checking, self.use_codex, self.provider);
        let u = match &self.update {
            UpdateState::Idle => "idle".to_string(),
            UpdateState::Checking => "checking".to_string(),
            UpdateState::UpToDate => "latest".to_string(),
            UpdateState::Available(r) => format!("avail {}", r.version),
            UpdateState::Downloading => "dl".to_string(),
            UpdateState::Failed(e) => format!("fail {e}"),
        };
        hsh((
            (self.settings_hover, c, self.claude_checking, self.use_claude_code),
            (self.api_key.as_deref().map(crate::ai::mask_key), self.openai_key.as_deref().map(crate::ai::mask_key), self.key_busy),
            (self.autosave, self.grid, self.auto_update, u),
            (self.w, self.h, self.fonts.us.to_bits()),
        ))
    }

    // ------------------------------------------------------------------ menus

    /// The rows of menu `i`, reflecting what can be done right now.
    pub fn menu_items(&self, i: usize) -> Vec<MenuItem> {
        use MenuCmd::*;
        let has_sel = self.sel.is_some() || self.floating.is_some();
        let n = MenuItem::new;
        match i {
            0 => {
                let recent: Vec<MenuItem> = self
                    .library
                    .sorted()
                    .into_iter()
                    .take(10)
                    .enumerate()
                    .map(|(k, e)| n(&crate::board::name_of(&e.path), "", Recent(k), e.path.is_file()).check(self.is_current_board(&e.path)))
                    .collect();
                let mut open_recent = n("Open Recent", "", Recent(usize::MAX), !recent.is_empty());
                open_recent.sub = recent;
                let exit = if cfg!(target_os = "macos") { n("Quit BetterPaint", "Ctrl+Q", Exit, true) } else { n("Exit", "Alt+F4", Exit, true) };
                vec![
                    n("New Board", "Ctrl+N", NewBoard, true),
                    n("Open\u{2026}", "Ctrl+O", Open, true),
                    open_recent,
                    n("Library", "Ctrl+L", Library, true),
                    MenuItem::sep(),
                    n("Save", "Ctrl+S", Save, true),
                    n("Save As\u{2026}", "Ctrl+Shift+S", SaveAs, true),
                    n("Export as PNG\u{2026}", "Ctrl+E", Export, self.has_content()),
                    n(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" }, "", ShowInFolder, self.file_path.is_some()),
                    MenuItem::sep(),
                    n("Settings\u{2026}", "Ctrl+,", Settings, true),
                    MenuItem::sep(),
                    exit,
                ]
            }
            1 => vec![
                n("Undo", "Ctrl+Z", Undo, self.can_undo()),
                n("Redo", "Ctrl+Y", Redo, self.can_redo()),
                MenuItem::sep(),
                n("Cut", "Ctrl+X", Cut, has_sel),
                n("Copy", "Ctrl+C", Copy, has_sel),
                n("Copy with Transparency", "Ctrl+Shift+C", CopyTransparent, has_sel),
                n("Paste", "Ctrl+V", Paste, true),
                n("Delete", "Del", Delete, has_sel),
                MenuItem::sep(),
                n("Select All", "Ctrl+A", SelectAll, self.has_content()),
                n("Deselect", "Ctrl+D", Deselect, has_sel),
                MenuItem::sep(),
                n("Free Transform", "Ctrl+T", FreeTransform, has_sel && self.transform.is_none()),
                {
                    let mut t = n("Transform", "", FreeTransform, has_sel);
                    t.sub = self.transform_ops();
                    t
                },
            ],
            2 => vec![
                n("Zoom In", "Ctrl++", ZoomIn, true),
                n("Zoom Out", "Ctrl+-", ZoomOut, true),
                n("Actual Size (100%)", "Ctrl+0", ActualSize, true),
                n("Fit Everything", "F", FitAll, true),
                n("Back to the Start", "Home", ResetView, true),
                MenuItem::sep(),
                n("Grid", "G", ToggleGrid, true).check(self.grid),
            ],
            3 => {
                let claude = self.provider == crate::settings::Provider::Claude;
                vec![
                    n("Evaluate Selection", "=", Evaluate, has_sel),
                    n("Ask About Selection\u{2026}", "/", Ask, has_sel),
                    MenuItem::sep(),
                    n("Answer with Claude", "", UseClaude, true).check(claude),
                    n("Answer with ChatGPT", "", UseChatGPT, true).check(!claude),
                    MenuItem::sep(),
                    n("Sign-in and API Keys\u{2026}", "", AiAccounts, true),
                ]
            }
            _ => vec![
                n("Keyboard Shortcuts", "F1", Shortcuts, true),
                MenuItem::sep(),
                n("Check for Updates\u{2026}", "", CheckUpdates, true),
                n("What's New", "", WhatsNew, true),
                n("BetterPaint on GitHub", "", Github, true),
                MenuItem::sep(),
                n("About BetterPaint", "", About, true),
            ],
        }
    }

    /// Flip and turn rows (Edit > Transform and the right-click menu).
    fn transform_ops(&self) -> Vec<MenuItem> {
        use MenuCmd::*;
        let n = MenuItem::new;
        vec![
            n("Flip Horizontal", "", FlipH, true),
            n("Flip Vertical", "", FlipV, true),
            MenuItem::sep(),
            n("Rotate 180\u{b0}", "", Rotate180, true),
            n("Rotate 90\u{b0} Clockwise", "", Rotate90, true),
            n("Rotate 90\u{b0} Counter-clockwise", "", Rotate90Back, true),
        ]
    }

    /// The right-click menu while transforming.
    pub fn ctx_items(&self) -> Vec<MenuItem> {
        use MenuCmd::*;
        let n = MenuItem::new;
        let changed = self.transform.as_ref().is_some_and(|t| t.t != crate::transform::Xform::identity(t.orig.x0, t.orig.y0, t.orig.w(), t.orig.h()));
        let mut v = self.transform_ops();
        v.extend([
            MenuItem::sep(),
            n("Reset", "", ResetTransform, changed),
            MenuItem::sep(),
            n("Apply", "Enter", ApplyTransform, true),
            n("Cancel", "Esc", CancelTransform, true),
        ]);
        v
    }

    pub fn menu_layout(&self) -> MenuLayout {
        let lay = self.layout();
        let us = lay.us;
        let bar = lay.bar;
        let mut titles = Vec::with_capacity(MENUS.len());
        let mut x = (6.0 * us).round();
        for (t, _) in MENUS {
            let w = (self.text_size(t, self.fonts.normal).0 as f32 + 20.0 * us).round();
            titles.push(FRect::new(x, (bar.y + 3.0 * us).round(), w, (bar.h - 6.0 * us).round()));
            x += w;
        }
        let row_h = (27.0 * us).round();
        let sep_h = (9.0 * us).round();
        let pad = (5.0 * us).round();
        // A panel of rows at (x, y); returns (panel, rows).
        let panel = |items: &[MenuItem], x: f32, y: f32, flip_from: Option<f32>| -> (FRect, Vec<FRect>) {
            let mut wmax = 0f32;
            for it in items.iter().filter(|i| !i.is_sep()) {
                let lw = self.text_size(&it.label, self.fonts.normal).0 as f32;
                let kw = if it.keys.is_empty() { 0.0 } else { self.text_size(it.keys, self.fonts.normal).0 as f32 + 28.0 * us };
                wmax = wmax.max(lw + kw);
            }
            let w = (wmax + 70.0 * us).max(200.0 * us).round();
            let h: f32 = items.iter().map(|i| if i.is_sep() { sep_h } else { row_h }).sum::<f32>() + 2.0 * pad;
            let mut px = x;
            if px + w > self.w as f32 - 4.0 {
                px = match flip_from {
                    Some(left) => left - w + 4.0 * us,
                    None => self.w as f32 - 4.0 - w,
                };
            }
            let px = px.max(4.0).round();
            let py = y.min(self.h as f32 - h - 4.0).max(bar.h).round();
            let mut rows = Vec::with_capacity(items.len());
            let mut ry = py + pad;
            for it in items {
                let rh = if it.is_sep() { sep_h } else { row_h };
                rows.push(FRect::new(px + pad, ry, w - 2.0 * pad, rh));
                ry += rh;
            }
            (FRect::new(px, py, w, h), rows)
        };
        let mut l = MenuLayout {
            us,
            bar,
            titles,
            items: Vec::new(),
            drop: None,
            rows: Vec::new(),
            sub_items: Vec::new(),
            sub: None,
            sub_rows: Vec::new(),
            ctx_items: Vec::new(),
            ctx: None,
            ctx_rows: Vec::new(),
        };
        if let Some((cx, cy)) = self.ctx_menu {
            l.ctx_items = self.ctx_items();
            let (p, rows) = panel(&l.ctx_items, cx + 2.0, cy + 2.0, Some(cx));
            l.ctx = Some(p);
            l.ctx_rows = rows;
        }
        if let Some(m) = self.menu_open {
            let t = l.titles[m];
            l.items = self.menu_items(m);
            let (d, rows) = panel(&l.items, t.x, bar.h + 1.0, None);
            if let Some(si) = self.menu_sub.filter(|&i| l.items.get(i).is_some_and(|it| !it.sub.is_empty() && it.enabled)) {
                l.sub_items = l.items[si].sub.clone();
                let (sp, srows) = panel(&l.sub_items, d.x + d.w - 4.0 * us, rows[si].y - pad, Some(d.x));
                l.sub = Some(sp);
                l.sub_rows = srows;
            }
            l.drop = Some(d);
            l.rows = rows;
        }
        l
    }

    pub fn menu_hit(&self, x: i32, y: i32) -> Option<MenuHit> {
        if self.settings_open {
            return None;
        }
        let l = self.menu_layout();
        if let Some(cp) = l.ctx {
            if cp.contains(x, y) {
                return Some(match l.ctx_rows.iter().position(|r| r.contains(x, y)) {
                    Some(i) if l.ctx_items[i].actionable() => MenuHit::CtxItem(i),
                    _ => MenuHit::Panel,
                });
            }
        }
        if let Some(sp) = l.sub {
            if sp.contains(x, y) {
                return Some(match l.sub_rows.iter().position(|r| r.contains(x, y)) {
                    Some(i) if l.sub_items[i].actionable() => MenuHit::SubItem(i),
                    _ => MenuHit::Panel,
                });
            }
        }
        if let Some(d) = l.drop {
            if d.contains(x, y) {
                return Some(match l.rows.iter().position(|r| r.contains(x, y)) {
                    Some(i) if !l.items[i].is_sep() => MenuHit::Item(i),
                    _ => MenuHit::Panel,
                });
            }
        }
        if let Some(i) = l.titles.iter().position(|r| r.contains(x, y)) {
            return Some(MenuHit::Title(i));
        }
        l.bar.contains(x, y).then_some(MenuHit::Bar)
    }

    fn menu_bar_hash(&self) -> u64 {
        let name = self.doc_name();
        let dirty = self.is_dirty() && (self.has_content() || self.file_path.is_some());
        hsh(("bar", self.menu_open, self.menu_hot, name, dirty, self.w, self.fonts.us.to_bits()))
    }

    fn menus_hash(&self, l: &MenuLayout) -> u64 {
        hsh((
            ("menus", self.menu_open, self.menu_sub, self.menu_hot, &l.items, l.drop.map(|d| d.to_irect()), l.sub.map(|d| d.to_irect())),
            (&l.ctx_items, l.ctx.map(|d| d.to_irect())),
        ))
    }

    fn draw_menu_bar(&self, p: &mut Painter, clip: IRect, l: &MenuLayout) {
        let us = l.us;
        let bar = l.bar.to_irect();
        if bar.intersect(&clip).is_empty() {
            return;
        }
        p.fill_rect(bar, 0x202125, 255);
        p.fill_rect(IRect::new(bar.x0, bar.y1 - 1, bar.x1, bar.y1), BORDER, 255);
        for (i, r) in l.titles.iter().enumerate() {
            let open = self.menu_open == Some(i);
            if open || self.menu_hot == Some(MenuHit::Title(i)) {
                p.rrect(*r, 5.0 * us, if open { 0x41454D } else { HOVER }, 1.0);
            }
            let t = MENUS[i].0;
            let (tw, th) = self.text_size(t, self.fonts.normal);
            self.text(clip, (r.cx() - tw as f32 / 2.0) as i32, (r.cy() - th as f32 / 2.0) as i32, t, TEXT, self.fonts.normal);
        }
        // The board's name in the middle, with a dot while it has unsaved changes.
        let dirty = self.is_dirty() && (self.has_content() || self.file_path.is_some());
        let name = if dirty { format!("{}  \u{2022}", self.doc_name()) } else { self.doc_name() };
        let left = l.titles.last().map_or(0.0, |r| r.x + r.w) + 16.0 * us;
        let right = self.update_pill().map_or(self.w as f32, |(r, _)| r.x) - 16.0 * us;
        let room = (right - left).min(self.w as f32 - 2.0 * left.max(self.w as f32 - right));
        if room > 60.0 * us {
            let n = self.fit_text(&name, room, self.fonts.normal);
            let (tw, th) = self.text_size(&n, self.fonts.normal);
            let x = (self.w as f32 - tw as f32) / 2.0;
            self.text(clip, x as i32, (l.bar.cy() - th as f32 / 2.0) as i32, &n, TEXT_DIM, self.fonts.normal);
        }
    }

    fn draw_menu_panel(&self, p: &mut Painter, clip: IRect, panel: FRect, items: &[MenuItem], rows: &[FRect], hot: impl Fn(usize) -> bool, open_sub: Option<usize>) {
        let us = self.fonts.us;
        p.shadow(panel, 8.0 * us, 14.0 * us, 0.45);
        p.rrect(panel, 8.0 * us, PANEL, 1.0);
        p.rrect_stroke(panel.inflate(-0.5), 8.0 * us, 1.0, BORDER, 0.9);
        for (i, (it, r)) in items.iter().zip(rows).enumerate() {
            if it.is_sep() {
                let y = r.cy().round() as i32;
                p.fill_rect(IRect::new((r.x + 8.0 * us) as i32, y, (r.x + r.w - 8.0 * us) as i32, y + 1), BORDER, 255);
                continue;
            }
            let lit = it.enabled && (hot(i) || open_sub == Some(i));
            if lit {
                p.rrect(*r, 5.0 * us, ACCENT, 1.0);
            }
            let color = if !it.enabled { 0x5A5F68 } else if lit { 0xFFFFFF } else { TEXT };
            let (_, th) = self.text_size(&it.label, self.fonts.normal);
            let ty = (r.cy() - th as f32 / 2.0) as i32;
            if it.checked {
                let (cx, cy) = (r.x + 14.0 * us, r.cy());
                p.polyline(&[(cx - 4.5 * us, cy), (cx - 1.5 * us, cy + 3.0 * us), (cx + 4.5 * us, cy - 3.5 * us)], 1.6 * us, color, 1.0);
            }
            self.text(clip, (r.x + 28.0 * us) as i32, ty, &it.label, color, self.fonts.normal);
            if !it.sub.is_empty() {
                let (cx, cy) = (r.x + r.w - 14.0 * us, r.cy());
                p.polyline(&[(cx - 2.5 * us, cy - 4.5 * us), (cx + 2.0 * us, cy), (cx - 2.5 * us, cy + 4.5 * us)], 1.5 * us, color, 1.0);
            } else if !it.keys.is_empty() {
                let kw = self.text_size(it.keys, self.fonts.normal).0;
                let kc = if lit { 0xFFFFFF } else if it.enabled { TEXT_DIM } else { 0x4A4E56 };
                self.text(clip, (r.x + r.w - 12.0 * us) as i32 - kw, ty, it.keys, kc, self.fonts.normal);
            }
        }
    }

    fn draw_menus(&self, p: &mut Painter, clip: IRect, l: &MenuLayout) {
        if let Some(d) = l.drop {
            let hot = |i: usize| self.menu_hot == Some(MenuHit::Item(i));
            self.draw_menu_panel(p, clip, d, &l.items, &l.rows, hot, if l.sub.is_some() { self.menu_sub } else { None });
        }
        if let Some(sp) = l.sub {
            let hot = |i: usize| self.menu_hot == Some(MenuHit::SubItem(i));
            self.draw_menu_panel(p, clip, sp, &l.sub_items, &l.sub_rows, hot, None);
        }
        if let Some(cp) = l.ctx {
            let hot = |i: usize| self.menu_hot == Some(MenuHit::CtxItem(i));
            self.draw_menu_panel(p, clip, cp, &l.ctx_items, &l.ctx_rows, hot, None);
        }
    }

    // ------------------------------------------------------------------ library

    /// Layout of the Library screen. The card under the mouse also gets its action buttons.
    pub fn lib_layout(&self) -> LibLayout {
        let us = self.fonts.us.max(0.5);
        // Below the menu bar.
        let t0 = self.layout().bar.h;
        let header_h = t0 + (76.0 * us).round();
        let pad = (32.0 * us).round();
        let gap = (20.0 * us).round();
        let mut buttons: Vec<(LibAct, FRect, &'static str, bool)> = Vec::new();
        let bh = (32.0 * us).round();
        let by = (t0 + (header_h - t0 - bh) / 2.0).round();
        let close = FRect::new((self.w as f32 - pad - bh).round(), by, bh, bh);
        buttons.push((LibAct::Close, close, "\u{2715}", false));
        let mut right = close.x - 12.0 * us;
        for (act, text, primary) in [(LibAct::NewBoard, "New board", true), (LibAct::OpenFile, "Open file\u{2026}", false)] {
            let tw = self.text_size(text, self.fonts.normal).0 as f32;
            let bw = (tw + 30.0 * us).round();
            let r = FRect::new((right - bw).round(), by, bw, bh);
            buttons.push((act, r, text, primary));
            right = r.x - 8.0 * us;
        }

        let avail = (self.w as f32 - 2.0 * pad).max(100.0);
        let min_w = 230.0 * us;
        let cols = (((avail + gap) / (min_w + gap)).floor() as usize).max(1);
        let cw = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).min(340.0 * us).floor();
        let ph = (cw * 0.625).round(); // previews are 480 x 300
        let name_h = (56.0 * us).round();
        let ch = ph + name_h;
        let total_w = cw * cols as f32 + gap * (cols as f32 - 1.0);
        let x0 = ((self.w as f32 - total_w) / 2.0).round();
        let top = header_h + (14.0 * us).round();
        let rows = self.lib_items.len().div_ceil(cols);
        let content_h = if rows == 0 { 0.0 } else { rows as f32 * (ch + gap) - gap + 28.0 * us };
        let max_scroll = (content_h - (self.h as f32 - top)).max(0.0);
        let scroll = self.lib_scroll.clamp(0.0, max_scroll);
        let mut cards = Vec::with_capacity(self.lib_items.len());
        for i in 0..self.lib_items.len() {
            let (c, r) = (i % cols, i / cols);
            let x = x0 + c as f32 * (cw + gap);
            let y = (top + r as f32 * (ch + gap) - scroll).round();
            let card = FRect::new(x.round(), y, cw, ch);
            cards.push((i, card, FRect::new(card.x, card.y, cw, ph), FRect::new(card.x, card.y + ph, cw, name_h)));
        }

        // Action buttons on the card under the mouse.
        let (mx, my) = self.mouse;
        if my as f32 >= header_h && self.rename.is_none() {
            if let Some(&(i, _, prev, _)) = cards.iter().find(|(_, c, _, _)| c.contains(mx, my)) {
                let acts: &[(LibAct, &'static str)] = if self.lib_items[i].exists {
                    &[(LibAct::Rename(i), "Rename"), (LibAct::Folder(i), "Folder"), (LibAct::Remove(i), "Delete")]
                } else {
                    &[(LibAct::Remove(i), "Remove")]
                };
                let sh = (26.0 * us).round();
                let mut right = prev.x + prev.w - 10.0 * us;
                for &(act, text) in acts.iter().rev() {
                    let tw = self.text_size(text, self.fonts.normal).0 as f32;
                    let bw = (tw + 18.0 * us).round();
                    let r = FRect::new((right - bw).round(), (prev.y + 10.0 * us).round(), bw, sh);
                    buttons.push((act, r, text, false));
                    right = r.x - 6.0 * us;
                }
            }
        }
        LibLayout { us, header_h, cards, buttons, max_scroll }
    }

    pub fn lib_hit(&self, x: i32, y: i32) -> Option<LibAct> {
        let l = self.lib_layout();
        // Card buttons come last and sit on top of their card.
        if let Some((a, ..)) = l.buttons.iter().rev().find(|b| b.1.contains(x, y)) {
            return Some(*a);
        }
        if (y as f32) < l.header_h {
            return None;
        }
        l.cards.iter().find(|c| c.1.contains(x, y)).map(|c| LibAct::Open(c.0))
    }

    /// Where the rename box goes: over the name of the board being renamed.
    pub fn rename_rect(&self) -> Option<IRect> {
        let r = self.rename.as_ref()?;
        let i = self.lib_items.iter().position(|it| it.path == r.path)?;
        let l = self.lib_layout();
        let (_, _, _, name) = *l.cards.iter().find(|c| c.0 == i)?;
        let us = l.us;
        let (_, th) = self.text_size("Ag", self.fonts.bold);
        let e = FRect::new(name.x + 8.0 * us, name.y + 6.0 * us, name.w - 16.0 * us, th as f32 + 8.0 * us).to_irect();
        // Hidden under the header when scrolled away.
        if (e.y0 as f32) < l.header_h {
            return Some(IRect::new(-1000, -1000, -900, -980));
        }
        Some(e)
    }

    fn lib_hash(&self) -> u64 {
        let l = self.lib_layout();
        let btns: Vec<(LibAct, IRect)> = l.buttons.iter().map(|b| (b.0, b.1.to_irect())).collect();
        let items: Vec<(&str, u64, bool, bool, bool)> =
            self.lib_items.iter().map(|i| (i.name.as_str(), i.opened, i.exists, i.loaded, i.thumb.is_some())).collect();
        hsh((
            ("lib", self.lib_hover, self.lib_scroll.min(l.max_scroll).to_bits(), btns, items),
            (self.file_path.as_deref(), self.rename.as_ref().map(|r| r.path.clone())),
            (self.w, self.h, self.fonts.us.to_bits()),
        ))
    }

    fn draw_library(&self, p: &mut Painter, clip: IRect) {
        let l = self.lib_layout();
        let us = l.us;
        p.fill_rect(IRect::new(0, 0, self.w, self.h), BG, 255);
        let hovered = |i: usize| {
            matches!(self.lib_hover, Some(LibAct::Open(j) | LibAct::Rename(j) | LibAct::Folder(j) | LibAct::Remove(j)) if j == i)
        };

        // Cards, clipped below the header.
        let area = IRect::new(0, l.header_h as i32, self.w, self.h).intersect(&clip);
        if !area.is_empty() {
            let mut cp = unsafe { Painter::new(self.dib_px, self.w, self.h, area) };
            let rad = 10.0 * us;
            for &(i, card, prev, name) in &l.cards {
                if card.inflate(20.0 * us).to_irect().intersect(&area).is_empty() {
                    continue;
                }
                let it = &self.lib_items[i];
                let hover = hovered(i);
                let current = self.is_current_board(&it.path);
                cp.shadow(card, rad, 14.0 * us, if hover { 0.55 } else { 0.35 });
                cp.rrect(card, rad, if hover { 0x30333A } else { PANEL }, 1.0);
                let pv = FRect::new(prev.x + 6.0 * us, prev.y + 6.0 * us, prev.w - 12.0 * us, prev.h - 6.0 * us);
                match &it.thumb {
                    Some(img) => cp.image(&img.px, img.w, img.h, pv, 6.0 * us),
                    None => {
                        cp.rrect(pv, 6.0 * us, BG, 1.0);
                        let (msg, color) = if !it.exists {
                            ("File not found", 0xFF9A9A)
                        } else if it.loaded {
                            ("Empty board", 0x5A5F68)
                        } else {
                            ("", 0)
                        };
                        if !msg.is_empty() {
                            let (tw, th) = self.text_size(msg, self.fonts.normal);
                            self.text(area, (pv.cx() - tw as f32 / 2.0) as i32, (pv.cy() - th as f32 / 2.0) as i32, msg, color, self.fonts.normal);
                        }
                    }
                }
                if current {
                    cp.rrect_stroke(card.inflate(-0.5), rad, 2.0, ACCENT, 1.0);
                } else if hover {
                    cp.rrect_stroke(card.inflate(-0.5), rad, 1.0, 0x50545C, 1.0);
                }
                let renaming = self.rename.as_ref().is_some_and(|r| r.path == it.path);
                let tx = name.x + 14.0 * us;
                let maxw = name.w - 28.0 * us;
                if !renaming {
                    let n = self.fit_text(&it.name, maxw, self.fonts.bold);
                    self.text(area, tx as i32, (name.y + 10.0 * us) as i32, &n, TEXT, self.fonts.bold);
                }
                let sub = if current {
                    "Open now".to_string()
                } else if !it.exists {
                    "Moved or deleted".to_string()
                } else {
                    format!("Opened {}", crate::library::ago(it.opened))
                };
                let sub = self.fit_text(&sub, maxw, self.fonts.normal);
                self.text(area, tx as i32, (name.y + 31.0 * us) as i32, &sub, if current { 0x8FB0FF } else { TEXT_DIM }, self.fonts.normal);
            }
            // The hovered card's buttons.
            for &(act, r, text, _) in l.buttons.iter().skip(3) {
                let hover = self.lib_hover == Some(act);
                cp.rrect(r, 6.0 * us, if hover { 0x3D6BFF } else { 0x15161A }, if hover { 1.0 } else { 0.82 });
                let (tw, th) = self.text_size(text, self.fonts.normal);
                self.text(area, (r.cx() - tw as f32 / 2.0) as i32, (r.cy() - th as f32 / 2.0) as i32, text, 0xFFFFFF, self.fonts.normal);
            }
            if self.lib_items.is_empty() {
                let cy = (self.h as f32 + l.header_h) / 2.0;
                let t1 = "No boards yet";
                let t2 = "Boards you save (Ctrl+S) show up here.";
                let t3 = "Boards are .bpaint files - keep them in any folder, the Library remembers where they are.";
                let (w1, h1) = self.text_size(t1, self.fonts.big);
                self.text(area, (self.w - w1) / 2, (cy - 40.0 * us) as i32 - h1 / 2, t1, TEXT, self.fonts.big);
                for (k, t) in [t2, t3].iter().enumerate() {
                    let (w2, _) = self.text_size(t, self.fonts.normal);
                    self.text(area, (self.w - w2) / 2, (cy - 6.0 * us + k as f32 * 22.0 * us) as i32, t, TEXT_DIM, self.fonts.normal);
                }
            }
            if l.max_scroll > 0.0 {
                let track_h = self.h as f32 - l.header_h - 16.0 * us;
                let view = self.h as f32 - l.header_h;
                let th = (track_h * view / (view + l.max_scroll)).max(30.0 * us);
                let t = self.lib_scroll.clamp(0.0, l.max_scroll) / l.max_scroll;
                let r = FRect::new(self.w as f32 - 10.0 * us, l.header_h + 8.0 * us + t * (track_h - th), 4.0 * us, th);
                cp.rrect(r, 2.0 * us, 0x5A5F68, 0.8);
            }
        }

        // Header (under the menu bar).
        let t0 = self.layout().bar.h as i32;
        let hr = IRect::new(0, t0, self.w, l.header_h as i32);
        if !hr.intersect(&clip).is_empty() {
            p.fill_rect(hr, 0x202125, 255);
            p.fill_rect(IRect::new(0, hr.y1 - 1, self.w, hr.y1), BORDER, 255);
            let pad = 32.0 * us;
            let (tw, th) = self.text_size("Library", self.fonts.big);
            let mid = (t0 as f32 + l.header_h) / 2.0;
            self.text(clip, pad as i32, (mid - th as f32 / 2.0) as i32, "Library", TEXT, self.fonts.big);
            let n = self.lib_items.len();
            let count = match n {
                0 => String::new(),
                1 => "1 board".into(),
                _ => format!("{n} boards"),
            };
            let (_, ch) = self.text_size(&count, self.fonts.normal);
            self.text(clip, (pad + tw as f32 + 14.0 * us) as i32, (mid - ch as f32 / 2.0 + 1.0) as i32, &count, TEXT_DIM, self.fonts.normal);
            for &(act, r, text, primary) in l.buttons.iter().take(3) {
                let hover = self.lib_hover == Some(act);
                let bg = match (primary, hover) {
                    (true, false) => ACCENT,
                    (true, true) => 0x5A82FF,
                    (false, false) => 0x34373E,
                    (false, true) => 0x41454D,
                };
                if act != LibAct::Close || hover {
                    p.rrect(r, 7.0 * us, bg, 1.0);
                }
                let (tw, th) = self.text_size(text, self.fonts.normal);
                let color = if primary { 0xFFFFFF } else { TEXT };
                self.text(clip, (r.cx() - tw as f32 / 2.0) as i32, (r.cy() - th as f32 / 2.0) as i32, text, color, self.fonts.normal);
            }
        }
    }

    pub fn popup_rects(&self) -> (FRect, FRect, FRect) {
        let lay = self.layout();
        let us = lay.us;
        let cust = lay.items.iter().find(|(i, _)| *i == UiItem::Custom).map(|x| x.1).unwrap_or_default();
        let pw = (232.0 * us).round();
        let ph = (224.0 * us).round();
        let x = (cust.cx() - pw / 2.0).clamp(8.0, (self.w as f32 - pw - 8.0).max(8.0)).round();
        let y = (lay.panel.y + lay.panel.h + 8.0 * us).round();
        let panel = FRect::new(x, y, pw, ph);
        let sv = FRect::new(x + (12.0 * us).round(), y + (12.0 * us).round(), (172.0 * us).round(), (172.0 * us).round());
        let hue = FRect::new(x + (196.0 * us).round(), sv.y, (24.0 * us).round(), sv.h);
        (panel, sv, hue)
    }

    pub fn text_size(&self, s: &str, font: HFONT) -> (i32, i32) {
        let w: Vec<u16> = shown(s).encode_utf16().collect();
        let mut sz = SIZE { cx: 0, cy: 0 };
        unsafe {
            SelectObject(self.memdc, font);
            GetTextExtentPoint32W(self.memdc, w.as_ptr(), w.len() as i32, &mut sz);
        }
        (sz.cx, sz.cy)
    }

    pub fn text(&self, clip: IRect, x: i32, y: i32, s: &str, color: u32, font: HFONT) {
        let w: Vec<u16> = shown(s).encode_utf16().collect();
        unsafe {
            let dc = self.memdc;
            SaveDC(dc);
            IntersectClipRect(dc, clip.x0, clip.y0, clip.x1, clip.y1);
            SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, colorref(color));
            TextOutW(dc, x, y, w.as_ptr(), w.len() as i32);
            RestoreDC(dc, -1);
            GdiFlush();
        }
    }

    pub fn zoom_text(&self) -> String {
        format!("{}%", (self.zoom * 100.0).round() as i64)
    }

    pub fn zoom_rect(&self) -> IRect {
        let us = self.fonts.us.max(0.5);
        let (tw, th) = self.text_size(&self.zoom_text(), self.fonts.normal);
        let w = tw + (20.0 * us) as i32;
        let h = th + (10.0 * us) as i32;
        let m = (12.0 * us) as i32;
        IRect::new(self.w - m - w, self.h - m - h, self.w - m, self.h - m)
    }

    fn tooltip_text(&self, it: UiItem) -> String {
        match it {
            UiItem::Tool(Tool::Select) => "Select  (S)  \u{2014}  drag to move, Ctrl+drag to duplicate".into(),
            UiItem::Tool(Tool::Brush) => "Brush  (B)".into(),
            UiItem::Tool(Tool::Eraser) => "Eraser  (E)  \u{2014}  right-drag also erases".into(),
            UiItem::Tool(Tool::Line) => "Line  (L)  \u{2014}  Shift snaps the angle".into(),
            UiItem::Tool(Tool::Arrow) => "Arrow  (A)  \u{2014}  Shift snaps the angle".into(),
            UiItem::Tool(Tool::Rect) => "Rectangle  (R)  \u{2014}  Shift for a square".into(),
            UiItem::Tool(Tool::Ellipse) => "Ellipse  (O)  \u{2014}  Shift for a circle".into(),
            UiItem::Size(i) => {
                let p = if self.tool == Tool::Eraser { ERASER_PRESETS } else { BRUSH_PRESETS };
                format!("{} px   ([ and ] or Alt+wheel to fine-tune)", p[i as usize])
            }
            UiItem::Color(i) => {
                let key = if i < 9 { format!("{}", i + 1) } else if i == 9 { "0".into() } else { String::new() };
                if key.is_empty() {
                    PALETTE_NAMES[i as usize].to_string()
                } else {
                    format!("{}  ({key})", PALETTE_NAMES[i as usize])
                }
            }
            UiItem::Custom => "Custom color".into(),
            UiItem::Undo => "Undo  (Ctrl+Z)".into(),
            UiItem::Redo => "Redo  (Ctrl+Y)".into(),
            UiItem::Grid => "Grid  (G)".into(),
            UiItem::Help => "Shortcuts  (F1)".into(),
            UiItem::Library => "Library: all your boards  (Ctrl+L)".into(),
            UiItem::Settings => "Settings, AI sign-in, updates  (Ctrl+,)".into(),
        }
    }

    fn tooltip_rect(&self, lay: &Layout, it: UiItem) -> Option<(FRect, String)> {
        let r = lay.items.iter().find(|(i, _)| *i == it)?.1;
        let s = self.tooltip_text(it);
        let (tw, th) = self.text_size(&s, self.fonts.normal);
        let us = lay.us;
        let w = tw as f32 + 20.0 * us;
        let h = th as f32 + 10.0 * us;
        let x = (r.cx() - w / 2.0).clamp(4.0, (self.w as f32 - w - 4.0).max(4.0)).round();
        let y = (lay.panel.y + lay.panel.h + 6.0 * us).round();
        Some((FRect::new(x, y, w.round(), h.round()), s))
    }

    fn help_rect(&self, lay: &Layout) -> FRect {
        let us = lay.us;
        let w = (640.0 * us).min(self.w as f32 - 16.0);
        let h = (70.0 + HELP.len() as f32 * 24.0 + 20.0) * us;
        FRect::new(((self.w as f32 - w) / 2.0).round(), ((self.h as f32 - h) / 2.0).max(lay.panel.y + lay.panel.h + 8.0).round(), w.round(), h.round())
    }

    fn hint_rect(&self) -> Option<IRect> {
        if self.has_content() || self.help || self.settings_open || self.lib_open || !matches!(self.drag, Drag::None) {
            return None;
        }
        let (tw, th) = self.text_size(HINT, self.fonts.normal);
        let x = (self.w - tw) / 2;
        let y = self.h / 2 - th / 2;
        Some(IRect::new(x, y, x + tw, y + th))
    }

    /// Software-drawn brush outline, only for brushes too big to be a real cursor.
    fn ring(&self) -> Option<(f32, f32, f32)> {
        if !self.mouse_in {
            return None;
        }
        let rad = self.brush_radius()?;
        if rad <= HW_RING_MAX {
            return None;
        }
        let (x, y) = self.mouse;
        Some((x as f32 + 0.5, y as f32 + 0.5, rad))
    }

    fn spin_phase(&self) -> u32 {
        self.evals.first().map_or(0, |e| (e.started.elapsed().as_millis() / 90 % 8) as u32)
    }

    /// Status pills ("Asking Claude…") next to each selection waiting for an answer.
    fn eval_pills(&self, us: f32) -> Vec<FRect> {
        if self.evals.is_empty() {
            return Vec::new();
        }
        let eval_text = self.eval_text();
        let (tw, th) = self.text_size(&eval_text, self.fonts.normal);
        let pw = (tw as f32 + 46.0 * us).round();
        let ph = (th as f32 + 14.0 * us).round();
        self.evals
            .iter()
            .map(|e| {
                let s = self.sel_screen(e.rect);
                let x = (s.x1 as f32 + 10.0 * us).min(self.w as f32 - pw - 8.0).max(8.0);
                let y = ((s.y0 as f32 + s.y1 as f32) / 2.0 - ph / 2.0).clamp(8.0, (self.h as f32 - ph - 8.0).max(8.0));
                FRect::new(x.round(), y.round(), pw, ph)
            })
            .collect()
    }

    /// Bottom-center message (what Claude read, or an error), truncated to fit.
    fn toast_rect(&self, us: f32) -> Option<(FRect, String, bool)> {
        let t = self.toast.as_ref()?;
        let maxw = (self.w as f32 - 140.0 * us).max(120.0);
        let mut s = t.text.clone();
        let (mut tw, th) = self.text_size(&s, self.fonts.normal);
        for _ in 0..6 {
            if tw as f32 <= maxw {
                break;
            }
            let n = s.chars().count();
            let keep = ((n as f32 * maxw / tw as f32) as usize).saturating_sub(2).max(1);
            s = s.chars().take(keep).collect::<String>() + "\u{2026}";
            tw = self.text_size(&s, self.fonts.normal).0;
        }
        let w = tw as f32 + 36.0 * us;
        let h = th as f32 + 18.0 * us;
        let x = ((self.w as f32 - w) / 2.0).round();
        let y = (self.h as f32 - h - 18.0 * us).round();
        Some((FRect::new(x, y, w.round(), h.round()), s, t.error))
    }

    /// The transform box on screen: corners, the eight handles, and the center.
    pub fn transform_screen(&self) -> Option<([(f32, f32); 4], Vec<(f32, f32)>, (f32, f32))> {
        let ts = self.transform.as_ref()?;
        let s = |p: (f64, f64)| ((self.ox + p.0 * self.zoom) as f32, (self.oy + p.1 * self.zoom) as f32);
        let c = ts.t.corners(ts.src.w, ts.src.h);
        let handles = crate::transform::HANDLES.iter().map(|&(hx, hy)| s(ts.t.point(ts.src.w, ts.src.h, hx as f64, hy as f64))).collect();
        Some(([s(c[0]), s(c[1]), s(c[2]), s(c[3])], handles, s((ts.t.cx, ts.t.cy))))
    }

    /// Size and angle while transforming, under the toolbar.
    fn transform_pill(&self, lay: &Layout) -> Option<(FRect, String)> {
        let ts = self.transform.as_ref()?;
        let (w, h, deg) = ts.t.info(ts.src.w, ts.src.h);
        let text = format!("{w} \u{d7} {h} px   \u{b7}   {deg}\u{b0}   \u{b7}   Enter applies, Esc cancels, right-click to flip or rotate");
        let us = lay.us;
        let (tw, th) = self.text_size(&text, self.fonts.normal);
        let (pw, ph) = ((tw as f32 + 28.0 * us).round(), (th as f32 + 12.0 * us).round());
        let x = ((self.w as f32 - pw) / 2.0).round();
        let y = (lay.panel.y + lay.panel.h + 10.0 * us).round();
        Some((FRect::new(x, y, pw, ph), text))
    }

    fn sel_rect_screen(&self) -> Option<IRect> {
        if self.transform.is_some() {
            return None;
        }
        let r = self.floating.as_ref().map(|f| f.rect).or(self.sel)?;
        let s = self.sel_screen(r);
        let c = |v: i32| v.clamp(-100_000, 100_000);
        Some(IRect::new(c(s.x0), c(s.y0), c(s.x1), c(s.y1)))
    }

    /// Fingerprint + screen area of every overlay, used to redraw only what changed.
    pub fn overlay_states(&self) -> Vec<(u64, Vec<IRect>)> {
        let lay = self.layout();
        let us = lay.us;
        let mut v: Vec<(u64, Vec<IRect>)> = Vec::with_capacity(8);
        match self.hint_rect() {
            Some(r) => v.push((hsh(("hint", r)), vec![r.inflate(2)])),
            None => v.push((0, vec![])),
        }
        match self.sel_rect_screen() {
            Some(s) => {
                let e = vec![
                    IRect::new(s.x0 - 2, s.y0 - 2, s.x1 + 2, s.y0 + 1),
                    IRect::new(s.x0 - 2, s.y1 - 1, s.x1 + 2, s.y1 + 2),
                    IRect::new(s.x0 - 2, s.y0 - 2, s.x0 + 1, s.y1 + 2),
                    IRect::new(s.x1 - 1, s.y0 - 2, s.x1 + 2, s.y1 + 2),
                ];
                v.push((hsh(("sel", s)), e));
            }
            None => v.push((1, vec![])),
        }
        match self.ring() {
            Some((cx, cy, rad)) => {
                let rr = (rad + 4.0).ceil() as i32;
                let (ix, iy) = (cx as i32, cy as i32);
                v.push((hsh(("ring", ix, iy, rad.to_bits())), vec![IRect::new(ix - rr, iy - rr, ix + rr + 1, iy + rr + 1)]));
            }
            None => v.push((2, vec![])),
        }
        let th = hsh((
            (self.tool, self.brush.to_bits(), self.eraser.to_bits(), self.color, self.custom),
            (self.hover, self.pressed, self.grid, self.can_undo(), self.can_redo()),
            (self.popup, us.to_bits(), self.w),
        ));
        v.push((th, vec![lay.panel.inflate(16.0 * us).to_irect()]));
        let zr = self.zoom_rect();
        v.push((hsh(("zoom", self.zoom_text(), zr)), vec![zr.inflate(2)]));
        match self.tooltip.and_then(|it| self.tooltip_rect(&lay, it)) {
            Some((r, s)) => v.push((hsh(("tip", s, r.to_irect())), vec![r.inflate(10.0 * us).to_irect()])),
            None => v.push((5, vec![])),
        }
        if self.popup {
            let (p, _, _) = self.popup_rects();
            v.push((
                hsh(("pop", self.hsv.0.to_bits(), self.hsv.1.to_bits(), self.hsv.2.to_bits(), p.to_irect())),
                vec![p.inflate(16.0 * us).to_irect()],
            ));
        } else {
            v.push((6, vec![]));
        }
        if self.help {
            let r = self.help_rect(&lay);
            v.push((hsh(("help", r.to_irect())), vec![IRect::new(0, 0, self.w, self.h)]));
        } else {
            v.push((7, vec![]));
        }
        let pills = self.eval_pills(us);
        if pills.is_empty() {
            v.push((8, vec![]));
        } else {
            let rs: Vec<IRect> = pills.iter().map(|p| p.inflate(12.0 * us).to_irect()).collect();
            v.push((hsh(("evals", self.spin_phase(), &rs)), rs));
        }
        match self.toast_rect(us) {
            Some((r, s, e)) => v.push((hsh(("toast", s, r.to_irect(), e)), vec![r.inflate(14.0 * us).to_irect()])),
            None => v.push((9, vec![])),
        }
        match self.update_pill() {
            Some((r, s)) => v.push((hsh(("upd", s, r.to_irect(), self.update_hover)), vec![r.inflate(14.0 * us).to_irect()])),
            None => v.push((10, vec![])),
        }
        if self.settings_open {
            v.push((self.settings_hash(), vec![IRect::new(0, 0, self.w, self.h)]));
        } else {
            v.push((11, vec![]));
        }
        if self.lib_open {
            v.push((self.lib_hash(), vec![IRect::new(0, 0, self.w, self.h)]));
        } else {
            v.push((14, vec![]));
        }
        match self.transform_screen() {
            Some((c, _, _)) => {
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for (x, y) in c {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
                let m = 14.0 * us;
                let r = IRect::new((x0 - m).max(-1e6) as i32, (y0 - m).max(-1e6) as i32, (x1 + m).min(1e6) as i32, (y1 + m).min(1e6) as i32);
                let key: Vec<(i32, i32)> = c.iter().map(|p| ((p.0 * 4.0) as i32, (p.1 * 4.0) as i32)).collect();
                v.push((hsh(("xf", key, us.to_bits())), vec![r]));
            }
            None => v.push((15, vec![])),
        }
        match self.transform_pill(&lay) {
            Some((r, s)) => v.push((hsh(("xfpill", s, r.to_irect())), vec![r.inflate(12.0 * us).to_irect()])),
            None => v.push((16, vec![])),
        }
        v.push((self.menu_bar_hash(), vec![lay.bar.to_irect()]));
        let ml = self.menu_layout();
        let mut mr = Vec::new();
        for r in [ml.drop, ml.sub, ml.ctx].into_iter().flatten() {
            mr.push(r.inflate(18.0 * us).to_irect());
        }
        v.push((self.menus_hash(&ml), mr));
        match self.ask_layout() {
            Some((card, _)) => v.push((hsh(("ask", card.to_irect(), us.to_bits())), vec![card.inflate(16.0 * us).to_irect()])),
            None => v.push((12, vec![])),
        }
        match (self.card_layout(), self.card.as_ref()) {
            (Some(l), Some(c)) => v.push((
                hsh(("card", l.panel.to_irect(), c.scroll.to_bits(), c.reply.len(), c.drawn, &l.question)),
                vec![l.panel.inflate(16.0 * us).to_irect()],
            )),
            _ => v.push((13, vec![])),
        }
        v
    }

    pub fn draw_overlays(&self, clip: IRect) {
        let lay = self.layout();
        let us = lay.us;
        let mut p = unsafe { Painter::new(self.dib_px, self.w, self.h, clip) };

        if let Some(r) = self.hint_rect() {
            if !r.inflate(2).intersect(&clip).is_empty() {
                self.text(clip, r.x0, r.y0, HINT, 0x5A5F68, self.fonts.normal);
            }
        }

        if let Some(s) = self.sel_rect_screen() {
            let pat = |x: i32, y: i32| if ((x + y) >> 2) & 1 == 0 { 0xF2F2F2 } else { 0x1A1A1A };
            let (x0, y0, x1, y1) = (s.x0 - 1, s.y0 - 1, s.x1, s.y1);
            for x in x0.max(clip.x0)..=x1.min(clip.x1 - 1) {
                p.blend(x, y0, pat(x, y0), 255);
                p.blend(x, y1, pat(x, y1), 255);
            }
            for y in y0.max(clip.y0)..=y1.min(clip.y1 - 1) {
                p.blend(x0, y, pat(x0, y), 255);
                p.blend(x1, y, pat(x1, y), 255);
            }
        }

        if let Some((c, handles, center)) = self.transform_screen() {
            let outline = [c[0], c[1], c[2], c[3], c[0]];
            p.polyline(&outline, 3.0, 0x000000, 0.45);
            p.polyline(&outline, 1.0, 0xFFFFFF, 1.0);
            let hs = (4.0 * us).round().max(3.0);
            for (hx, hy) in handles {
                let r = FRect::new((hx - hs).round(), (hy - hs).round(), 2.0 * hs, 2.0 * hs);
                p.rrect(r.inflate(1.0), 1.5, 0x000000, 0.7);
                p.rrect(r, 1.0, 0xFFFFFF, 1.0);
            }
            p.ring(center.0, center.1, 3.5 * us, 2.5, 0x000000, 0.5);
            p.ring(center.0, center.1, 3.5 * us, 1.0, 0xFFFFFF, 1.0);
        }

        if let Some((cx, cy, rad)) = self.ring() {
            p.ring(cx, cy, rad, 3.0, 0x000000, 0.6);
            p.ring(cx, cy, rad, 1.0, 0xFFFFFF, 1.0);
        }

        if !lay.panel.inflate(16.0 * us).to_irect().intersect(&clip).is_empty() {
            self.draw_toolbar(&mut p, &lay, clip);
        }

        let zr = self.zoom_rect();
        if !zr.intersect(&clip).is_empty() {
            let f = FRect::new(zr.x0 as f32, zr.y0 as f32, zr.w() as f32, zr.h() as f32);
            p.rrect(f, f.h / 2.0, PANEL, 0.92);
            let t = self.zoom_text();
            let (tw, th) = self.text_size(&t, self.fonts.normal);
            self.text(clip, zr.x0 + (zr.w() - tw) / 2, zr.y0 + (zr.h() - th) / 2, &t, TEXT_DIM, self.fonts.normal);
        }

        let phase = self.spin_phase();
        for r in self.eval_pills(us) {
            if r.inflate(12.0 * us).to_irect().intersect(&clip).is_empty() {
                continue;
            }
            p.shadow(r, r.h / 2.0, 8.0 * us, 0.35);
            p.rrect(r, r.h / 2.0, PANEL, 1.0);
            p.rrect_stroke(r.inflate(-0.5), r.h / 2.0, 1.0, BORDER, 0.9);
            let (cx, cy) = (r.x + 16.0 * us, r.cy());
            for i in 0..8u32 {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                let age = (phase + 8 - i) % 8;
                let alpha = 1.0 - age as f32 / 8.0;
                p.circle(cx + a.cos() * 5.5 * us, cy + a.sin() * 5.5 * us, 1.6 * us, ANSWER, alpha.max(0.15));
            }
            let et = self.eval_text();
            let (_, th) = self.text_size(&et, self.fonts.normal);
            self.text(clip, (r.x + 30.0 * us) as i32, (r.cy() - th as f32 / 2.0) as i32, &et, TEXT, self.fonts.normal);
        }

        self.draw_card(&mut p, clip);
        self.draw_ask(&mut p, us, clip);

        if let Some((r, s)) = self.tooltip.and_then(|it| self.tooltip_rect(&lay, it)) {
            if !r.inflate(10.0 * us).to_irect().intersect(&clip).is_empty() {
                p.shadow(r, 6.0 * us, 8.0 * us, 0.35);
                p.rrect(r, 6.0 * us, 0x15161A, 1.0);
                p.rrect_stroke(r, 6.0 * us, 1.0, BORDER, 0.8);
                let (_, th) = self.text_size(&s, self.fonts.normal);
                self.text(clip, (r.x + 10.0 * us) as i32, (r.cy() - th as f32 / 2.0) as i32, &s, TEXT, self.fonts.normal);
            }
        }

        if self.popup {
            self.draw_popup(&mut p, us, clip);
        }

        if self.lib_open {
            self.draw_library(&mut p, clip);
        }

        if let Some((r, s)) = self.transform_pill(&lay) {
            if !r.inflate(12.0 * us).to_irect().intersect(&clip).is_empty() {
                p.shadow(r, r.h / 2.0, 8.0 * us, 0.35);
                p.rrect(r, r.h / 2.0, 0x15161A, 0.95);
                let (tw, th) = self.text_size(&s, self.fonts.normal);
                self.text(clip, (r.cx() - tw as f32 / 2.0) as i32, (r.cy() - th as f32 / 2.0) as i32, &s, TEXT, self.fonts.normal);
            }
        }

        let ml = self.menu_layout();
        self.draw_menu_bar(&mut p, clip, &ml);
        if let Some((r, s)) = self.update_pill() {
            if !r.inflate(14.0 * us).to_irect().intersect(&clip).is_empty() {
                p.rrect(r, r.h / 2.0, if self.update_hover { 0x5A82FF } else { ACCENT }, 1.0);
                let (tw, th) = self.text_size(&s, self.fonts.bold);
                self.text(clip, (r.cx() - tw as f32 / 2.0) as i32, (r.cy() - th as f32 / 2.0) as i32, &s, 0xFFFFFF, self.fonts.bold);
            }
        }

        if self.help {
            self.draw_help(&mut p, &lay, clip);
        }

        self.draw_menus(&mut p, clip, &ml);

        if self.settings_open {
            self.draw_settings(&mut p, us, clip);
        }

        // Toasts go on top of everything, including Settings.
        if let Some((r, s, err)) = self.toast_rect(us) {
            if !r.inflate(14.0 * us).to_irect().intersect(&clip).is_empty() {
                p.shadow(r, 8.0 * us, 10.0 * us, 0.4);
                p.rrect(r, 8.0 * us, 0x15161A, 1.0);
                p.rrect_stroke(r.inflate(-0.5), 8.0 * us, 1.0, if err { 0xE05252 } else { BORDER }, 0.9);
                let (_, th) = self.text_size(&s, self.fonts.normal);
                let color = if err { 0xFF9A9A } else { TEXT };
                self.text(clip, (r.x + 18.0 * us) as i32, (r.cy() - th as f32 / 2.0) as i32, &s, color, self.fonts.normal);
            }
        }
    }

    fn draw_toolbar(&self, p: &mut Painter, lay: &Layout, clip: IRect) {
        let us = lay.us;
        let panel = lay.panel;
        let rad = 11.0 * us;
        p.shadow(FRect::new(panel.x, panel.y + 2.0 * us, panel.w, panel.h), rad, 14.0 * us, 0.40);
        p.rrect(panel, rad, PANEL, 1.0);
        p.rrect_stroke(panel.inflate(-0.5), rad, 1.0, BORDER, 0.9);
        for &sx in &lay.seps {
            let r = IRect::new(sx as i32, (panel.y + 12.0 * us) as i32, sx as i32 + 1, (panel.y + panel.h - 12.0 * us) as i32);
            p.fill_rect(r, BORDER, 255);
        }
        let presets = if self.tool == Tool::Eraser { ERASER_PRESETS } else { BRUSH_PRESETS };
        let cur = self.cur_size();
        for &(it, r) in &lay.items {
            if r.to_irect().inflate(4).intersect(&clip).is_empty() {
                continue;
            }
            let hovered = self.hover == Some(it);
            let pressed = self.pressed == Some(it);
            let active = match it {
                UiItem::Tool(t) => self.tool == t,
                UiItem::Size(i) => (presets[i as usize] - cur).abs() < 0.01,
                UiItem::Grid => self.grid,
                UiItem::Help => self.help,
                _ => false,
            };
            let enabled = match it {
                UiItem::Undo => self.can_undo(),
                UiItem::Redo => self.can_redo(),
                _ => true,
            };
            match it {
                UiItem::Color(_) | UiItem::Custom => {}
                _ => {
                    let br = r.inflate(-1.0 * us);
                    if active && matches!(it, UiItem::Tool(_)) {
                        p.rrect(br, 7.0 * us, ACCENT, 1.0);
                    } else if active {
                        p.rrect(br, 7.0 * us, HOVER, 1.0);
                    } else if pressed {
                        p.rrect(br, 7.0 * us, BORDER, 1.0);
                    } else if hovered && enabled {
                        p.rrect(br, 7.0 * us, HOVER, 1.0);
                    }
                }
            }
            let ic = if active && matches!(it, UiItem::Tool(_)) { 0xFFFFFF } else { ICON };
            let alpha = if enabled { 1.0 } else { 0.32 };
            match it {
                UiItem::Size(i) => {
                    let rr = [2.0, 3.0, 4.5, 6.5][i as usize] * us;
                    p.circle(r.cx(), r.cy(), rr, ic, 1.0);
                }
                UiItem::Color(i) => {
                    let c = PALETTE[i as usize];
                    let (cx, cy) = (r.cx(), r.cy());
                    if self.color == c {
                        p.ring(cx, cy, 12.0 * us, 1.8 * us, 0xFFFFFF, 0.95);
                    } else if hovered {
                        p.ring(cx, cy, 11.5 * us, 1.5 * us, 0xFFFFFF, 0.35);
                    }
                    p.circle(cx, cy, 8.5 * us, c, 1.0);
                    p.ring(cx, cy, 8.5 * us, 1.0, 0xFFFFFF, 0.12);
                }
                UiItem::Custom => {
                    let (cx, cy) = (r.cx(), r.cy());
                    let selected = self.color == self.custom && !PALETTE.contains(&self.color);
                    if selected || self.popup {
                        p.ring(cx, cy, 12.5 * us, 1.8 * us, 0xFFFFFF, 0.95);
                    } else if hovered {
                        p.ring(cx, cy, 12.0 * us, 1.5 * us, 0xFFFFFF, 0.35);
                    }
                    let ro = 9.0 * us;
                    let bb = FRect::new(cx - ro - 2.0, cy - ro - 2.0, 2.0 * ro + 4.0, 2.0 * ro + 4.0);
                    p.sdf_rgb(bb, 1.0, |x, y| {
                        let (dx, dy) = (x - cx, y - cy);
                        let d = ((dx * dx + dy * dy).sqrt() - 7.5 * us).abs() - 1.7 * us;
                        let a = dy.atan2(dx) / std::f32::consts::TAU + 0.5;
                        (d, hsv_to_rgb(a, 0.8, 1.0))
                    });
                    p.circle(cx, cy, 4.5 * us, self.custom, 1.0);
                }
                _ => self.draw_icon(p, it, r, us, ic, alpha, clip),
            }
        }
        let label = format!("{} px", cur.round() as i32);
        let (tw, th) = self.text_size(&label, self.fonts.normal);
        let lr = lay.label;
        let _ = tw;
        self.text(clip, (lr.x + 2.0 * us) as i32, (lr.cy() - th as f32 / 2.0) as i32, &label, TEXT_DIM, self.fonts.normal);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon(&self, p: &mut Painter, it: UiItem, r: FRect, us: f32, c: u32, a: f32, clip: IRect) {
        let o = |x: f32, y: f32| (r.x + x * us, r.y + y * us);
        let lw = 1.8 * us;
        match it {
            UiItem::Tool(Tool::Select) => {
                for (x0, y0, x1, y1) in [(8.5, 8.5, 23.5, 8.5), (8.5, 23.5, 23.5, 23.5), (8.5, 8.5, 8.5, 23.5), (23.5, 8.5, 23.5, 23.5)] {
                    for (t0, t1) in [(0.0, 3.5), (5.75, 9.25), (11.5, 15.0)] {
                        let f = |t: f32| (x0 + (x1 - x0) * t / 15.0, y0 + (y1 - y0) * t / 15.0);
                        let (a0, a1) = (f(t0), f(t1));
                        p.line(o(a0.0, a0.1), o(a1.0, a1.1), lw, c, a);
                    }
                }
            }
            UiItem::Tool(Tool::Brush) => {
                let pts: Vec<(f32, f32)> = (0..=24)
                    .map(|i| {
                        let t = i as f32 / 24.0;
                        o(7.0 + 18.0 * t, 16.0 - 5.5 * (t * std::f32::consts::TAU).sin())
                    })
                    .collect();
                p.polyline(&pts, 2.4 * us, c, a);
            }
            UiItem::Tool(Tool::Eraser) => {
                let (cx, cy) = o(16.0, 16.0);
                let (cs, sn) = (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
                let (hw, hh) = (9.5 * us, 5.0 * us);
                let local = move |x: f32, y: f32| {
                    let (dx, dy) = (x - cx, y - cy);
                    (dx * cs + dy * sn, -dx * sn + dy * cs)
                };
                let bx = FRect::new(-hw, -hh, 2.0 * hw, 2.0 * hh);
                let bb = FRect::new(cx - 12.0 * us, cy - 12.0 * us, 24.0 * us, 24.0 * us);
                p.sdf(bb, c, a, |x, y| {
                    let (lx, ly) = local(x, y);
                    sd_rrect(lx, ly, bx, 2.0 * us).abs() - lw * 0.5
                });
                p.sdf(bb, c, a, |x, y| {
                    let (lx, ly) = local(x, y);
                    sd_rrect(lx, ly, bx, 2.0 * us).max(lx + 2.5 * us)
                });
            }
            UiItem::Tool(Tool::Line) => p.line(o(9.0, 23.0), o(23.0, 9.0), lw, c, a),
            UiItem::Tool(Tool::Arrow) => {
                p.line(o(9.0, 23.0), o(23.0, 9.0), lw, c, a);
                p.polyline(&[o(16.5, 9.0), o(23.0, 9.0), o(23.0, 15.5)], lw, c, a);
            }
            UiItem::Tool(Tool::Rect) => {
                let (x, y) = o(8.0, 10.0);
                p.rrect_stroke(FRect::new(x, y, 16.0 * us, 12.0 * us), 2.0 * us, lw, c, a);
            }
            UiItem::Tool(Tool::Ellipse) => {
                let (cx, cy) = o(16.0, 16.0);
                let (ea, eb) = (8.5 * us, 6.5 * us);
                let bb = FRect::new(cx - ea - 2.0, cy - eb - 2.0, 2.0 * ea + 4.0, 2.0 * eb + 4.0);
                p.sdf(bb, c, a, |x, y| {
                    let (dx, dy) = ((x - cx) / ea, (y - cy) / eb);
                    let k = (dx * dx + dy * dy).sqrt();
                    ((k - 1.0) * eb.min(ea)).abs() - lw * 0.5
                });
            }
            UiItem::Undo | UiItem::Redo => {
                let m = |x: f32, y: f32| if it == UiItem::Redo { o(32.0 - x, y) } else { o(x, y) };
                let mut body = vec![m(9.5, 13.0), m(18.0, 13.0)];
                for i in 0..=12 {
                    let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.0;
                    body.push(m(18.0 + 5.0 * t.cos(), 18.0 + 5.0 * t.sin()));
                }
                body.push(m(12.5, 23.0));
                p.polyline(&body, lw, c, a);
                p.polyline(&[m(13.5, 9.0), m(9.5, 13.0), m(13.5, 17.0)], lw, c, a);
            }
            UiItem::Grid => {
                for v in [12.5, 19.5] {
                    p.line(o(v, 8.0), o(v, 24.0), 1.4 * us, c, a);
                    p.line(o(8.0, v), o(24.0, v), 1.4 * us, c, a);
                }
            }
            UiItem::Library => {
                for (gx, gy) in [(8.5, 8.5), (17.5, 8.5), (8.5, 17.5), (17.5, 17.5)] {
                    let (x, y) = o(gx, gy);
                    p.rrect_stroke(FRect::new(x, y, 6.0 * us, 6.0 * us), 1.6 * us, 1.6 * us, c, a);
                }
            }
            UiItem::Settings => {
                let (cx, cy) = o(16.0, 16.0);
                for i in 0..8 {
                    let ang = i as f32 * std::f32::consts::TAU / 8.0;
                    let (dx, dy) = (ang.cos() * us, ang.sin() * us);
                    p.line((cx + dx * 5.5, cy + dy * 5.5), (cx + dx * 8.6, cy + dy * 8.6), 2.6 * us, c, a);
                }
                p.ring(cx, cy, 5.6 * us, 2.2 * us, c, a);
            }
            UiItem::Help => {
                let (tw, th) = self.text_size("?", self.fonts.big);
                self.text(clip, (r.cx() - tw as f32 / 2.0).round() as i32, (r.cy() - th as f32 / 2.0).round() as i32, "?", c, self.fonts.big);
            }
            _ => {}
        }
    }

    fn draw_popup(&self, p: &mut Painter, us: f32, clip: IRect) {
        let (panel, sv, hue) = self.popup_rects();
        if panel.inflate(16.0 * us).to_irect().intersect(&clip).is_empty() {
            return;
        }
        p.shadow(FRect::new(panel.x, panel.y + 2.0 * us, panel.w, panel.h), 10.0 * us, 14.0 * us, 0.45);
        p.rrect(panel, 10.0 * us, PANEL, 1.0);
        p.rrect_stroke(panel.inflate(-0.5), 10.0 * us, 1.0, BORDER, 0.9);
        let (h, s, v) = self.hsv;
        p.sdf_rgb(sv, 1.0, |x, y| {
            let ss = ((x - sv.x) / sv.w).clamp(0.0, 1.0);
            let vv = 1.0 - ((y - sv.y) / sv.h).clamp(0.0, 1.0);
            (sd_rrect(x, y, sv, 4.0 * us), hsv_to_rgb(h, ss, vv))
        });
        p.sdf_rgb(hue, 1.0, |x, y| {
            let hh = ((y - hue.y) / hue.h).clamp(0.0, 0.999);
            (sd_rrect(x, y, hue, 4.0 * us), hsv_to_rgb(hh, 1.0, 1.0))
        });
        let (mx, my) = (sv.x + s * sv.w, sv.y + (1.0 - v) * sv.h);
        p.ring(mx, my, 6.0 * us, 2.0 * us, 0x000000, 0.5);
        p.ring(mx, my, 6.0 * us, 1.4 * us, 0xFFFFFF, 1.0);
        let hy = hue.y + h * hue.h;
        let mk = FRect::new(hue.x - 2.0 * us, hy - 3.0 * us, hue.w + 4.0 * us, 6.0 * us);
        p.rrect_stroke(mk, 3.0 * us, 2.0 * us, 0x000000, 0.5);
        p.rrect_stroke(mk, 3.0 * us, 1.4 * us, 0xFFFFFF, 1.0);
        let sw = FRect::new(sv.x, sv.y + sv.h + 10.0 * us, 24.0 * us, 18.0 * us);
        p.rrect(sw, 4.0 * us, self.custom, 1.0);
        p.rrect_stroke(sw, 4.0 * us, 1.0, 0xFFFFFF, 0.15);
        let t = format!("#{:06X}", self.custom);
        let (_, th) = self.text_size(&t, self.fonts.normal);
        self.text(clip, (sw.x + sw.w + 10.0 * us) as i32, (sw.cy() - th as f32 / 2.0) as i32, &t, TEXT, self.fonts.normal);
    }

    fn draw_help(&self, p: &mut Painter, lay: &Layout, clip: IRect) {
        let us = lay.us;
        p.fill_rect(IRect::new(0, 0, self.w, self.h), 0x000000, 110);
        let r = self.help_rect(lay);
        p.shadow(r, 12.0 * us, 18.0 * us, 0.5);
        p.rrect(r, 12.0 * us, PANEL, 1.0);
        p.rrect_stroke(r.inflate(-0.5), 12.0 * us, 1.0, BORDER, 0.9);
        let x = r.x + 24.0 * us;
        let mut y = r.y + 20.0 * us;
        self.text(clip, x as i32, y as i32, "BetterPaint \u{2014} shortcuts", TEXT, self.fonts.big);
        let hint = "click anywhere to close";
        let (tw, _) = self.text_size(hint, self.fonts.normal);
        self.text(clip, (r.x + r.w - 24.0 * us) as i32 - tw, (y + 3.0 * us) as i32, hint, TEXT_DIM, self.fonts.normal);
        y += 44.0 * us;
        for (k, d) in HELP {
            self.text(clip, x as i32, y as i32, k, 0x8FB0FF, self.fonts.bold);
            self.text(clip, (x + 120.0 * us) as i32, y as i32, d, TEXT, self.fonts.normal);
            y += 24.0 * us;
        }
    }
}
