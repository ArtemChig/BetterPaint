//! Infinite tiled raster canvas.
//!
//! Pixels are premultiplied ARGB packed in a u32 (0xAARRGGBB). The canvas is a sparse
//! map of 128x128 tiles; tiles only exist where something was drawn, so the canvas is
//! effectively unbounded and starts fully transparent.

use std::collections::HashMap;

pub const TS: i32 = 128;
pub const TSH: u32 = 7;
pub const TN: usize = (TS * TS) as usize;
pub const MAX_LEVEL: u32 = 7;
pub const MIP_LEN: usize = 5461;
/// Offset of mip level L (1..=7) inside a tile's mip buffer.
pub const MIP_OFF: [usize; 8] = [0, 0, 4096, 5120, 5376, 5440, 5456, 5460];

pub type Key = (i32, i32);

/// Multiply all four 8-bit channels of `c` by `m / 255`.
#[inline(always)]
pub fn mul8(c: u32, m: u32) -> u32 {
    let mut rb = (c & 0x00FF_00FF) * m + 0x0080_0080;
    rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let mut ag = ((c >> 8) & 0x00FF_00FF) * m + 0x0080_0080;
    ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    rb | ag
}

/// Premultiplied source-over.
#[inline(always)]
pub fn over(src: u32, dst: u32) -> u32 {
    src + mul8(dst, 255 - (src >> 24))
}

#[inline(always)]
pub fn avg4(a: u32, b: u32, c: u32, d: u32) -> u32 {
    const M: u32 = 0x00FF_00FF;
    let rb = (a & M) + (b & M) + (c & M) + (d & M);
    let ag = ((a >> 8) & M) + ((b >> 8) & M) + ((c >> 8) & M) + ((d >> 8) & M);
    (((rb + 0x0002_0002) >> 2) & M) | ((((ag + 0x0002_0002) >> 2) & M) << 8)
}

/// Half-open integer rectangle in world pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct WRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl WRect {
    pub const EMPTY: WRect = WRect { x0: 0, y0: 0, x1: 0, y1: 0 };
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        WRect { x0, y0, x1, y1 }
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }
    pub fn union(&self, o: &WRect) -> WRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        WRect::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1))
    }
    pub fn intersect(&self, o: &WRect) -> WRect {
        let r = WRect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1));
        if r.is_empty() {
            WRect::EMPTY
        } else {
            r
        }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    pub fn offset(&self, dx: i32, dy: i32) -> WRect {
        WRect::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }
    /// Inclusive tile index range (tx0, ty0, tx1, ty1).
    pub fn tiles(&self) -> (i32, i32, i32, i32) {
        (self.x0 >> TSH, self.y0 >> TSH, (self.x1 - 1) >> TSH, (self.y1 - 1) >> TSH)
    }
}

#[inline]
pub fn tile_rect(tx: i32, ty: i32) -> WRect {
    WRect::new(tx * TS, ty * TS, tx * TS + TS, ty * TS + TS)
}

pub struct Tile {
    pub px: Box<[u32]>,
    pub mips: Option<Box<[u32]>>,
    pub mips_ok: bool,
}

impl Tile {
    pub fn new() -> Self {
        Tile { px: vec![0u32; TN].into_boxed_slice(), mips: None, mips_ok: false }
    }
    pub fn from_px(px: Box<[u32]>) -> Self {
        Tile { px, mips: None, mips_ok: false }
    }
    pub fn is_empty(&self) -> bool {
        self.px.iter().all(|&p| p == 0)
    }
    pub fn build_mips(&mut self) {
        if self.mips_ok {
            return;
        }
        let Tile { px, mips, mips_ok } = self;
        let m = mips.get_or_insert_with(|| vec![0u32; MIP_LEN].into_boxed_slice());
        downsample(px, 128, &mut m[0..4096]);
        for l in 2..=MAX_LEVEL as usize {
            let sw = 128usize >> (l - 1);
            let (a, b) = m.split_at_mut(MIP_OFF[l]);
            let src = &a[MIP_OFF[l - 1]..MIP_OFF[l - 1] + sw * sw];
            let dw = sw / 2;
            downsample(src, sw, &mut b[..dw * dw]);
        }
        *mips_ok = true;
    }
}

