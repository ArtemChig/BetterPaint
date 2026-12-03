//! `.bpaint` board files: the whole infinite canvas (lossless, with transparency) plus a small
//! preview image at the start of the file, so the Library can show thumbnails without loading
//! entire boards.
//!
//! Layout (little-endian):
//!   "BPBOARD1" | u32 version | u32 thumb_len | thumb PNG | f64 ox, oy, zoom | u32 data_len |
//!   zlib( repeated { i32 tx, i32 ty, u32 n, n x u32 (canvas::compress words) } )

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::canvas::{compress, decompress, Canvas, Tile};

pub const EXT: &str = "bpaint";
const MAGIC: &[u8; 8] = b"BPBOARD1";
const VERSION: u32 = 1;

pub struct Board {
    pub canvas: Canvas,
    pub ox: f64,
    pub oy: f64,
    pub zoom: f64,
}

/// Display name of a board file ("Physics homework" for ".../Physics homework.bpaint").
pub fn name_of(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled board".into())
}

pub fn is_board_path(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXT))
}

fn encode(canvas: &Canvas, ox: f64, oy: f64, zoom: f64, thumb_png: &[u8]) -> Result<Vec<u8>, String> {
    let mut tiles = Vec::with_capacity(1 << 16);
    let mut keys: Vec<_> = canvas.tiles.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let c = compress(&canvas.tiles[&k].px);
        tiles.extend_from_slice(&k.0.to_le_bytes());
        tiles.extend_from_slice(&k.1.to_le_bytes());
        tiles.extend_from_slice(&(c.len() as u32).to_le_bytes());
        for w in c.iter() {
            tiles.extend_from_slice(&w.to_le_bytes());
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&tiles).map_err(|e| e.to_string())?;
    let packed = z.finish().map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(packed.len() + thumb_png.len() + 64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(thumb_png.len() as u32).to_le_bytes());
    out.extend_from_slice(thumb_png);
    for v in [ox, oy, zoom] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    Ok(out)
}

/// Write the board atomically (temp file + rename), so a crash never leaves a half-written file.
pub fn save(path: &Path, canvas: &Canvas, ox: f64, oy: f64, zoom: f64, thumb_png: &[u8]) -> Result<(), String> {
    let data = encode(canvas, ox, oy, zoom, thumb_png)?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("Couldn't create {}: {e}", d.display()))?;
    }
    let tmp = path.with_extension("bpaint-tmp");
    std::fs::write(&tmp, &data).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Couldn't save {}: {e}", path.display())
    })
}

struct Reader<'a> {
    d: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

fn header<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    if r.take(8)? != MAGIC {
        return None;
    }
    let _version = r.u32()?;
    let tl = r.u32()? as usize;
    r.take(tl)
}

fn decode(d: &[u8]) -> Option<Board> {
    let mut r = Reader { d, i: 0 };
    header(&mut r)?;
    let (ox, oy, zoom) = (r.f64()?, r.f64()?, r.f64()?);
    let n = r.u32()? as usize;
    let packed = r.take(n)?;
    let mut tiles = Vec::new();
    flate2::read::ZlibDecoder::new(packed).read_to_end(&mut tiles).ok()?;
    let mut t = Reader { d: &tiles, i: 0 };
    let mut canvas = Canvas::default();
    while t.i < tiles.len() {
        let tx = t.i32()?;
        let ty = t.i32()?;
        let len = t.u32()? as usize;
        let raw = t.take(len.checked_mul(4)?)?;
        let words: Vec<u32> = raw.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        canvas.tiles.insert((tx, ty), Tile::from_px(decompress(&words)));
    }
    if !(zoom.is_finite() && zoom > 0.0 && ox.is_finite() && oy.is_finite()) {
        return None;
    }
    Some(Board { canvas, ox, oy, zoom })
}

