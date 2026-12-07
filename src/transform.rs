//! Free Transform (Ctrl+T): move, scale, rotate and flip a floating selection, like Photoshop.
//!
//! The original pixels are kept and every change re-renders from them, so dragging back and
//! forth never blurs the image. Flips and quarter turns at 100% are pixel-exact.

use crate::canvas::WRect;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Where the source image ends up: its center moves to (cx, cy), it is scaled by (sx, sy)
/// (negative = mirrored), then rotated clockwise on screen by `angle` radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub cx: f64,
    pub cy: f64,
    pub sx: f64,
    pub sy: f64,
    pub angle: f64,
}

/// What a drag on the transform box does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Handle {
    /// A corner (both -1/1) or edge (one of them 0) handle.
    Scale(i8, i8),
    Move,
    Rotate,
}

/// The eight handles: corners first (they win when handles overlap on a tiny box).
pub const HANDLES: [(i8, i8); 8] = [(-1, -1), (1, -1), (1, 1), (-1, 1), (0, -1), (1, 0), (0, 1), (-1, 0)];

impl Xform {
    /// No change to a `w` x `h` image whose top-left is at (x0, y0).
    pub fn identity(x0: i32, y0: i32, w: i32, h: i32) -> Xform {
        Xform { cx: x0 as f64 + w as f64 / 2.0, cy: y0 as f64 + h as f64 / 2.0, sx: 1.0, sy: 1.0, angle: 0.0 }
    }

    fn rot(&self, x: f64, y: f64) -> (f64, f64) {
        let (s, c) = self.angle.sin_cos();
        (c * x - s * y, s * x + c * y)
    }

    fn unrot(&self, x: f64, y: f64) -> (f64, f64) {
        let (s, c) = self.angle.sin_cos();
        (c * x + s * y, -s * x + c * y)
    }

    /// World position of a point on the source given as fractions of its half size:
    /// (-1, -1) is the top-left corner, (0, 0) the center, (1, 0) the middle of the right edge.
    pub fn point(&self, w: i32, h: i32, fx: f64, fy: f64) -> (f64, f64) {
        let (x, y) = self.rot(fx * w as f64 / 2.0 * self.sx, fy * h as f64 / 2.0 * self.sy);
        (self.cx + x, self.cy + y)
    }

    /// The four corners in world coordinates (top-left, top-right, bottom-right, bottom-left
    /// of the source image).
    pub fn corners(&self, w: i32, h: i32) -> [(f64, f64); 4] {
        [self.point(w, h, -1.0, -1.0), self.point(w, h, 1.0, -1.0), self.point(w, h, 1.0, 1.0), self.point(w, h, -1.0, 1.0)]
    }

    /// Is the world point inside the transformed image?
    pub fn contains(&self, w: i32, h: i32, p: (f64, f64)) -> bool {
        let (x, y) = self.unrot(p.0 - self.cx, p.1 - self.cy);
        x.abs() <= (w as f64 * self.sx).abs() / 2.0 && y.abs() <= (h as f64 * self.sy).abs() / 2.0
    }