fn downsample(src: &[u32], sw: usize, dst: &mut [u32]) {
    let dw = sw / 2;
    for y in 0..dw {
        let r0 = 2 * y * sw;
        let r1 = r0 + sw;
        for x in 0..dw {
            let i = 2 * x;
            dst[y * dw + x] = avg4(src[r0 + i], src[r0 + i + 1], src[r1 + i], src[r1 + i + 1]);
        }
    }
}

/// Records the original content of every tile touched by an edit, for undo.
#[derive(Default)]
pub struct Txn {
    pub orig: HashMap<Key, Option<Box<[u32]>>>,
}

pub type Snapshot = Option<Box<[u32]>>; // compressed tile content, None = empty tile

pub struct UndoEntry {
    pub id: u64,
    pub tiles: Vec<(Key, Snapshot)>,
    pub bytes: usize,
}

pub fn snapshot_bytes(tiles: &[(Key, Snapshot)]) -> usize {
    tiles.iter().map(|(_, s)| 48 + s.as_ref().map_or(0, |b| b.len() * 4)).sum()
}

/// Zero-run compression: [zeros, literal_count, literals...]*
pub fn compress(px: &[u32]) -> Box<[u32]> {
    let mut out = Vec::with_capacity(64);
    let n = px.len();
    let mut i = 0;
    while i < n {
        let z0 = i;
        while i < n && px[i] == 0 {
            i += 1;
        }
        let zeros = i - z0;
        let l0 = i;
        while i < n && px[i] != 0 {
            i += 1;
        }
        out.push(zeros as u32);
        out.push((i - l0) as u32);
        out.extend_from_slice(&px[l0..i]);
    }
    out.into_boxed_slice()
}

pub fn decompress(c: &[u32]) -> Box<[u32]> {
    let mut out = vec![0u32; TN];
    let mut i = 0usize;
    let mut j = 0usize;
    while j + 1 < c.len() {
        let z = c[j] as usize;
        let l = c[j + 1] as usize;
        j += 2;
        i += z;
        out[i..i + l].copy_from_slice(&c[j..j + l]);
        i += l;
        j += l;
    }
    out.into_boxed_slice()
}

#[derive(Default)]
pub struct Canvas {
    pub tiles: HashMap<Key, Tile>,
}

