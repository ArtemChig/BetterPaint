//! Text on macOS: Core Text glyphs drawn straight into 0x00RRGGBB pixel buffers (the same
//! layout the Windows DIB sections use), plus measuring and word wrapping.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use core_foundation::attributed_string::CFMutableAttributedString;
use core_foundation::base::{CFRange, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use core_graphics::base::{kCGBitmapByteOrder32Little, kCGImageAlphaNoneSkipFirst};
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::CGContext;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_text::font::{kCTFontEmphasizedSystemFontType, kCTFontSystemFontType, CTFont};
use core_text::line::CTLine;
use core_text::string_attributes::{kCTFontAttributeName, kCTForegroundColorFromContextAttributeName};

/// A font at a pixel size (pixels of the framebuffer, so already scaled for the display).
pub struct Font {
    ct: CTFont,
    pub ascent: f64,
    /// Line height, like GDI's tmHeight (ascent + descent).
    pub height: i32,
}

impl Font {
    /// `face` follows the Windows names the app asks for; they map to macOS fonts.
    pub fn new(px: f64, bold: bool, face: &str) -> Font {
        let px = px.max(1.0);
        let ct = match face {
            // Handwriting-style answers ("Ink Free" on Windows).
            "Ink Free" => core_text::font::new_from_name("ChalkboardSE-Regular", px)
                .unwrap_or_else(|_| core_text::font::new_ui_font_for_language(kCTFontSystemFontType, px, None)),
            _ if bold => core_text::font::new_ui_font_for_language(kCTFontEmphasizedSystemFontType, px, None),
            _ => core_text::font::new_ui_font_for_language(kCTFontSystemFontType, px, None),
        };
        let ascent = ct.ascent();
        let height = (ascent + ct.descent()).ceil() as i32;
        Font { ct, ascent, height }
    }

    fn line(&self, text: &str) -> CTLine {
        let mut s = CFMutableAttributedString::new();
        s.replace_str(&CFString::new(text), CFRange::init(0, 0));
        let range = CFRange::init(0, s.char_len());
        unsafe {
            s.set_attribute(range, kCTFontAttributeName, &self.ct);
            s.set_attribute(range, kCTForegroundColorFromContextAttributeName, &CFBoolean::true_value());
        }
        CTLine::new_with_attributed_string(s.as_concrete_TypeRef())
    }

    pub fn width(&self, text: &str) -> f64 {
        if text.is_empty() {
            return 0.0;
        }
        self.line(text).get_typographic_bounds().width
    }

    /// Does the font have glyphs for every character (no fallback needed)?
    pub fn has_glyphs(&self, text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut glyphs = vec![0u16; units.len()];
        unsafe { self.ct.get_glyphs_for_characters(units.as_ptr(), glyphs.as_mut_ptr(), units.len() as isize) }
    }

    /// Greedy word wrap to `max_w` pixels (explicit newlines kept; long words are split).
    pub fn wrap(&self, text: &str, max_w: f64) -> Vec<String> {
        thread_local! {
            static CACHE: RefCell<HashMap<(String, u64, u64, u64), Vec<String>>> = RefCell::new(HashMap::new());
        }
        let key = (text.to_string(), max_w.to_bits(), self.ct.pt_size().to_bits(), self.ascent.to_bits());
        if let Some(v) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
            return v;
        }
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let para = para.trim_end_matches('\r');
            let mut cur = String::new();
            for word in split_keep_spaces(para) {
                let candidate = format!("{cur}{word}");
                if cur.is_empty() || self.width(candidate.trim_end()) <= max_w {
                    cur = candidate;
                    if self.width(cur.trim_end()) > max_w {
                        // A single word wider than the line: break it by characters.
                        let mut piece = String::new();
                        for ch in cur.chars() {
                            let next = format!("{piece}{ch}");
                            if !piece.is_empty() && self.width(&next) > max_w {
                                lines.push(std::mem::take(&mut piece));
                                piece.push(ch);
                            } else {
                                piece = next;
                            }
                        }
                        cur = piece;
                    }
                } else {
                    lines.push(cur.trim_end().to_string());
                    cur = word.trim_start().to_string();
                }
            }
            lines.push(cur.trim_end().to_string());
        }
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 400 {
                c.clear();
            }
            c.insert(key, lines.clone());
        });
        lines
    }
}

/// "a  b c" -> ["a  ", "b ", "c"]: each word with the spaces after it.
fn split_keep_spaces(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b' ' {
            while i < b.len() && b[i] == b' ' {
                i += 1;
            }
            out.push(&s[start..i]);
            start = i;
        } else {
            i += 1;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// A pixel buffer to draw text into: `w * h` 0x00RRGGBB pixels, top row first.
#[derive(Clone, Copy)]
pub struct Target {
    pub px: *mut u32,
    pub w: i32,
    pub h: i32,
}

/// Draw one line of `text` with its top-left at (x, y) (like GDI TextOut), clipped to `clip`.
pub fn draw(t: Target, clip: (i32, i32, i32, i32), x: f64, y: f64, text: &str, font: &Font, rgb: u32) {
    if text.is_empty() || t.px.is_null() || t.w <= 0 || t.h <= 0 {
        return;
    }
    let (x0, y0, x1, y1) = (clip.0.max(0), clip.1.max(0), clip.2.min(t.w), clip.3.min(t.h));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let ctx = CGContext::create_bitmap_context(
        Some(t.px as *mut c_void),
        t.w as usize,
        t.h as usize,
        8,
        t.w as usize * 4,
        &CGColorSpace::create_device_rgb(),
        kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little,
    );
    let hh = t.h as f64;
    ctx.clip_to_rect(CGRect::new(
        &CGPoint::new(x0 as f64, hh - y1 as f64),
        &CGSize::new((x1 - x0) as f64, (y1 - y0) as f64),
    ));
    ctx.set_should_smooth_fonts(false);
    let c = |s: u32| ((rgb >> s) & 255) as f64 / 255.0;
    ctx.set_rgb_fill_color(c(16), c(8), c(0), 1.0);
    ctx.set_text_position(x, hh - (y + font.ascent));
    font.line(text).draw(&ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_words_with_their_spaces() {
        assert_eq!(split_keep_spaces("a  b c"), vec!["a  ", "b ", "c"]);
        assert!(split_keep_spaces("").is_empty());
    }

    #[test]
    fn wraps_and_draws() {
        let f = Font::new(20.0, false, "Segoe UI");
        assert!(f.height >= 20);
        let w = f.width("hello world");
        assert!(w > 50.0);
        let lines = f.wrap("hello world hello world", w + 2.0);
        assert_eq!(lines, vec!["hello world", "hello world"]);
        let mut px = vec![0u32; 200 * 40];
        draw(Target { px: px.as_mut_ptr(), w: 200, h: 40 }, (0, 0, 200, 40), 4.0, 4.0, "Hi", &f, 0xFFFFFF);
        assert!(px.iter().any(|p| p & 0xFF_FFFF != 0), "text was drawn");
    }
}