    /// The pixels the transformed image covers.
    pub fn bounds(&self, w: i32, h: i32) -> WRect {
        if let Some(q) = self.quarter() {
            let (bw, bh) = if q % 2 == 1 { (h, w) } else { (w, h) };
            let x0 = (self.cx - bw as f64 / 2.0).round() as i32;
            let y0 = (self.cy - bh as f64 / 2.0).round() as i32;
            return WRect::new(x0, y0, x0 + bw, y0 + bh);
        }
        let c = self.corners(w, h);
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (x, y) in c {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let r = WRect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
        if r.is_empty() {
            WRect::new(r.x0, r.y0, r.x0 + 1, r.y0 + 1)
        } else {
            r
        }
    }

    /// Quarter turns (0..4) when this is a lossless pixel shuffle: 100% size, maybe mirrored,
    /// rotated by a multiple of 90 degrees.
    pub fn quarter(&self) -> Option<u32> {
        let k = (self.angle / FRAC_PI_2).round();
        let exact = (self.angle - k * FRAC_PI_2).abs() < 1e-6 && (self.sx.abs() - 1.0).abs() < 1e-9 && (self.sy.abs() - 1.0).abs() < 1e-9;
        exact.then(|| (k as i64).rem_euclid(4) as u32)
    }

    /// Size of the result in pixels and the angle in degrees (-180, 180], for the info pill.
    pub fn info(&self, w: i32, h: i32) -> (i32, i32, i32) {
        let mut deg = self.angle.to_degrees() % 360.0;
        if deg > 180.0 {
            deg -= 360.0;
        } else if deg <= -180.0 {
            deg += 360.0;
        }
        ((w as f64 * self.sx).abs().round() as i32, (h as f64 * self.sy).abs().round() as i32, deg.round() as i32)
    }

    pub fn flip_h(&mut self) {
        // Mirror left-right on screen, whatever the rotation: mirror the local x axis and
        // reverse the turn.
        self.sx = -self.sx;
        self.angle = -self.angle;
    }

    pub fn flip_v(&mut self) {
        self.sy = -self.sy;
        self.angle = -self.angle;
    }

    pub fn turn(&mut self, quarters: i32) {
        self.angle = (self.angle + quarters as f64 * FRAC_PI_2).rem_euclid(TAU);
    }
}

/// The result of dragging handle `h` of a `w` x `h` image from where transform `start` had
/// it, with the mouse now at `m` (world). Corners keep the proportions unless `free`;
/// `from_center` scales around the middle instead of the opposite side (Alt in Photoshop).
pub fn drag_scale(start: &Xform, w: i32, h: i32, handle: (i8, i8), m: (f64, f64), free: bool, from_center: bool) -> Xform {
    let (hx, hy) = (handle.0 as f64, handle.1 as f64);
    let half = (w as f64 * start.sx / 2.0, h as f64 * start.sy / 2.0);
    let anchor_local = if from_center { (0.0, 0.0) } else { (-hx * half.0, -hy * half.1) };
    let (ax, ay) = start.rot(anchor_local.0, anchor_local.1);
    let anchor = (start.cx + ax, start.cy + ay);
    let d = start.unrot(m.0 - anchor.0, m.1 - anchor.1);
    // From the anchor to the handle, at the start of the drag (box frame).
    let v0 = (hx * half.0 - anchor_local.0, hy * half.1 - anchor_local.1);
    let mut t = *start;
    if hx != 0.0 && hy != 0.0 && !free {
        let len2 = v0.0 * v0.0 + v0.1 * v0.1;
        let k = if len2 > 0.0 { (d.0 * v0.0 + d.1 * v0.1) / len2 } else { 1.0 };
        t.sx = start.sx * k;
        t.sy = start.sy * k;
    } else {
        if hx != 0.0 && v0.0 != 0.0 {
            t.sx = start.sx * d.0 / v0.0;
        }
        if hy != 0.0 && v0.1 != 0.0 {
            t.sy = start.sy * d.1 / v0.1;
        }
    }
    // Never thinner than a pixel.
    let min = |s: f64, n: i32| if (s * n as f64).abs() < 1.0 { (if s < 0.0 { -1.0 } else { 1.0 }) / n.max(1) as f64 } else { s };
    t.sx = min(t.sx, w);
    t.sy = min(t.sy, h);
    if !from_center {
        let (ox, oy) = t.rot(hx * w as f64 * t.sx / 2.0, hy * h as f64 * t.sy / 2.0);
        t.cx = anchor.0 + ox;
        t.cy = anchor.1 + oy;
    }
    t
}

/// Rotate by how far the mouse went around the center since `m0`; `snap` = 15-degree steps.
pub fn drag_rotate(start: &Xform, m0: (f64, f64), m: (f64, f64), snap: bool) -> Xform {
    let a0 = (m0.1 - start.cy).atan2(m0.0 - start.cx);
    let a1 = (m.1 - start.cy).atan2(m.0 - start.cx);
    let mut t = *start;
    t.angle = (start.angle + a1 - a0).rem_euclid(TAU);
    if snap {
        let step = PI / 12.0;
        t.angle = ((t.angle / step).round() * step).rem_euclid(TAU);
    }
    t
}

/// The image being transformed (premultiplied ARGB), with downscaled copies for shrinking.
pub struct Source {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    mips: Vec<(usize, usize, Vec<u32>)>,
}

impl Source {
    pub fn new(w: i32, h: i32, px: Vec<u32>) -> Source {
        Source { w, h, px, mips: Vec::new() }
    }