impl Canvas {
    /// Get a tile for modification, recording its original content in `txn` first.
    pub fn touch<'a>(tiles: &'a mut HashMap<Key, Tile>, txn: &mut Txn, k: Key) -> &'a mut Tile {
        txn.orig.entry(k).or_insert_with(|| tiles.get(&k).map(|t| t.px.clone()));
        let t = tiles.entry(k).or_insert_with(Tile::new);
        t.mips_ok = false;
        t
    }

    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        match self.tiles.get(&(x >> TSH, y >> TSH)) {
            Some(t) => t.px[(((y & (TS - 1)) as usize) << TSH) + (x & (TS - 1)) as usize],
            None => 0,
        }
    }

    pub fn read_rect(&self, r: WRect) -> Vec<u32> {
        let w = r.w().max(0) as usize;
        let h = r.h().max(0) as usize;
        let mut out = vec![0u32; w * h];
        if r.is_empty() {
            return out;
        }
        let (tx0, ty0, tx1, ty1) = r.tiles();
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let Some(t) = self.tiles.get(&(tx, ty)) else { continue };
                let tr = tile_rect(tx, ty).intersect(&r);
                let n = tr.w() as usize;
                for y in tr.y0..tr.y1 {
                    let so = (((y - ty * TS) as usize) << TSH) + (tr.x0 - tx * TS) as usize;
                    let d = (y - r.y0) as usize * w + (tr.x0 - r.x0) as usize;
                    out[d..d + n].copy_from_slice(&t.px[so..so + n]);
                }
            }
        }
        out
    }

    pub fn clear_rect(&mut self, txn: &mut Txn, r: WRect) {
        if r.is_empty() {
            return;
        }
        let (tx0, ty0, tx1, ty1) = r.tiles();
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                if !self.tiles.contains_key(&(tx, ty)) {
                    continue;
                }
                let tr = tile_rect(tx, ty).intersect(&r);
                let t = Canvas::touch(&mut self.tiles, txn, (tx, ty));
                let n = tr.w() as usize;
                for y in tr.y0..tr.y1 {
                    let o = (((y - ty * TS) as usize) << TSH) + (tr.x0 - tx * TS) as usize;
                    t.px[o..o + n].fill(0);
                }
            }
        }
    }

    /// Composite `buf` (size of `r`) over the canvas at `r`.
    pub fn stamp(&mut self, txn: &mut Txn, buf: &[u32], r: WRect) {
        if r.is_empty() {
            return;
        }
        let w = r.w() as usize;
        let (tx0, ty0, tx1, ty1) = r.tiles();
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let tr = tile_rect(tx, ty).intersect(&r);
                let n = tr.w() as usize;
                let src_row = |y: i32| {
                    let o = (y - r.y0) as usize * w + (tr.x0 - r.x0) as usize;
                    &buf[o..o + n]
                };
                if !(tr.y0..tr.y1).any(|y| src_row(y).iter().any(|&p| p != 0)) {
                    continue;
                }
                let t = Canvas::touch(&mut self.tiles, txn, (tx, ty));
                for y in tr.y0..tr.y1 {
                    let o = (((y - ty * TS) as usize) << TSH) + (tr.x0 - tx * TS) as usize;
                    let dst = &mut t.px[o..o + n];
                    for (d, &s) in dst.iter_mut().zip(src_row(y)) {
                        if s != 0 {
                            *d = over(s, *d);
                        }
                    }
                }
            }
        }
    }

    /// Tight bounding box of all non-transparent pixels.
    pub fn bounds(&self) -> Option<WRect> {
        let mut r = WRect::EMPTY;
        for (&(tx, ty), t) in &self.tiles {
            let tr = tile_rect(tx, ty);
            if !r.is_empty() && r.union(&tr) == r {
                continue;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (TS, TS, -1, -1);
            for y in 0..TS {
                let row = &t.px[(y as usize) << TSH..((y as usize) << TSH) + TS as usize];
                if let Some(a) = row.iter().position(|&p| p != 0) {
                    let b = row.iter().rposition(|&p| p != 0).unwrap();
                    x0 = x0.min(a as i32);
                    x1 = x1.max(b as i32);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
            if x1 >= 0 {
                r = r.union(&WRect::new(tr.x0 + x0, tr.y0 + y0, tr.x0 + x1 + 1, tr.y0 + y1 + 1));
            }
        }
        if r.is_empty() {
            None
        } else {
            Some(r)
        }
    }

    /// Make sure mip levels are built for tiles in the inclusive tile range.
    pub fn ensure_mips(&mut self, tx0: i32, ty0: i32, tx1: i32, ty1: i32) {
        let area = (tx1 as i64 - tx0 as i64 + 1) * (ty1 as i64 - ty0 as i64 + 1);
        if area > self.tiles.len() as i64 {
            for (&(tx, ty), t) in self.tiles.iter_mut() {
                if !t.mips_ok && tx >= tx0 && tx <= tx1 && ty >= ty0 && ty <= ty1 {
                    t.build_mips();
                }
            }
        } else {
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    if let Some(t) = self.tiles.get_mut(&(tx, ty)) {
                        t.build_mips();
                    }
                }
            }
        }
    }

    /// Turn a finished transaction into undo snapshots (and drop tiles that became empty).
    pub fn commit_txn(&mut self, txn: Txn) -> Vec<(Key, Snapshot)> {
        let mut out = Vec::new();
        for (k, orig) in txn.orig {
            let cur_empty = self.tiles.get(&k).map_or(true, |t| t.is_empty());
            if cur_empty {
                self.tiles.remove(&k);
            }
            let orig_empty = orig.as_ref().map_or(true, |o| o.iter().all(|&p| p == 0));
            if cur_empty && orig_empty {
                continue;
            }
            if !cur_empty && !orig_empty && self.tiles[&k].px[..] == orig.as_ref().unwrap()[..] {
                continue;
            }
            let snap = if orig_empty { None } else { Some(compress(orig.as_ref().unwrap())) };
            out.push((k, snap));
        }
        out
    }

    /// Swap the canvas content with the snapshots (undo and redo are the same operation).
    pub fn swap_snapshots(&mut self, tiles: &mut [(Key, Snapshot)]) -> WRect {
        let mut bounds = WRect::EMPTY;
        for (k, snap) in tiles.iter_mut() {
            let cur = self.tiles.remove(k).and_then(|t| if t.is_empty() { None } else { Some(compress(&t.px)) });
            if let Some(s) = snap.take() {
                self.tiles.insert(*k, Tile::from_px(decompress(&s)));
            }
            *snap = cur;
            bounds = bounds.union(&tile_rect(k.0, k.1));
        }
        bounds
    }
}

