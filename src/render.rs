//! Composites the tiled canvas (plus a floating selection) into the screen cache.
//!
//! Zoom >= 100%: nearest-neighbour (crisp pixels, like Paint).
//! Zoom <  100%: area-averaged ("box") downscaling. Each screen pixel averages exactly the
//! canvas pixels it covers, read from the finest mip level that is at most 2x denser than the
//! screen, so zoomed-out drawings stay sharp instead of blurry or jagged.

use crate::canvas::{avg4, over, Canvas, Tile, WRect, MAX_LEVEL, MIP_OFF, TS, TSH};
use crate::gfx::IRect;

/// Floating selection pixels plus its lazily built mip levels (level 1.. ; level 0 is `buf`).
pub struct Float<'a> {
    pub buf: &'a [u32],
    pub rect: WRect,
    pub mips: &'a [(usize, usize, Vec<u32>)],
}

pub struct Params<'a> {
    pub canvas: &'a Canvas,
    pub ox: f64,
    pub oy: f64,
    pub zoom: f64,
    pub level: u32,
    pub bg: u32,
    /// (line color, spacing in world px)
    pub grid: Option<(u32, i32)>,
    pub floating: Option<Float<'a>>,
}

/// Mip level to sample for a given zoom: the finest level with at most 2 texels per screen pixel.
pub fn mip_level(zoom: f64) -> u32 {
    if zoom >= 1.0 {
        0
    } else {
        (((1.0 / zoom).log2() + 1e-9).floor() as i64).clamp(0, MAX_LEVEL as i64) as u32
    }
}

/// Build mip levels 1..=max_level for an arbitrary-size image (edges padded with transparency).
pub fn build_image_mips(buf: &[u32], w: usize, h: usize, max_level: u32) -> Vec<(usize, usize, Vec<u32>)> {
    let mut out: Vec<(usize, usize, Vec<u32>)> = Vec::new();
    for _ in 0..max_level {
        let (sw, sh, src): (usize, usize, &[u32]) = match out.last() {
            Some((a, b, v)) => (*a, *b, v),
            None => (w, h, buf),
        };
        if sw <= 1 && sh <= 1 {
            break;
        }
        let dw = sw.div_ceil(2);
        let dh = sh.div_ceil(2);
        let mut dst = vec![0u32; dw * dh];
        let at = |x: usize, y: usize| if x < sw && y < sh { src[y * sw + x] } else { 0 };
        for y in 0..dh {
            for x in 0..dw {
                dst[y * dw + x] = avg4(at(2 * x, 2 * y), at(2 * x + 1, 2 * y), at(2 * x, 2 * y + 1), at(2 * x + 1, 2 * y + 1));
            }
        }
        out.push((dw, dh, dst));
    }
    out
}

/// Grid spacing in world pixels that stays readable at the current zoom.
pub fn grid_spacing(zoom: f64) -> i32 {
    let mut s = 32i32;
    while (s as f64) * zoom < 12.0 && s < (1 << 24) {
        s *= 4;
    }
    s
}

#[inline(always)]
fn world_of(s: i32, o: f64, zoom: f64) -> i32 {
    ((s as f64 + 0.5 - o) / zoom).floor() as i32
}

/// Up to 3 texels covered by the interval [u0, u0+f) (f in [1, 2]), with weights summing to 256.
#[derive(Clone, Copy, Default)]
struct Taps {
    g0: i64,
    n: usize,
    w: [u32; 3],
}

fn taps(u0: f64, f: f64) -> Taps {
    let u1 = u0 + f;
    let g0 = u0.floor();
    let mut wf = [0f64; 3];
    let mut n = 0;
    let mut g = g0;
    while g < u1 && n < 3 {
        wf[n] = ((u1.min(g + 1.0) - u0.max(g)).max(0.0)) / f;
        n += 1;
        g += 1.0;
    }
    let mut w = [0u32; 3];
    let mut sum = 0i32;
    let mut big = 0;
    for k in 0..n {
        w[k] = (wf[k] * 256.0).round() as u32;
        sum += w[k] as i32;
        if w[k] > w[big] {
            big = k;
        }
    }
    w[big] = (w[big] as i32 + 256 - sum).max(0) as u32;
    Taps { g0: g0 as i64, n, w }
}