    fn level(&mut self, level: u32) -> (usize, usize, &[u32]) {
        if level == 0 {
            return (self.w as usize, self.h as usize, &self.px);
        }
        if self.mips.len() < level as usize {
            self.mips = crate::render::build_image_mips(&self.px, self.w as usize, self.h as usize, level);
        }
        let i = (level as usize).min(self.mips.len()) - 1;
        let (w, h, v) = &self.mips[i];
        (*w, *h, v)
    }
}

/// Premultiplied bilinear sample at (x, y) in pixel-center coordinates; transparent outside.
#[inline]
fn sample(px: &[u32], w: usize, h: usize, x: f64, y: f64) -> u32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (ix, iy) = (xf as isize, yf as isize);
    if ix < -1 || iy < -1 || ix >= w as isize || iy >= h as isize {
        return 0;
    }
    let at = |xx: isize, yy: isize| if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h { px[yy as usize * w + xx as usize] } else { 0 };
    let (a, b, c, d) = (at(ix, iy), at(ix + 1, iy), at(ix, iy + 1), at(ix + 1, iy + 1));
    if a == b && b == c && c == d {
        return a;
    }
    let fx = ((x - xf) * 256.0) as u32;
    let fy = ((y - yf) * 256.0) as u32;
    let (wa, wb, wc, wd) = ((256 - fx) * (256 - fy), fx * (256 - fy), (256 - fx) * fy, fx * fy);
    let mut out = 0u32;
    for sh in [0u32, 8, 16, 24] {
        let ch = |p: u32| (p >> sh) & 255;
        let v = (ch(a) * wa + ch(b) * wb + ch(c) * wc + ch(d) * wd + 32768) >> 16;
        out |= v.min(255) << sh;
    }
    out
}

/// Render the transformed image: where it goes (whole pixels) and its pixels.
pub fn render(src: &mut Source, t: &Xform, threads: usize) -> (WRect, Vec<u32>) {
    let (sw, sh) = (src.w, src.h);
    let r = t.bounds(sw, sh);
    let (w, h) = (r.w() as usize, r.h() as usize);
    let mut out = vec![0u32; w * h];
    if w == 0 || h == 0 || sw <= 0 || sh <= 0 {
        return (r, out);
    }
    if let Some(q) = t.quarter() {
        // Lossless: every output pixel is exactly one source pixel.
        let (fx, fy) = (t.sx.signum(), t.sy.signum());
        for j in 0..h {
            for i in 0..w {
                let (px, py) = (i as f64 + 0.5 - w as f64 / 2.0, j as f64 + 0.5 - h as f64 / 2.0);
                let (lx, ly) = match q {
                    0 => (px, py),
                    1 => (py, -px),
                    2 => (-px, -py),
                    _ => (-py, px),
                };
                let si = (lx * fx + sw as f64 / 2.0 - 0.5).round() as i32;
                let sj = (ly * fy + sh as f64 / 2.0 - 0.5).round() as i32;
                if si >= 0 && sj >= 0 && si < sw && sj < sh {
                    out[j * w + i] = src.px[(sj * sw + si) as usize];
                }
            }
        }
        return (r, out);
    }
    // Shrinking a lot: sample a box-filtered copy so it doesn't sparkle.
    let shrink = t.sx.abs().min(t.sy.abs());
    let level = if shrink < 0.5 { ((1.0 / shrink).log2().floor() as u32).min(12) } else { 0 };
    let f = (1u32 << level) as f64;
    let (lw, lh, lpx) = src.level(level);
    let (s, c) = t.angle.sin_cos();
    let (half_w, half_h) = (sw as f64 / 2.0, sh as f64 / 2.0);
    let rows_per = h.div_ceil(threads.clamp(1, 16)).max(16);
    std::thread::scope(|scope| {
        for (chunk_i, chunk) in out.chunks_mut(rows_per * w).enumerate() {
            scope.spawn(move || {
                for (k, row) in chunk.chunks_mut(w).enumerate() {
                    let j = chunk_i * rows_per + k;
                    let py = r.y0 as f64 + j as f64 + 0.5 - t.cy;
                    for (i, o) in row.iter_mut().enumerate() {
                        let px = r.x0 as f64 + i as f64 + 0.5 - t.cx;
                        let u = (c * px + s * py) / t.sx;
                        let v = (-s * px + c * py) / t.sy;
                        *o = sample(lpx, lw, lh, (u + half_w) / f - 0.5, (v + half_h) / f - 0.5);
                    }
                }
            });
        }
    });
    (r, out)
}

