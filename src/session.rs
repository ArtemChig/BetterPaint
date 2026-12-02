//! Keeps the canvas between runs (and across self-updates) in a compact tile dump.

use std::io::{Read, Write};
use std::path::PathBuf;

use crate::canvas::{compress, decompress, Canvas, Tile};

const MAGIC: &[u8; 8] = b"BPSESS01";

pub struct Session {
    pub canvas: Canvas,
    pub ox: f64,
    pub oy: f64,
    pub zoom: f64,
    pub file_path: Option<PathBuf>,
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("BetterPaint").join("session.bin"))
}

pub fn clear() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

pub fn save(canvas: &Canvas, ox: f64, oy: f64, zoom: f64, file_path: Option<&PathBuf>) -> Result<(), String> {
    let p = path().ok_or("APPDATA is not set")?;
    if canvas.tiles.is_empty() {
        clear();
        return Ok(());
    }
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let out = encode(canvas, ox, oy, zoom, file_path);
    let tmp = p.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(&out).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn encode(canvas: &Canvas, ox: f64, oy: f64, zoom: f64, file_path: Option<&PathBuf>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(1 << 16);
    out.extend_from_slice(MAGIC);
    for v in [ox, oy, zoom] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let fp = file_path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    out.extend_from_slice(&(fp.len() as u32).to_le_bytes());
    out.extend_from_slice(fp.as_bytes());
    out.extend_from_slice(&(canvas.tiles.len() as u32).to_le_bytes());
    for (&(tx, ty), t) in &canvas.tiles {
        let c = compress(&t.px);
        out.extend_from_slice(&tx.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&(c.len() as u32).to_le_bytes());
        for w in c.iter() {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    out
}

pub fn load() -> Option<Session> {
    let mut data = Vec::new();
    std::fs::File::open(path()?).ok()?.read_to_end(&mut data).ok()?;
    parse(&data)
}

fn parse(d: &[u8]) -> Option<Session> {
    let mut i = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = d.get(i..i + n)?;
        i += n;
        Some(s)
    };
    if take(8)? != MAGIC {
        return None;
    }
    let f64v = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap());
    let ox = f64v(take(8)?);
    let oy = f64v(take(8)?);
    let zoom = f64v(take(8)?);
    let u32v = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let fl = u32v(take(4)?) as usize;
    let fp = String::from_utf8_lossy(take(fl)?).into_owned();
    let n = u32v(take(4)?) as usize;
    let mut canvas = Canvas::default();
    for _ in 0..n {
        let tx = i32::from_le_bytes(take(4)?.try_into().ok()?);
        let ty = i32::from_le_bytes(take(4)?.try_into().ok()?);
        let len = u32v(take(4)?) as usize;
        let raw = take(len.checked_mul(4)?)?;
        let words: Vec<u32> = raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        canvas.tiles.insert((tx, ty), Tile::from_px(decompress(&words)));
    }
    if !zoom.is_finite() || zoom <= 0.0 || !ox.is_finite() || !oy.is_finite() {
        return None;
    }
    Some(Session { canvas, ox, oy, zoom, file_path: if fp.is_empty() { None } else { Some(PathBuf::from(fp)) } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Stroke;

    #[test]
    fn roundtrip() {
        let mut cv = Canvas::default();
        let mut st = Stroke::new(false, 0xFFFF_FFFF);
        st.capsule(&mut cv, (-50.0, 10.0), (400.0, 300.0), 3.0);
        cv.commit_txn(st.txn);
        let fp = PathBuf::from("C:\\notes\\physics.png");
        let out = encode(&cv, 12.0, -7.0, 0.5, Some(&fp));
        let s = parse(&out).unwrap();
        assert_eq!((s.ox, s.oy, s.zoom), (12.0, -7.0, 0.5));
        assert_eq!(s.file_path, Some(fp));
        assert_eq!(s.canvas.tiles.len(), cv.tiles.len());
        assert_eq!(s.canvas.pixel(100, 76), cv.pixel(100, 76));
        assert!(parse(b"garbage").is_none());
        assert!(parse(&out[..out.len() - 3]).is_none());
    }
}