/// Background / grid colors per column, shared by both paths.
fn grid_cols(r: IRect, p: &Params, cwx: &[i32]) -> (u32, u32, Vec<bool>) {
    let bg = p.bg | 0xFF00_0000;
    match p.grid {
        Some((gc, s)) => {
            let mut prev = world_of(r.x0 - 1, p.ox, p.zoom);
            let v = cwx
                .iter()
                .map(|&wx| {
                    let on = wx.div_euclid(s) != prev.div_euclid(s);
                    prev = wx;
                    on
                })
                .collect();
            (bg, gc | 0xFF00_0000, v)
        }
        None => (bg, bg, vec![false; cwx.len()]),
    }
}

fn grid_row(p: &Params, sy: i32) -> bool {
    match p.grid {
        Some((_, s)) => world_of(sy, p.oy, p.zoom).div_euclid(s) != world_of(sy - 1, p.oy, p.zoom).div_euclid(s),
        None => false,
    }
}

/// Run `process(band, y_start, y_end)` over the rows of `r`, split across threads when large.
fn run_bands<F: Fn(&mut [u32], i32, i32) + Sync>(cache: &mut [u32], cw: usize, r: IRect, threads: usize, cost: usize, process: F) {
    let rows = r.h() as usize;
    let slab = &mut cache[r.y0 as usize * cw..r.y1 as usize * cw];
    if threads > 1 && r.w() as usize * rows * cost >= 100_000 {
        let per = rows.div_ceil(threads).max(16);
        std::thread::scope(|s| {
            let pr = &process;
            let mut bands = slab.chunks_mut(per * cw).enumerate();
            let first = bands.next();
            for (bi, band) in bands {
                let ys = r.y0 + (bi * per) as i32;
                let ye = (ys + per as i32).min(r.y1);
                s.spawn(move || pr(band, ys, ye));
            }
            if let Some((_, band)) = first {
                pr(band, r.y0, (r.y0 + per as i32).min(r.y1));
            }
        });
    } else {
        process(slab, r.y0, r.y1);
    }
}

/// Render screen rect `r` into `cache` (row stride `cw`).
pub fn compose(cache: &mut [u32], cw: usize, r: IRect, p: &Params, threads: usize) {
    if r.is_empty() {
        return;
    }
    if p.zoom >= 1.0 {
        compose_nearest(cache, cw, r, p, threads);
    } else {
        compose_box(cache, cw, r, p, threads);
    }
}

fn compose_nearest(cache: &mut [u32], cw: usize, r: IRect, p: &Params, threads: usize) {
    let n = r.w() as usize;
    let cwx: Vec<i32> = (0..n).map(|i| world_of(r.x0 + i as i32, p.ox, p.zoom)).collect();
    let txa = cwx[0] >> TSH;
    let txb = cwx[n - 1] >> TSH;
    let ntx = (txb - txa + 1) as usize;
    let ctile: Vec<u32> = cwx.iter().map(|&wx| ((wx >> TSH) - txa) as u32).collect();
    let ctex: Vec<u32> = cwx.iter().map(|&wx| (wx & (TS - 1)) as u32).collect();
    let (bg, gcolor, gcol) = grid_cols(r, p, &cwx);
    let has_grid = p.grid.is_some();

    run_bands(cache, cw, r, threads, 1, |band: &mut [u32], ys: i32, ye: i32| {
        let mut row_tiles: Vec<Option<&Tile>> = vec![None; ntx];
        let mut cur_ty = i32::MIN;
        let mut any = false;
        for sy in ys..ye {
            let wy = world_of(sy, p.oy, p.zoom);
            let ty = wy >> TSH;
            if ty != cur_ty {
                cur_ty = ty;
                any = false;
                for (j, slot) in row_tiles.iter_mut().enumerate() {
                    *slot = p.canvas.tiles.get(&(txa + j as i32, ty));
                    any |= slot.is_some();
                }
            }
            let ly = ((wy & (TS - 1)) as usize) << TSH;
            let frow = p.floating.as_ref().and_then(|fl| {
                let fr = fl.rect;
                if wy >= fr.y0 && wy < fr.y1 {
                    let fw = fr.w() as usize;
                    let o = (wy - fr.y0) as usize * fw;
                    Some((&fl.buf[o..o + fw], fr.x0, fr.x1))
                } else {
                    None
                }
            });
            let base = (sy - ys) as usize * cw + r.x0 as usize;
            let out = &mut band[base..base + n];
            if !any && frow.is_none() && !has_grid {
                out.fill(p.bg & 0xFF_FFFF);
                continue;
            }
            let rowc = if grid_row(p, sy) { gcolor } else { bg };
            for i in 0..n {
                let mut c = if gcol[i] { gcolor } else { rowc };
                if any {
                    if let Some(t) = row_tiles[ctile[i] as usize] {
                        let v = t.px[ly + ctex[i] as usize];
                        if v != 0 {
                            c = over(v, c);
                        }
                    }
                }
                if let Some((fb, fx0, fx1)) = frow {
                    let wx = cwx[i];
                    if wx >= fx0 && wx < fx1 {
                        let f = fb[(wx - fx0) as usize];
                        if f != 0 {
                            c = over(f, c);
                        }
                    }
                }
                out[i] = c & 0xFF_FFFF;
            }
        }
    });
}