/// A curved double arrow (the rotate cursor), `size` x `size` straight ARGB pixels.
pub fn rotate_cursor_pixels(size: i32) -> Vec<u32> {
    let s = size as f32 / 24.0;
    let (cx, cy, rad) = (12.0 * s, 12.5 * s, 7.0 * s);
    // An arc over the top, from lower left to lower right, with arrowheads at both ends.
    let mut pts: Vec<(f32, f32)> = Vec::new();
    let (a0, a1) = (150f32.to_radians(), 390f32.to_radians());
    for i in 0..=24 {
        let a = a0 + (a1 - a0) * i as f32 / 24.0;
        pts.push((cx + rad * a.cos(), cy - rad * a.sin()));
    }
    let mut segs: Vec<((f32, f32), (f32, f32))> = pts.windows(2).map(|p| (p[0], p[1])).collect();
    let head = 4.0 * s;
    for (tip, prev) in [(pts[0], pts[1]), (pts[pts.len() - 1], pts[pts.len() - 2])] {
        let (dx, dy) = (tip.0 - prev.0, tip.1 - prev.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (ux, uy) = (dx / len, dy / len);
        for side in [-1.0f32, 1.0] {
            let (bx, by) = (-ux * 0.7 + side * -uy * 0.7, -uy * 0.7 + side * ux * 0.7);
            segs.push((tip, (tip.0 + bx * head, tip.1 + by * head)));
        }
    }
    let mut out = vec![0u32; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = segs.iter().map(|(a, b)| crate::gfx::sd_seg(fx, fy, a.0, a.1, b.0, b.1)).fold(f32::MAX, f32::min);
            let core = (0.75 * s.max(1.0) + 0.5 - d).clamp(0.0, 1.0);
            let halo = ((1.9 * s.max(1.0) + 0.5 - d).clamp(0.0, 1.0)) * 0.75;
            let a = core + halo * (1.0 - core);
            if a > 0.0 {
                let lum = ((255.0 * core / a).round() as u32).min(255);
                out[(y * size + x) as usize] = (((a * 255.0).round() as u32) << 24) | (lum << 16) | (lum << 8) | lum;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: i32, h: i32) -> Source {
        Source::new(w, h, (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect())
    }

    #[test]
    fn identity_and_flips_are_exact() {
        let mut s = img(3, 2);
        let t = Xform::identity(10, 20, 3, 2);
        let (r, px) = render(&mut s, &t, 2);
        assert_eq!(r, WRect::new(10, 20, 13, 22));
        assert_eq!(px, s.px);
        let mut f = t;
        f.flip_h();
        let (r2, px2) = render(&mut s, &f, 2);
        assert_eq!(r2, r);
        assert_eq!(&px2[0..3], &[s.px[2], s.px[1], s.px[0]], "mirrored left-right");
        let mut v = t;
        v.flip_v();
        let (_, px3) = render(&mut s, &v, 2);
        assert_eq!(&px3[0..3], &s.px[3..6], "mirrored top-bottom");
    }

    #[test]
    fn quarter_turn_clockwise() {
        // 3x2 image:  0 1 2      turned clockwise:  3 0
        //             3 4 5                         4 1
        //                                           5 2
        let mut s = img(3, 2);
        let mut t = Xform::identity(0, 0, 3, 2);
        t.turn(1);
        let (r, px) = render(&mut s, &t, 1);
        assert_eq!((r.w(), r.h()), (2, 3));
        let ids: Vec<u32> = px.iter().map(|p| p & 0xFF).collect();
        assert_eq!(ids, vec![3, 0, 4, 1, 5, 2]);
        // Four turns get back to the start, in the same place.
        let mut back = t;
        for _ in 0..3 {
            back.turn(1);
        }
        let (r4, px4) = render(&mut s, &back, 1);
        assert_eq!(r4, WRect::new(0, 0, 3, 2));
        assert_eq!(px4, s.px);
    }

    #[test]
    fn corner_drag_keeps_the_opposite_corner_and_proportions() {
        let t = Xform::identity(0, 0, 100, 50);
        // Drag the bottom-right corner to (200, 60): proportional by default.
        let s = drag_scale(&t, 100, 50, (1, 1), (200.0, 60.0), false, false);
        let c = s.corners(100, 50);
        assert!((c[0].0).abs() < 1e-9 && (c[0].1).abs() < 1e-9, "top-left stays put: {:?}", c[0]);
        assert!((s.sx - s.sy).abs() < 1e-9, "same scale on both axes");
        // Free (Shift): exactly where the mouse is.
        let f = drag_scale(&t, 100, 50, (1, 1), (200.0, 60.0), true, false);
        let c = f.corners(100, 50);
        assert!((c[2].0 - 200.0).abs() < 1e-9 && (c[2].1 - 60.0).abs() < 1e-9);
        // Edge handle: only that axis.
        let e = drag_scale(&t, 100, 50, (1, 0), (150.0, 999.0), false, false);
        assert!((e.sx - 1.5).abs() < 1e-9 && (e.sy - 1.0).abs() < 1e-9);
        assert!((e.corners(100, 50)[0].0).abs() < 1e-9, "left edge stays put");
        // Dragging past the opposite side mirrors it.
        let m = drag_scale(&t, 100, 50, (1, 0), (-50.0, 0.0), false, false);
        assert!(m.sx < 0.0);
        // From the center (Alt): the center stays.
        let a = drag_scale(&t, 100, 50, (1, 1), (150.0, 100.0), true, true);
        assert!((a.cx - 50.0).abs() < 1e-9 && (a.sx - 2.0).abs() < 1e-9 && (a.sy - 3.0).abs() < 1e-9);
    }

    #[test]
    fn rotate_and_snap() {
        let t = Xform::identity(-50, -50, 100, 100);
        let r = drag_rotate(&t, (100.0, 0.0), (0.0, 100.0), false);
        assert!((r.angle - FRAC_PI_2).abs() < 1e-9, "a quarter turn clockwise on screen");
        let s = drag_rotate(&t, (100.0, 0.0), (100.0, 30.0), true);
        assert!((s.angle - PI / 12.0).abs() < 1e-9, "snaps to 15 degrees");
        assert_eq!(r.info(100, 100), (100, 100, 90));
    }

    #[test]
    fn rotated_render_covers_the_turned_box() {
        let mut s = Source::new(40, 20, vec![0xFFFF_FFFF; 800]);
        let mut t = Xform::identity(0, 0, 40, 20);
        t.angle = 30f64.to_radians();
        let (r, px) = render(&mut s, &t, 4);
        assert!(r.w() > 40 && r.h() > 20);
        let center = px[(r.h() / 2 * r.w() + r.w() / 2) as usize];
        assert_eq!(center, 0xFFFF_FFFF, "solid in the middle");
        assert_eq!(px[0], 0, "transparent in the corner of the bounds");
        assert!(t.contains(40, 20, (t.cx, t.cy)));
        // Shrinking to a tenth uses a filtered copy and still covers its box.
        let mut small = t;
        small.angle = 0.0;
        small.sx = 0.1;
        small.sy = 0.1;
        let (r2, px2) = render(&mut s, &small, 2);
        assert_eq!((r2.w(), r2.h()), (4, 2));
        assert!(px2.iter().all(|p| p >> 24 > 150), "{px2:x?}");
    }

    #[test]
    fn rotate_cursor_has_a_shape() {
        let px = rotate_cursor_pixels(24);
        assert!(px.iter().filter(|p| **p >> 24 > 128).count() > 40);
    }
}