pub fn load(path: &Path) -> Result<Board, String> {
    let d = std::fs::read(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    decode(&d).ok_or_else(|| format!("{} isn't a BetterPaint board (or it is damaged).", path.display()))
}

/// Just the preview PNG (reads only the start of the file).
pub fn read_thumb(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    let mut r = Reader { d: &head, i: 0 };
    if r.take(8)? != MAGIC {
        return None;
    }
    r.u32()?;
    let tl = r.u32()? as usize;
    if tl == 0 || tl > 16 << 20 {
        return None;
    }
    let mut png = vec![0u8; tl];
    f.read_exact(&mut png).ok()?;
    Some(png)
}

/// A file name in `dir` that doesn't exist yet: "Board 1.bpaint", "Board 2.bpaint", ...
pub fn unused_path(dir: &Path, base: &str) -> PathBuf {
    for i in 1.. {
        let p = dir.join(format!("{base} {i}.{EXT}"));
        if !p.exists() {
            return p;
        }
    }
    unreachable!()
}

/// Remove characters Windows and macOS don't allow in file names.
pub fn clean_name(s: &str) -> String {
    let t: String = s.chars().filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()).collect();
    t.trim().trim_end_matches('.').trim().chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Stroke;

    #[test]
    fn roundtrip_with_thumbnail() {
        let mut cv = Canvas::default();
        let mut st = Stroke::new(false, 0xFF4A_DE80);
        st.capsule(&mut cv, (-300.0, 40.0), (900.0, 700.0), 4.0);
        cv.commit_txn(st.txn);
        let dir = std::env::temp_dir().join(format!("bp-board-test-{}", std::process::id()));
        let p = dir.join("Test board.bpaint");
        save(&p, &cv, 10.0, -20.0, 0.75, b"\x89PNGfake").unwrap();
        assert_eq!(read_thumb(&p).unwrap(), b"\x89PNGfake");
        let b = load(&p).unwrap();
        assert_eq!((b.ox, b.oy, b.zoom), (10.0, -20.0, 0.75));
        assert_eq!(b.canvas.tiles.len(), cv.tiles.len());
        for (k, t) in &cv.tiles {
            assert_eq!(&b.canvas.tiles[k].px[..], &t.px[..]);
        }
        assert_eq!(name_of(&p), "Test board");
        assert!(is_board_path(&p));
        assert_eq!(unused_path(&dir, "Board"), dir.join("Board 1.bpaint"));
        std::fs::write(dir.join("junk.bpaint"), b"nope").unwrap();
        assert!(load(&dir.join("junk.bpaint")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes a few demo boards and a Library index into BP_DEMO_DIR (for UI snapshot tests):
    /// BP_DEMO_DIR=<dir> cargo test --bin BetterPaint demo_library -- --ignored
    #[test]
    #[ignore]
    fn demo_library() {
        let Some(dir) = std::env::var_os("BP_DEMO_DIR").map(std::path::PathBuf::from) else { return };
        let boards = dir.join("boards");
        let _ = std::fs::create_dir_all(&boards);
        let mut index = Vec::new();
        for (k, name) in ["Kinematics HW 3", "Integrals practice", "Circuits", "Empty one", "Missing board"].iter().enumerate() {
            let p = boards.join(format!("{name}.{EXT}"));
            let mut cv = Canvas::default();
            if k < 3 {
                for j in 0..6 {
                    let mut st = Stroke::new(false, [0xFFFF_FFFF, 0xFF4A_DE80, 0xFF38_BDF8][k]);
                    let y = 40.0 + j as f64 * 70.0;
                    st.capsule(&mut cv, (20.0, y), (500.0 - (j * 40 + k * 30) as f64, y + 25.0), 4.0);
                    cv.commit_txn(st.txn);
                }
            }
            let thumb = if k < 3 {
                let b = cv.bounds().unwrap();
                let px = cv.read_rect(b);
                let mut bg = vec![0xFF1B_1C1Fu32; 480 * 300];
                for y in 0..(b.h().min(300) as usize) {
                    for x in 0..(b.w().min(480) as usize) {
                        let s = px[y * b.w() as usize + x];
                        if s >> 24 != 0 {
                            bg[y * 480 + x] = s | 0xFF00_0000;
                        }
                    }
                }
                crate::platform::encode_png(480, 300, &bg, true).unwrap()
            } else {
                Vec::new()
            };
            if k < 4 {
                save(&p, &cv, 0.0, 0.0, 1.0, &thumb).unwrap();
            }
            index.push(serde_json::json!({"path": p.to_string_lossy(), "opened": crate::library::now() - (k as u64) * 4000}));
        }
        let app = dir.join("appdata").join("BetterPaint");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("library.json"), serde_json::json!({ "boards": index }).to_string()).unwrap();
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Physics: HW 3/4?  "), "Physics HW 34");
        assert_eq!(clean_name("ok."), "ok");
    }
}
