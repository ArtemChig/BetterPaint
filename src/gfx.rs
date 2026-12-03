//! Screen-space geometry and anti-aliased SDF drawing used for the UI overlays.

use crate::canvas::mul8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IRect {
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        IRect { x0, y0, x1, y1 }
    }
    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn intersect(&self, o: &IRect) -> IRect {
        let r = IRect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1));
        if r.is_empty() {
            IRect::default()
        } else {
            r
        }
    }
    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        IRect::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1))
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    pub fn inflate(&self, d: i32) -> IRect {
        IRect::new(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        FRect { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        let (px, py) = (px as f32 + 0.5, py as f32 + 0.5);
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn to_irect(&self) -> IRect {
        IRect::new(self.x.floor() as i32, self.y.floor() as i32, (self.x + self.w).ceil() as i32, (self.y + self.h).ceil() as i32)
    }
    pub fn inflate(&self, d: f32) -> FRect {
        FRect::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
}

/// Blend opaque `src` (0xRRGGBB) over `dst` with alpha `a` (0..=255).
#[inline(always)]
pub fn lerp_rgb(dst: u32, src: u32, a: u32) -> u32 {
    mul8(src & 0xFF_FFFF, a) + mul8(dst & 0xFF_FFFF, 255 - a)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let i = h.floor();
    let f = h - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let c = |x: f32| ((x.clamp(0.0, 1.0) * 255.0) + 0.5) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

pub fn rgb_to_hsv(c: u32) -> (f32, f32, f32) {
    let r = ((c >> 16) & 255) as f32 / 255.0;
    let g = ((c >> 8) & 255) as f32 / 255.0;
    let b = (c & 255) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

pub fn sd_rrect(px: f32, py: f32, r: FRect, rad: f32) -> f32 {
    let hw = r.w * 0.5;
    let hh = r.h * 0.5;
    let rad = rad.min(hw).min(hh);
    let qx = (px - r.cx()).abs() - hw + rad;
    let qy = (py - r.cy()).abs() - hh + rad;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

pub fn sd_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (ex, ey) = (bx - ax, by - ay);
    let (dx, dy) = (px - ax, py - ay);
    let ee = ex * ex + ey * ey;
    let t = if ee > 0.0 { ((dx * ex + dy * ey) / ee).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (dx - t * ex, dy - t * ey);
    (qx * qx + qy * qy).sqrt()
}

/// Draws into a raw 0x00RRGGBB framebuffer, clipped to `clip`.
pub struct Painter {
    buf: *mut u32,
    w: i32,
    clip: IRect,
}

impl Painter {
    /// # Safety
    /// `buf` must point to `w * h` valid pixels for the painter's lifetime.
    pub unsafe fn new(buf: *mut u32, w: i32, h: i32, clip: IRect) -> Self {
        Painter { buf, w, clip: clip.intersect(&IRect::new(0, 0, w, h)) }
    }

    #[inline(always)]
    pub fn blend(&mut self, x: i32, y: i32, c: u32, a: u32) {
        if !self.clip.contains(x, y) || a == 0 {
            return;
        }
        unsafe {
            let p = self.buf.add((y * self.w + x) as usize);
            *p = if a >= 255 { c } else { lerp_rgb(*p, c, a) };
        }
    }

    pub fn fill_rect(&mut self, r: IRect, c: u32, a: u32) {
        let r = r.intersect(&self.clip);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                self.blend(x, y, c, a);
            }
        }
    }

    fn bbox(&self, bb: FRect) -> IRect {
        bb.inflate(1.0).to_irect().intersect(&self.clip)
    }

    /// Fill where `f` (signed distance) is negative, with 1px anti-aliasing.
    pub fn sdf<F: Fn(f32, f32) -> f32>(&mut self, bb: FRect, c: u32, alpha: f32, f: F) {
        let r = self.bbox(bb);
        for y in r.y0..r.y1 {
            let py = y as f32 + 0.5;
            for x in r.x0..r.x1 {
                let d = f(x as f32 + 0.5, py);
                let cov = (0.5 - d).clamp(0.0, 1.0) * alpha;
                if cov > 0.0 {
                    self.blend(x, y, c, (cov * 255.0 + 0.5) as u32);
                }
            }
        }
    }

    /// Soft falloff outside the shape (for shadows).
    pub fn sdf_soft<F: Fn(f32, f32) -> f32>(&mut self, bb: FRect, c: u32, alpha: f32, soft: f32, f: F) {
        let r = self.bbox(bb.inflate(soft));
        for y in r.y0..r.y1 {
            let py = y as f32 + 0.5;
            for x in r.x0..r.x1 {
                let d = f(x as f32 + 0.5, py);
                let k = if d <= 0.0 { 1.0 } else { (1.0 - d / soft).max(0.0) };
                let cov = k * k * alpha;
                if cov > 0.003 {
                    self.blend(x, y, c, (cov * 255.0 + 0.5) as u32);
                }
            }
        }
    }

    /// Like `sdf`, but the closure also returns the color at each pixel.
    pub fn sdf_rgb<F: Fn(f32, f32) -> (f32, u32)>(&mut self, bb: FRect, alpha: f32, f: F) {
        let r = self.bbox(bb);
        for y in r.y0..r.y1 {
            let py = y as f32 + 0.5;
            for x in r.x0..r.x1 {
                let (d, c) = f(x as f32 + 0.5, py);
                let cov = (0.5 - d).clamp(0.0, 1.0) * alpha;
                if cov > 0.0 {
                    self.blend(x, y, c, (cov * 255.0 + 0.5) as u32);
                }
            }
        }
    }

    pub fn rrect(&mut self, r: FRect, rad: f32, c: u32, alpha: f32) {
        self.sdf(r, c, alpha, |x, y| sd_rrect(x, y, r, rad));
    }

    pub fn rrect_stroke(&mut self, r: FRect, rad: f32, width: f32, c: u32, alpha: f32) {
        let hw = width * 0.5;
        self.sdf(r.inflate(hw), c, alpha, |x, y| sd_rrect(x, y, r, rad).abs() - hw);
    }

    pub fn shadow(&mut self, r: FRect, rad: f32, soft: f32, alpha: f32) {
        self.sdf_soft(r, 0x000000, alpha, soft, |x, y| sd_rrect(x, y, r, rad));
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: u32, alpha: f32) {
        let bb = FRect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0);
        self.sdf(bb, c, alpha, |x, y| ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() - rad);
    }

    pub fn ring(&mut self, cx: f32, cy: f32, rad: f32, width: f32, c: u32, alpha: f32) {
        let o = rad + width;
        let bb = FRect::new(cx - o, cy - o, o * 2.0, o * 2.0);
        let hw = width * 0.5;
        self.sdf(bb, c, alpha, |x, y| (((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() - rad).abs() - hw);
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: u32, alpha: f32) {
        self.polyline(&[a, b], width, c, alpha);
    }

    /// Draw a premultiplied ARGB image scaled into `dest` (bilinear), clipped to `clip_to` and
    /// rounded by `radius`.
    pub fn image(&mut self, px: &[u32], iw: i32, ih: i32, dest: FRect, radius: f32) {
        if iw <= 0 || ih <= 0 || dest.w <= 0.0 || dest.h <= 0.0 {
            return;
        }
        let r = self.bbox(dest).intersect(&dest.to_irect());
        let (sx, sy) = (iw as f32 / dest.w, ih as f32 / dest.h);
        let at = |x: i32, y: i32| px[(y.clamp(0, ih - 1) * iw + x.clamp(0, iw - 1)) as usize];
        for y in r.y0..r.y1 {
            let fy = (y as f32 + 0.5 - dest.y) * sy - 0.5;
            let y0 = fy.floor();
            let ty = ((fy - y0) * 256.0) as u32;
            for x in r.x0..r.x1 {
                let cov = (0.5 - sd_rrect(x as f32 + 0.5, y as f32 + 0.5, dest, radius)).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let fx = (x as f32 + 0.5 - dest.x) * sx - 0.5;
                let x0 = fx.floor();
                let tx = ((fx - x0) * 256.0) as u32;
                let (xi, yi) = (x0 as i32, y0 as i32);
                let lerp = |a: u32, b: u32, t: u32| -> u32 {
                    let mut o = 0;
                    for s in [0, 8, 16, 24] {
                        let (ca, cb) = ((a >> s) & 255, (b >> s) & 255);
                        o |= ((ca * (256 - t) + cb * t) >> 8) << s;
                    }
                    o
                };
                let top = lerp(at(xi, yi), at(xi + 1, yi), tx);
                let bot = lerp(at(xi, yi + 1), at(xi + 1, yi + 1), tx);
                let p = lerp(top, bot, ty);
                let a = ((p >> 24) as f32 * cov) as u32;
                if a == 0 {
                    continue;
                }
                // un-premultiply for the opaque framebuffer blend
                let pa = (p >> 24).max(1);
                let un = |c: u32| ((c * 255 + pa / 2) / pa).min(255);
                let rgb = (un((p >> 16) & 255) << 16) | (un((p >> 8) & 255) << 8) | un(p & 255);
                self.blend(x, y, rgb, a.min(255));
            }
        }
    }

    /// Polyline drawn as a single shape (no double blending at the joints).
    pub fn polyline(&mut self, pts: &[(f32, f32)], width: f32, c: u32, alpha: f32) {
        if pts.is_empty() {
            return;
        }
        let hw = width * 0.5;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let bb = FRect::new(x0 - hw, y0 - hw, x1 - x0 + width, y1 - y0 + width);
        self.sdf(bb, c, alpha, |x, y| {
            let mut d = f32::MAX;
            if pts.len() == 1 {
                d = sd_seg(x, y, pts[0].0, pts[0].1, pts[0].0, pts[0].1);
            }
            for s in pts.windows(2) {
                d = d.min(sd_seg(x, y, s[0].0, s[0].1, s[1].0, s[1].1));
            }
            d - hw
        });
    }
}
