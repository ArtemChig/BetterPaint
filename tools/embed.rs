//! Build helper: draws the BetterPaint icon.
//!   bp-embed <path-to-BetterPaint.exe> [icon-output.ico]   embed icon + manifest (Windows)
//!   bp-embed --iconset <dir>                               write a macOS .iconset (for iconutil)

#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW};

#[cfg(windows)]
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="BetterPaint" version="1.0.0.0"/>
  <description>BetterPaint</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn lerp(a: u32, b: u32, t: f32) -> [f32; 3] {
    let c = |v: u32, s: u32| ((v >> s) & 255) as f32;
    [
        c(a, 16) + (c(b, 16) - c(a, 16)) * t,
        c(a, 8) + (c(b, 8) - c(a, 8)) * t,
        c(a, 0) + (c(b, 0) - c(a, 0)) * t,
    ]
}

fn sd_rrect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn sd_seg(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
    let (dx, dy) = (px - a.0, py - a.1);
    let t = ((dx * ex + dy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
    ((dx - t * ex).powi(2) + (dy - t * ey).powi(2)).sqrt()
}

/// Straight-alpha RGBA icon of size s x s.
fn draw_icon(s: u32) -> Vec<u8> {
    let sf = s as f32;
    let curve: Vec<(f32, f32)> = (0..=48)
        .map(|i| {
            let t = i as f32 / 48.0;
            (0.22 + 0.56 * t, 0.58 - 0.15 * (t * std::f32::consts::TAU).sin())
        })
        .collect();
    let mut out = vec![0u8; (s * s * 4) as usize];
    for y in 0..s {
        for x in 0..s {
            let (u, v) = ((x as f32 + 0.5) / sf, (y as f32 + 0.5) / sf);
            let mut col = [0f32; 3];
            let mut alpha = 0f32;
            let mut put = |c: [f32; 3], a: f32| {
                let na = a + alpha * (1.0 - a);
                if na > 0.0 {
                    for i in 0..3 {
                        col[i] = (c[i] * a + col[i] * alpha * (1.0 - a)) / na;
                    }
                }
                alpha = na;
            };
            let cov = |d: f32| (0.5 - d * sf).clamp(0.0, 1.0);
            let m = 0.04;
            let bg = sd_rrect(u, v, m, m, 1.0 - m, 1.0 - m, 0.22);
            put(lerp(0x30333B, 0x18191D, v), cov(bg));
            let bw = (1.0 / sf).max(0.012);
            put([90.0, 96.0, 108.0], cov(bg.abs() - bw * 0.5) * 0.6);
            let mut d = f32::MAX;
            for w in curve.windows(2) {
                d = d.min(sd_seg(u, v, w[0], w[1]));
            }
            let half = (0.055f32).max(0.75 / sf);
            let t = ((u - 0.22) / 0.56).clamp(0.0, 1.0);
            let sc = if t < 0.5 { lerp(0x38BDF8, 0xA78BFA, t * 2.0) } else { lerp(0xA78BFA, 0xF472B6, (t - 0.5) * 2.0) };
            put(sc, cov(d - half));
            let dd = ((u - 0.75).powi(2) + (v - 0.27).powi(2)).sqrt() - 0.075f32.max(1.0 / sf);
            put(lerp(0xFFD93D, 0xFFD93D, 0.0), cov(dd));
            let o = ((y * s + x) * 4) as usize;
            out[o] = col[0].round().clamp(0.0, 255.0) as u8;
            out[o + 1] = col[1].round().clamp(0.0, 255.0) as u8;
            out[o + 2] = col[2].round().clamp(0.0, 255.0) as u8;
            out[o + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn png(s: u32, rgba: &[u8]) -> Vec<u8> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive)
        .write_image(rgba, s, s, image::ExtendedColorType::Rgba8)
        .expect("png encode");
    out
}

/// macOS icons leave a margin around the artwork (Apple's grid: 824 of 1024 px).
fn write_iconset(dir: &str) {
    std::fs::create_dir_all(dir).expect("create iconset dir");
    for base in [16u32, 32, 128, 256, 512] {
        for (scale, suffix) in [(1u32, ""), (2, "@2x")] {
            let s = base * scale;
            let inner = ((s as f32) * 824.0 / 1024.0).round() as u32;
            let art = draw_icon(inner);
            let off = (s - inner) / 2;
            let mut rgba = vec![0u8; (s * s * 4) as usize];
            for y in 0..inner {
                let src = &art[(y * inner * 4) as usize..((y + 1) * inner * 4) as usize];
                let o = (((y + off) * s + off) * 4) as usize;
                rgba[o..o + src.len()].copy_from_slice(src);
            }
            let name = format!("{dir}/icon_{base}x{base}{suffix}.png");
            std::fs::write(&name, png(s, &rgba)).expect("write icon png");
        }
    }
    println!("Wrote {dir}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--iconset" {
        write_iconset(&args[2]);
        return;
    }
    if args.len() < 2 {
        eprintln!("usage: bp-embed <exe> [out.ico]  |  bp-embed --iconset <dir>");
        std::process::exit(2);
    }
    embed(&args);
}

#[cfg(not(windows))]
fn embed(_args: &[String]) {
    eprintln!("Embedding resources into an .exe only works on Windows.");
    std::process::exit(2);
}

#[cfg(windows)]
fn embed(args: &[String]) {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| png(s, &draw_icon(s))).collect();

    if let Some(ico_path) = args.get(2) {
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0]);
        ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (i, &s) in sizes.iter().enumerate() {
            let b = if s >= 256 { 0 } else { s as u8 };
            ico.extend_from_slice(&[b, b, 0, 0]);
            ico.extend_from_slice(&1u16.to_le_bytes());
            ico.extend_from_slice(&32u16.to_le_bytes());
            ico.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
            offset += images[i].len() as u32;
        }
        for img in &images {
            ico.extend_from_slice(img);
        }
        std::fs::write(ico_path, ico).expect("write ico");
    }

    let mut group = Vec::new();
    group.extend_from_slice(&[0, 0, 1, 0]);
    group.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    for (i, &s) in sizes.iter().enumerate() {
        let b = if s >= 256 { 0 } else { s as u8 };
        group.extend_from_slice(&[b, b, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }

    let exe = wide(&args[1]);
    unsafe {
        let h = BeginUpdateResourceW(exe.as_ptr(), 0);
        if h.is_null() {
            eprintln!("BeginUpdateResource failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        let lang = 0x0409u16;
        let mut ok = true;
        for (i, img) in images.iter().enumerate() {
            ok &= UpdateResourceW(h, 3 as *const u16, (i + 1) as *const u16, lang, img.as_ptr() as *const _, img.len() as u32) != 0;
        }
        ok &= UpdateResourceW(h, 14 as *const u16, 1 as *const u16, lang, group.as_ptr() as *const _, group.len() as u32) != 0;
        ok &= UpdateResourceW(h, 24 as *const u16, 1 as *const u16, lang, MANIFEST.as_ptr() as *const _, MANIFEST.len() as u32) != 0;
        if !ok {
            eprintln!("UpdateResource failed: {}", std::io::Error::last_os_error());
            EndUpdateResourceW(h, 1);
            std::process::exit(1);
        }
        if EndUpdateResourceW(h, 0) == 0 {
            eprintln!("EndUpdateResource failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
    }
    println!("Embedded icon ({} sizes) and manifest into {}", sizes.len(), args[1]);
}
