//! The EDIT control on macOS: the "/" question box (multi-line) and the Library's rename box
//! (single line). Typing, Backspace/Delete, arrows, Home/End, select-all, copy/cut/paste, and
//! a click to place the caret; drawn by the shell on top of the app's frame.

use super::text::{self, Font, Target};
use super::w32::*;

pub struct EditBox {
    /// Current window procedure (the app subclasses it).
    pub proc_: isize,
    pub multiline: bool,
    chars: Vec<char>,
    caret: usize,
    /// Everything selected (typing replaces it).
    sel_all: bool,
    /// x, y, width, height in window pixels.
    pub rect: (i32, i32, i32, i32),
    pub font: HFONT,
    margins: (i32, i32),
    pub visible: bool,
    top_line: usize,
    scroll_x: f64,
    /// Where text went in the last draw (for clicks): lines, first line's top, line height, text left.
    last: (Vec<(usize, usize)>, i32, i32, f64),
}

impl EditBox {
    pub fn new(text: &str, multiline: bool, rect: (i32, i32, i32, i32), visible: bool) -> EditBox {
        let chars: Vec<char> = text.chars().collect();
        EditBox {
            proc_: default_proc as *const () as isize,
            multiline,
            caret: chars.len(),
            chars,
            sel_all: false,
            rect,
            font: std::ptr::null_mut(),
            margins: (0, 0),
            visible,
            top_line: 0,
            scroll_x: 0.0,
            last: (Vec::new(), 0, 1, 0.0),
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    fn take_selection(&mut self) {
        if self.sel_all {
            self.chars.clear();
            self.caret = 0;
            self.sel_all = false;
        }
    }

    fn insert(&mut self, s: &str) {
        self.take_selection();
        for c in s.chars() {
            let c = if c == '\r' { '\n' } else { c };
            if (c == '\n' && !self.multiline) || (c < ' ' && c != '\n') || c == '\u{7f}' {
                continue;
            }
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_SETFONT => self.font = wp as HFONT,
            EM_SETMARGINS => {
                if wp & 1 != 0 {
                    self.margins.0 = (lp & 0xFFFF) as i32;
                }
                if wp & 2 != 0 {
                    self.margins.1 = ((lp >> 16) & 0xFFFF) as i32;
                }
            }
            EM_SETSEL => {
                if wp == 0 && lp == -1 {
                    self.sel_all = !self.chars.is_empty();
                } else {
                    self.sel_all = false;
                    self.caret = (lp.max(0) as usize).min(self.chars.len());
                }
            }
            WM_CHAR => match wp as u32 {
                8 => {
                    if self.sel_all {
                        self.take_selection();
                    } else if self.caret > 0 {
                        self.caret -= 1;
                        self.chars.remove(self.caret);
                    }
                }
                13 => self.insert("\n"),
                1 => self.sel_all = !self.chars.is_empty(),
                3 | 0x18 => {
                    let t = self.text();
                    if !t.is_empty() {
                        crate::platform::clipboard_set_text(main_hwnd(), &t);
                    }
                    if wp == 0x18 {
                        self.chars.clear();
                        self.caret = 0;
                        self.sel_all = false;
                    }
                }
                0x16 => {
                    if let Some(t) = crate::platform::clipboard_get_text(main_hwnd()) {
                        self.insert(&t);
                    }
                }
                c => {
                    if let Some(ch) = char::from_u32(c).filter(|ch| *ch >= ' ' && *ch != '\u{7f}') {
                        self.insert(&ch.to_string());
                    }
                }
            },
            WM_KEYDOWN => {
                let n = self.chars.len();
                match wp as u16 {
                    VK_LEFT => {
                        self.caret = if self.sel_all { 0 } else { self.caret.saturating_sub(1) };
                        self.sel_all = false;
                    }
                    VK_RIGHT => {
                        self.caret = if self.sel_all { n } else { (self.caret + 1).min(n) };
                        self.sel_all = false;
                    }
                    VK_HOME | VK_UP => {
                        self.caret = 0;
                        self.sel_all = false;
                    }
                    VK_END | VK_DOWN => {
                        self.caret = n;
                        self.sel_all = false;
                    }
                    VK_DELETE => {
                        if self.sel_all {
                            self.take_selection();
                        } else if self.caret < n {
                            self.chars.remove(self.caret);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        0
    }

    /// Wrap the text into lines of char ranges [start, end) that fit `width`.
    fn layout(&self, f: &Font, width: f64) -> Vec<(usize, usize)> {
        let n = self.chars.len();
        if !self.multiline {
            return vec![(0, n)];
        }
        let s = |a: usize, b: usize| self.chars[a..b].iter().collect::<String>();
        let mut lines = Vec::new();
        let mut start = 0;
        loop {
            let pend = self.chars[start..].iter().position(|&c| c == '\n').map_or(n, |p| start + p);
            let mut ls = start;
            loop {
                if ls >= pend {
                    lines.push((ls, pend));
                    break;
                }
                let mut e = ls;
                let mut last_space = None;
                while e < pend {
                    if e > ls && f.width(&s(ls, e + 1)) > width {
                        break;
                    }
                    if self.chars[e] == ' ' {
                        last_space = Some(e);
                    }
                    e += 1;
                }
                if e >= pend {
                    lines.push((ls, pend));
                    break;
                }
                let brk = match last_space {
                    Some(sp) if sp > ls => sp + 1,
                    _ => e,
                };
                lines.push((ls, brk));
                ls = brk;
            }
            if pend >= n {
                break;
            }
            start = pend + 1;
        }
        lines
    }

    fn caret_line(lines: &[(usize, usize)], caret: usize) -> usize {
        lines.iter().rposition(|&(a, _)| a <= caret).unwrap_or(0)
    }

    /// Put the caret where the user clicked.
    pub fn click(&mut self, x: i32, y: i32) {
        self.sel_all = false;
        let (lines, top, lh, left) = self.last.clone();
        if lines.is_empty() {
            return;
        }
        let i = (((y - top) / lh.max(1)).max(0) as usize + self.top_line).min(lines.len() - 1);
        let (a, b) = lines[i];
        let target = x as f64 - left;
        self.caret = with_font(self.font, |f| {
            let mut best = (a, f64::MAX);
            for k in a..=b {
                let w = f.width(&self.chars[a..k].iter().collect::<String>());
                let d = (w - target).abs();
                if d < best.1 {
                    best = (k, d);
                }
            }
            best.0
        });
    }

    /// Draw the box into `t` (the window's pixels).
    pub fn draw(&mut self, t: Target, focused: bool, scale: f64) {
        if !self.visible {
            return;
        }
        let (x, y, w, h) = self.rect;
        fill(t, (x, y, x + w, y + h), crate::app::INPUT_BG);
        let clip = (x, y, x + w, y + h);
        let (ml, mr) = self.margins;
        let inner_w = (w - ml - mr).max(4) as f64;
        let lines = with_font(self.font, |f| self.layout(f, inner_w));
        let (lh, caret_x, sel_widths) = with_font(self.font, |f| {
            let cl = Self::caret_line(&lines, self.caret);
            let (a, _) = lines[cl];
            let cx = f.width(&self.chars[a..self.caret.max(a)].iter().collect::<String>());
            let sel: Vec<f64> = if self.sel_all {
                lines.iter().map(|&(a, b)| f.width(&self.chars[a..b].iter().collect::<String>())).collect()
            } else {
                Vec::new()
            };
            (f.height, cx, sel)
        });
        let visible = ((h / lh.max(1)).max(1)) as usize;
        let cl = Self::caret_line(&lines, self.caret);
        if cl < self.top_line {
            self.top_line = cl;
        } else if cl >= self.top_line + visible {
            self.top_line = cl + 1 - visible;
        }
        self.top_line = self.top_line.min(lines.len().saturating_sub(1));
        // Single line: scroll sideways to keep the caret in view; vertically centered.
        let left = if self.multiline {
            0.0
        } else {
            if caret_x - self.scroll_x > inner_w - 2.0 {
                self.scroll_x = caret_x - inner_w + 2.0;
            } else if caret_x < self.scroll_x {
                self.scroll_x = caret_x;
            }
            self.scroll_x
        };
        let text_x = (x + ml) as f64 - left;
        let top = if self.multiline { y + 1 } else { y + (h - lh) / 2 };
        for (row, &(a, b)) in lines.iter().enumerate().skip(self.top_line).take(visible + 1) {
            let ly = top + (row - self.top_line) as i32 * lh;
            if let Some(sw) = sel_widths.get(row) {
                if *sw > 0.0 {
                    fill(t, (text_x as i32, ly, (text_x + sw).ceil() as i32, ly + lh), crate::app::ACCENT);
                }
            }
            let s: String = self.chars[a..b].iter().collect();
            with_font(self.font, |f| {
                text::draw(t, clip, text_x, ly as f64, &s, f, if self.sel_all { 0xFFFFFF } else { crate::app::TEXT })
            });
        }
        if focused && !self.sel_all {
            let cx = (text_x + caret_x).round() as i32;
            let cy = top + (cl as i32 - self.top_line as i32) * lh;
            let cw = (scale.round() as i32).max(1);
            fill(t, (cx.max(x), cy, (cx + cw).min(x + w), (cy + lh).min(y + h)), crate::app::TEXT);
        }
        self.last = (lines, top, lh, text_x);
    }
}

fn fill(t: Target, r: (i32, i32, i32, i32), rgb: u32) {
    let (x0, y0, x1, y1) = (r.0.max(0), r.1.max(0), r.2.min(t.w), r.3.min(t.h));
    for yy in y0..y1 {
        for xx in x0..x1 {
            unsafe { *t.px.add((yy * t.w + xx) as usize) = rgb & 0xFF_FFFF };
        }
    }
}

/// The EDIT class's own window procedure.
pub unsafe extern "system" fn default_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = with_edit(h, |e| e.handle(msg, wp, lp)).unwrap_or(0);
    with_state(|s| s.edits_dirty = true);
    r
}

/// Draw every visible edit box over the frame.
pub fn draw_all(t: Target, scale: f64) {
    let (edits, focus) = with_state(|s| (s.edits.clone(), s.focus));
    for e in edits {
        with_edit(e as HWND, |b| b.draw(t, focus == e, scale));
    }
}

/// The topmost visible edit box under (x, y).
pub fn edit_at(x: i32, y: i32) -> Option<HWND> {
    let edits = with_state(|s| s.edits.clone());
    edits.into_iter().rev().map(|e| e as HWND).find(|&e| {
        with_edit(e, |b| b.visible && x >= b.rect.0 && y >= b.rect.1 && x < b.rect.0 + b.rect.2 && y < b.rect.1 + b.rect.3)
            .unwrap_or(false)
    })
}