/// Horizontal extent (continuous x) of the capsule {p : dist(p, segment ab) < rr} on the line y = cy.
fn capsule_span(ax: f64, ay: f64, bx: f64, by: f64, rr: f64, cy: f64) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for (px, py) in [(ax, ay), (bx, by)] {
        let dy = cy - py;
        if dy.abs() <= rr {
            let h = (rr * rr - dy * dy).sqrt();
            lo = lo.min(px - h);
            hi = hi.max(px + h);
        }
    }
    let ex = bx - ax;
    let ey = by - ay;
    let len = (ex * ex + ey * ey).sqrt();
    if len > 1e-9 {
        let (dx, dy) = (ex / len, ey / len);
        let mut l = f64::NEG_INFINITY;
        let mut h = f64::INFINITY;
        let mut ok = true;
        // along-segment parameter s(x) = (x-ax)*dx + (cy-ay)*dy  in [0, len]
        let s0 = (cy - ay) * dy;
        if dx.abs() > 1e-12 {
            let x1 = ax + (0.0 - s0) / dx;
            let x2 = ax + (len - s0) / dx;
            l = l.max(x1.min(x2));
            h = h.min(x1.max(x2));
        } else if s0 < 0.0 || s0 > len {
            ok = false;
        }
        // perpendicular distance q(x) = (cy-ay)*dx - (x-ax)*dy  in [-rr, rr]
        let q0 = (cy - ay) * dx;
        if dy.abs() > 1e-12 {
            let x1 = ax + (q0 - rr) / dy;
            let x2 = ax + (q0 + rr) / dy;
            l = l.max(x1.min(x2));
            h = h.min(x1.max(x2));
        } else if q0.abs() > rr {
            ok = false;
        }
        if ok && l <= h {
            lo = lo.min(l);
            hi = hi.max(h);
        }
    }
    if lo <= hi {
        Some((lo, hi))
    } else {
        None
    }
}

/// An in-progress paint or erase operation. Coverage is accumulated per pixel with `max`,
/// so overlapping segments of one stroke never double-blend, and the final pixel is always
/// recomputed from the original tile content.
pub struct Stroke {
    pub txn: Txn,
    masks: HashMap<Key, Box<[u8]>>,
    pub erase: bool,
    pub color: u32,
}

impl Stroke {
    pub fn new(erase: bool, color: u32) -> Self {
        Stroke { txn: Txn::default(), masks: HashMap::new(), erase, color }
    }

