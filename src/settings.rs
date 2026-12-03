//! User preferences, stored as `key=value` lines in the app data folder.

use std::path::PathBuf;

/// Which AI answers "=" and "/".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Claude,
    OpenAI,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub rect: Option<(i32, i32, i32, i32)>,
    pub maximized: bool,
    pub color: u32,
    pub custom: u32,
    pub brush: f32,
    pub eraser: f32,
    pub grid: bool,
    /// Save boards automatically (to their file, or Documents\BetterPaint for new ones).
    pub autosave: bool,
    /// Check GitHub for a newer version at startup.
    pub auto_update: bool,
    pub provider: Provider,
    /// Allow answers through the Claude Code CLI (the user's Claude subscription).
    pub use_claude_code: bool,
    /// Allow answers through the Codex CLI (the user's ChatGPT subscription).
    pub use_codex: bool,
    /// Offer to install when run from a download.
    pub install_prompt: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            rect: None,
            maximized: false,
            color: 0xFFFFFF,
            custom: 0xFF8A3D,
            brush: 3.0,
            eraser: 24.0,
            grid: false,
            autosave: true,
            auto_update: true,
            provider: Provider::Claude,
            use_claude_code: true,
            use_codex: true,
            install_prompt: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    crate::platform::app_data_dir().map(|d| d.join("settings.txt"))
}

impl Settings {
    pub fn load() -> Settings {
        path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::parse(&t)).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "rect" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if n.len() == 4 && n[2] > n[0] + 100 && n[3] > n[1] + 100 {
                        s.rect = Some((n[0], n[1], n[2], n[3]));
                    }
                }
                "maximized" => s.maximized = v == "1",
                "color" => s.color = u32::from_str_radix(v, 16).unwrap_or(s.color) & 0xFF_FFFF,
                "custom" => s.custom = u32::from_str_radix(v, 16).unwrap_or(s.custom) & 0xFF_FFFF,
                "brush" => s.brush = v.parse::<f32>().unwrap_or(s.brush).clamp(1.0, 256.0),
                "eraser" => s.eraser = v.parse::<f32>().unwrap_or(s.eraser).clamp(1.0, 512.0),
                "grid" => s.grid = v == "1",
                "autosave" => s.autosave = v == "1",
                "auto_update" => s.auto_update = v == "1",
                "provider" => s.provider = if v == "openai" { Provider::OpenAI } else { Provider::Claude },
                "use_claude_code" => s.use_claude_code = v == "1",
                "use_codex" => s.use_codex = v == "1",
                "install_prompt" => s.install_prompt = v == "1",
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut t = String::new();
        if let Some((a, b, c, d)) = self.rect {
            t += &format!("rect={a},{b},{c},{d}\n");
        }
        let b = |x: bool| x as u8;
        t += &format!(
            "maximized={}\ncolor={:06X}\ncustom={:06X}\nbrush={}\neraser={}\ngrid={}\nautosave={}\nauto_update={}\nprovider={}\nuse_claude_code={}\nuse_codex={}\ninstall_prompt={}\n",
            b(self.maximized),
            self.color,
            self.custom,
            self.brush,
            self.eraser,
            b(self.grid),
            b(self.autosave),
            b(self.auto_update),
            if self.provider == Provider::OpenAI { "openai" } else { "claude" },
            b(self.use_claude_code),
            b(self.use_codex),
            b(self.install_prompt),
        );
        t
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, self.to_text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let mut s = Settings::default();
        s.provider = Provider::OpenAI;
        s.autosave = false;
        s.rect = Some((10, 20, 900, 700));
        let t = Settings::parse(&s.to_text());
        assert_eq!(t.provider, Provider::OpenAI);
        assert!(!t.autosave);
        assert_eq!(t.rect, Some((10, 20, 900, 700)));
        // Old settings files (keep_canvas, no provider) still load with sensible defaults.
        let old = Settings::parse("keep_canvas=1\ngrid=1\n");
        assert!(old.grid && old.autosave);
        assert_eq!(old.provider, Provider::Claude);
    }
}