#[inline(always)]
fn texel(t: &Tile, level: u32, sh: u32, off: usize) -> u32 {
    if level == 0 {
        t.px[off]
    } else if t.mips_ok {
        match &t.mips {
            Some(m) => m[MIP_OFF[level as usize] + off],
            None => 0,
        }
    } else {
        let row = off >> sh;
        let col = off & ((1usize << sh) - 1);
        t.px[((row << level) << TSH) + (col << level)]
    }
}

/// Shared, read-only data for building horizontally filtered texel rows.
struct BoxCtx<'a> {
    canvas: &'a Canvas,
    level: u32,
    sh: u32,
    txa: i64,
    ntx: usize,
    n: usize,
    ctaps: &'a [Taps],
    cslot: &'a [u32],
    cidx: &'a [u32],
}

/// Small LRU cache of horizontally filtered texel rows (premultiplied).
struct HRows<'a> {
    keys: [i64; 4],
    stamp: [u64; 4],
    empty: [bool; 4],
    bufs: [Vec<u32>; 4],
    clock: u64,
    tkey: [i64; 2],
    tiles: [Vec<Option<&'a Tile>>; 2],
    tany: [bool; 2],
    tnext: usize,
}

impl<'a> HRows<'a> {
    fn new(n: usize, ntx: usize) -> Self {
        HRows {
            keys: [i64::MIN; 4],
            stamp: [0; 4],
            empty: [true; 4],
            bufs: [vec![0; n], vec![0; n], vec![0; n], vec![0; n]],
            clock: 0,
            tkey: [i64::MIN; 2],
            tiles: [vec![None; ntx], vec![None; ntx]],
            tany: [false; 2],
            tnext: 0,
        }
    }

    fn get(&mut self, gy: i64, cx: &BoxCtx<'a>) -> usize {
        self.clock += 1;
        if let Some(s) = self.keys.iter().position(|&k| k == gy) {
            self.stamp[s] = self.clock;
            return s;
        }
        let s = (0..4).min_by_key(|&i| self.stamp[i]).unwrap();
        self.keys[s] = gy;
        self.stamp[s] = self.clock;
        let ty = gy >> cx.sh;
        let ti = if self.tkey[0] == ty {
            0
        } else if self.tkey[1] == ty {
            1
        } else {
            let t = self.tnext;
            self.tnext ^= 1;
            self.tkey[t] = ty;
            let mut any = false;
            for (j, slot) in self.tiles[t].iter_mut().enumerate() {
                *slot = if ty >= i32::MIN as i64 && ty <= i32::MAX as i64 {
                    cx.canvas.tiles.get(&((cx.txa + j as i64) as i32, ty as i32))
                } else {
                    None
                };
                any |= slot.is_some();
            }
            self.tany[t] = any;
            t
        };
        if !self.tany[ti] {
            self.empty[s] = true;
            return s;
        }
        let row_off = ((gy & ((1i64 << cx.sh) - 1)) as usize) << cx.sh;
        let tiles = &self.tiles[ti];
        let out = &mut self.bufs[s];
        const M: u32 = 0x00FF_00FF;
        let mut nonzero = false;
        for i in 0..cx.n {
            let t = &cx.ctaps[i];
            let mut rb = 0u32;
            let mut ag = 0u32;
            for k in 0..t.n {
                if let Some(tile) = tiles[cx.cslot[i * 3 + k] as usize] {
                    let v = texel(tile, cx.level, cx.sh, row_off + cx.cidx[i * 3 + k] as usize);
                    rb += (v & M) * t.w[k];
                    ag += ((v >> 8) & M) * t.w[k];
                }
            }
            let v = (((rb + 0x0080_0080) >> 8) & M) | ((ag + 0x0080_0080) & 0xFF00_FF00);
            nonzero |= v != 0;
            out[i] = v;
        }
        let _ = cx.ntx;
        self.empty[s] = !nonzero;
        s
    }
}