    /// Paint an anti-aliased capsule (round-capped line) of radius `r` from a to b.
    pub fn capsule(&mut self, cv: &mut Canvas, a: (f64, f64), b: (f64, f64), r: f64) -> WRect {
        let r = r.max(0.5);
        let rr = r + 0.5;
        let (ax, ay, bx, by) = (a.0, a.1, b.0, b.1);
        let bb = WRect::new(
            (ax.min(bx) - rr).floor() as i32 - 1,
            (ay.min(by) - rr).floor() as i32 - 1,
            (ax.max(bx) + rr).ceil() as i32 + 1,
            (ay.max(by) + rr).ceil() as i32 + 1,
        );
        let ex = bx - ax;
        let ey = by - ay;
        let ee = ex * ex + ey * ey;
        let (tx0, ty0, tx1, ty1) = bb.tiles();
        let mut spans = [(0i32, 0i32); TS as usize];
        let mut dirty = WRect::EMPTY;
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let tr = tile_rect(tx, ty).intersect(&bb);
                if tr.is_empty() {
                    continue;
                }
                let mut any = false;
                for y in tr.y0..tr.y1 {
                    let span = match capsule_span(ax, ay, bx, by, rr, y as f64 + 0.5) {
                        Some((lo, hi)) => {
                            let s = ((lo - 0.5).ceil() as i32 - 1).max(tr.x0);
                            let e = ((hi - 0.5).floor() as i32 + 2).min(tr.x1);
                            (s, e)
                        }
                        None => (0, 0),
                    };
                    if span.1 > span.0 {
                        any = true;
                    }
                    spans[(y - tr.y0) as usize] = span;
                }
                if !any {
                    continue;
                }
                let k = (tx, ty);
                let tile = Canvas::touch(&mut cv.tiles, &mut self.txn, k);
                let orig = self.txn.orig.get(&k).and_then(|o| o.as_deref());
                let mask = self.masks.entry(k).or_insert_with(|| vec![0u8; TN].into_boxed_slice());
                let (ox, oy) = (tx * TS, ty * TS);
                let mut changed = false;
                for y in tr.y0..tr.y1 {
                    let (s, e) = spans[(y - tr.y0) as usize];
                    if e <= s {
                        continue;
                    }
                    let py = y as f64 + 0.5;
                    let base = ((y - oy) as usize) << TSH;
                    for x in s..e {
                        let dx = x as f64 + 0.5 - ax;
                        let dy = py - ay;
                        let t = if ee > 0.0 { ((dx * ex + dy * ey) / ee).clamp(0.0, 1.0) } else { 0.0 };
                        let qx = dx - t * ex;
                        let qy = dy - t * ey;
                        let cov = rr - (qx * qx + qy * qy).sqrt();
                        if cov <= 0.0 {
                            continue;
                        }
                        let m = if cov >= 1.0 { 255 } else { (cov * 255.0 + 0.5) as u32 };
                        let i = base + (x - ox) as usize;
                        if m <= mask[i] as u32 {
                            continue;
                        }
                        mask[i] = m as u8;
                        let o = orig.map_or(0, |o| o[i]);
                        tile.px[i] = if self.erase { mul8(o, 255 - m) } else { over(mul8(self.color, m), o) };
                        changed = true;
                    }
                }
                if changed {
                    dirty = dirty.union(&tr);
                }
            }
        }
        dirty
    }

    /// Restore original pixels inside `r` and clear coverage there (used to redraw shapes).
    pub fn reset_region(&mut self, cv: &mut Canvas, r: WRect) {
        for (k, mask) in self.masks.iter_mut() {
            let tr = tile_rect(k.0, k.1).intersect(&r);
            if tr.is_empty() {
                continue;
            }
            let Some(tile) = cv.tiles.get_mut(k) else { continue };
            let orig = self.txn.orig.get(k).and_then(|o| o.as_deref());
            tile.mips_ok = false;
            for y in tr.y0..tr.y1 {
                let base = ((y - k.1 * TS) as usize) << TSH;
                for x in tr.x0..tr.x1 {
                    let i = base + (x - k.0 * TS) as usize;
                    if mask[i] != 0 {
                        mask[i] = 0;
                        tile.px[i] = orig.map_or(0, |o| o[i]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_over_ranges() {
        assert_eq!(mul8(0xFFFF_FFFF, 255), 0xFFFF_FFFF);
        assert_eq!(mul8(0xFFFF_FFFF, 0), 0);
        assert_eq!(over(0xFF11_2233, 0xFF44_5566), 0xFF11_2233);
        assert_eq!(over(0, 0xFF44_5566), 0xFF44_5566);
        let half = mul8(0xFFFF_FFFF, 128);
        assert_eq!(half >> 24, 128);
    }

    #[test]
    fn compress_roundtrip() {
        let mut px = vec![0u32; TN];
        px[5] = 7;
        px[6] = 9;
        px[1000] = 0xFF00_00FF;
        px[TN - 1] = 3;
        let c = compress(&px);
        assert!(c.len() < 40);
        assert_eq!(&decompress(&c)[..], &px[..]);
        let full = vec![0xFFFF_FFFFu32; TN];
        assert_eq!(&decompress(&compress(&full))[..], &full[..]);
    }

    #[test]
    fn stroke_and_undo() {
        let mut cv = Canvas::default();
        let mut st = Stroke::new(false, 0xFFFF_FFFF);
        let d = st.capsule(&mut cv, (-10.0, -10.0), (300.0, 40.0), 3.0);
        assert!(!d.is_empty());
        assert!(cv.pixel(-10, -10) >> 24 == 255);
        assert!(cv.pixel(150, 500) == 0);
        let mut snaps = cv.commit_txn(st.txn);
        assert!(!snaps.is_empty());
        let b = cv.bounds().unwrap();
        assert!(b.x0 <= -12 && b.x1 >= 302);
        cv.swap_snapshots(&mut snaps); // undo
        assert!(cv.tiles.is_empty());
        cv.swap_snapshots(&mut snaps); // redo
        assert!(cv.pixel(-10, -10) >> 24 == 255);
    }

    #[test]
    fn stroke_is_continuous_across_tiles() {
        for &(a, b) in &[((3.5, 7.5), (1000.5, 400.5)), ((-300.5, 900.5), (700.5, -250.5)), ((10.5, 10.5), (10.5, 900.5))] {
            let mut cv = Canvas::default();
            let mut st = Stroke::new(false, 0xFFFF_FFFF);
            st.capsule(&mut cv, a, b, 1.5);
            for i in 0..=2000 {
                let t = i as f64 / 2000.0;
                let x = a.0 + (b.0 - a.0) * t;
                let y = a.1 + (b.1 - a.1) * t;
                let p = cv.pixel(x.floor() as i32, y.floor() as i32);
                assert_eq!(p >> 24, 255, "gap at ({x}, {y}) for segment {a:?}->{b:?}");
            }
        }
    }

    #[test]
    fn erase_and_cleanup() {
        let mut cv = Canvas::default();
        let mut st = Stroke::new(false, 0xFFFF_0000);
        st.capsule(&mut cv, (5.0, 5.0), (20.0, 5.0), 2.0);
        cv.commit_txn(st.txn);
        let mut er = Stroke::new(true, 0);
        er.capsule(&mut cv, (0.0, 5.0), (30.0, 5.0), 10.0);
        let snaps = cv.commit_txn(er.txn);
        assert_eq!(snaps.len(), 1);
        assert!(cv.tiles.is_empty());
    }

    #[test]
    fn lift_and_stamp() {
        let mut cv = Canvas::default();
        let mut st = Stroke::new(false, 0xFF00_FF00);
        st.capsule(&mut cv, (120.0, 120.0), (140.0, 140.0), 4.0);
        cv.commit_txn(st.txn);
        let r = WRect::new(100, 100, 160, 160);
        let buf = cv.read_rect(r);
        let mut txn = Txn::default();
        cv.clear_rect(&mut txn, r);
        assert_eq!(cv.pixel(130, 130), 0);
        cv.stamp(&mut txn, &buf, r.offset(1000, -500));
        assert_eq!(cv.pixel(1130, -370) >> 24, 255);
        let snaps = cv.commit_txn(txn);
        assert!(snaps.len() >= 2);
    }

    #[test]
    fn mips() {
        let mut t = Tile::new();
        t.px.fill(0xFF80_8080);
        t.build_mips();
        let m = t.mips.as_ref().unwrap();
        assert_eq!(m[MIP_OFF[7]], 0xFF80_8080);
        assert_eq!(m[0], 0xFF80_8080);
    }
}