fn compose_box(cache: &mut [u32], cw: usize, r: IRect, p: &Params, threads: usize) {
    let n = r.w() as usize;
    let level = p.level;
    let sh = TSH - level;
    let lmask = (1i64 << sh) - 1;
    let scale = (1u64 << level) as f64;
    let ts = p.zoom * scale; // screen pixels per texel, in (0.5, 1]
    let f = (1.0 / ts).clamp(1.0, 2.0);

    let ctaps: Vec<Taps> = (0..n).map(|i| taps(((r.x0 + i as i32) as f64 - p.ox) / ts, f)).collect();
    let txa = ctaps[0].g0 >> sh;
    let last = ctaps[n - 1];
    let txb = (last.g0 + last.n as i64 - 1) >> sh;
    let ntx = (txb - txa + 1).max(1) as usize;
    let mut cslot = vec![0u32; n * 3];
    let mut cidx = vec![0u32; n * 3];
    for (i, t) in ctaps.iter().enumerate() {
        for k in 0..t.n {
            let g = t.g0 + k as i64;
            cslot[i * 3 + k] = ((g >> sh) - txa) as u32;
            cidx[i * 3 + k] = (g & lmask) as u32;
        }
    }

    // Floating selection: same area filter on its own mip chain.
    let fl = p.floating.as_ref().filter(|fl| level == 0 || fl.mips.len() >= level as usize);
    let (fimg, fw, fh): (&[u32], i64, i64) = match fl {
        Some(fl) if level == 0 => (fl.buf, fl.rect.w() as i64, fl.rect.h() as i64),
        Some(fl) => {
            let m = &fl.mips[level as usize - 1];
            (&m.2[..], m.0 as i64, m.1 as i64)
        }
        None => (&[][..], 0, 0),
    };
    let fcol: Vec<Taps> = match fl {
        Some(fl) => (0..n).map(|i| taps((((r.x0 + i as i32) as f64 - p.ox) / p.zoom - fl.rect.x0 as f64) / scale, f)).collect(),
        None => Vec::new(),
    };
    let fcol_hit: Vec<bool> = fcol.iter().map(|t| t.g0 + t.n as i64 > 0 && t.g0 < fw).collect();

    let cwx: Vec<i32> = (0..n).map(|i| world_of(r.x0 + i as i32, p.ox, p.zoom)).collect();
    let (bg, gcolor, gcol) = grid_cols(r, p, &cwx);
    let has_grid = p.grid.is_some();
    let cx = BoxCtx { canvas: p.canvas, level, sh, txa, ntx, n, ctaps: &ctaps, cslot: &cslot, cidx: &cidx };

    run_bands(cache, cw, r, threads, 4, |band: &mut [u32], ys: i32, ye: i32| {
        let mut hr = HRows::new(n, ntx);
        const M: u32 = 0x00FF_00FF;
        for sy in ys..ye {
            let rt = taps((sy as f64 - p.oy) / ts, f);
            let mut slots = [0usize; 3];
            for k in 0..rt.n {
                slots[k] = hr.get(rt.g0 + k as i64, &cx);
            }
            let rows_empty = (0..rt.n).all(|k| hr.empty[slots[k]]);
            let frt = fl.map(|fl| taps((((sy as f64 - p.oy) / p.zoom) - fl.rect.y0 as f64) / scale, f));
            let f_on = frt.is_some_and(|t| t.g0 + t.n as i64 > 0 && t.g0 < fh);
            let base = (sy - ys) as usize * cw + r.x0 as usize;
            let out = &mut band[base..base + n];
            if rows_empty && !f_on && !has_grid {
                out.fill(p.bg & 0xFF_FFFF);
                continue;
            }
            let rowc = if grid_row(p, sy) { gcolor } else { bg };
            let (r0, r1, r2) = (&hr.bufs[slots[0]], &hr.bufs[slots[1]], &hr.bufs[slots[2]]);
            let rows = [r0, r1, r2];
            let use_row = [
                rt.n > 0 && !hr.empty[slots[0]],
                rt.n > 1 && !hr.empty[slots[1]],
                rt.n > 2 && !hr.empty[slots[2]],
            ];
            for i in 0..n {
                let mut c = if gcol[i] { gcolor } else { rowc };
                if !rows_empty {
                    let mut rb = 0u32;
                    let mut ag = 0u32;
                    for k in 0..3 {
                        if use_row[k] {
                            let v = rows[k][i];
                            rb += (v & M) * rt.w[k];
                            ag += ((v >> 8) & M) * rt.w[k];
                        }
                    }
                    let v = (((rb + 0x0080_0080) >> 8) & M) | ((ag + 0x0080_0080) & 0xFF00_FF00);
                    if v != 0 {
                        c = over(v, c);
                    }
                }
                if f_on && fcol_hit[i] {
                    let ct = fcol[i];
                    let rt2 = frt.unwrap();
                    let (mut sa, mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32, 0u32);
                    for ky in 0..rt2.n {
                        let gy = rt2.g0 + ky as i64;
                        if gy < 0 || gy >= fh {
                            continue;
                        }
                        let row = &fimg[(gy * fw) as usize..((gy + 1) * fw) as usize];
                        for kx in 0..ct.n {
                            let gx = ct.g0 + kx as i64;
                            if gx < 0 || gx >= fw {
                                continue;
                            }
                            let v = row[gx as usize];
                            if v == 0 {
                                continue;
                            }
                            let w = rt2.w[ky] * ct.w[kx];
                            sa += (v >> 24) * w;
                            sr += ((v >> 16) & 255) * w;
                            sg += ((v >> 8) & 255) * w;
                            sb += (v & 255) * w;
                        }
                    }
                    let q = |s: u32| ((s + 32768) >> 16).min(255);
                    let v = (q(sa) << 24) | (q(sr).min(q(sa)) << 16) | (q(sg).min(q(sa)) << 8) | q(sb).min(q(sa));
                    if v != 0 {
                        c = over(v, c);
                    }
                }
                out[i] = c & 0xFF_FFFF;
            }
        }
    });
}

/// Shift the cache contents by (dx, dy) pixels; returns the exposed strips to re-render.
pub fn scroll(cache: &mut [u32], w: i32, h: i32, dx: i32, dy: i32) -> Vec<IRect> {
    let wu = w as usize;
    let n = (w - dx.abs()) as usize;
    let xs_dst = dx.max(0) as usize;
    let xs_src = (-dx).max(0) as usize;
    if dy >= 0 {
        for y in (dy..h).rev() {
            let src = (y - dy) as usize * wu + xs_src;
            let dst = y as usize * wu + xs_dst;
            cache.copy_within(src..src + n, dst);
        }
    } else {
        for y in 0..(h + dy) {
            let src = (y - dy) as usize * wu + xs_src;
            let dst = y as usize * wu + xs_dst;
            cache.copy_within(src..src + n, dst);
        }
    }
    let mut v = Vec::new();
    if dx > 0 {
        v.push(IRect::new(0, 0, dx, h));
    } else if dx < 0 {
        v.push(IRect::new(w + dx, 0, w, h));
    }
    if dy > 0 {
        v.push(IRect::new(0, 0, w, dy));
    } else if dy < 0 {
        v.push(IRect::new(0, h + dy, w, h));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_sum_to_256() {
        for i in 0..200 {
            let f = 1.0 + i as f64 / 200.0;
            for j in 0..50 {
                let t = taps(j as f64 * 0.37 - 5.0, f);
                assert!(t.n >= 1 && t.n <= 3);
                assert_eq!(t.w.iter().take(t.n).sum::<u32>(), 256);
            }
        }
    }

    #[test]
    fn box_filter_preserves_solid_color() {
        // A solid opaque canvas must render as exactly that color at any zoom-out.
        let mut cv = Canvas::default();
        for ty in -2..3 {
            for tx in -2..3 {
                let mut t = Tile::new();
                t.px.fill(0xFF40_80C0);
                cv.tiles.insert((tx, ty), t);
            }
        }
        for &zoom in &[0.9, 0.69, 0.5, 0.33, 0.2] {
            let level = mip_level(zoom);
            let (a, b, c, d) = WRect::new(-256, -256, 384, 384).tiles();
            cv.ensure_mips(a, b, c, d);
            let p = Params { canvas: &cv, ox: 40.0, oy: 30.0, zoom, level, bg: 0x111111, grid: None, floating: None };
            let (w, h) = (60i32, 40i32);
            let mut cache = vec![0u32; (w * h) as usize];
            compose(&mut cache, w as usize, IRect::new(0, 0, w, h), &p, 1);
            assert!(cache.iter().all(|&c| c == 0x4080C0), "zoom {zoom}: {:06X}", cache[0]);
        }
    }

    #[test]
    fn image_mips_shrink() {
        let buf = vec![0xFFFF_FFFFu32; 5 * 3];
        let m = build_image_mips(&buf, 5, 3, 3);
        assert_eq!((m[0].0, m[0].1), (3, 2));
        assert_eq!(m[0].2[0], 0xFFFF_FFFF);
        assert_eq!((m[1].0, m[1].1), (2, 1));
    }
}
