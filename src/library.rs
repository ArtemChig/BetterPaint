//! The Library: boards BetterPaint remembers, wherever their files live (like Photoshop's
//! recent files). Stored as a small JSON index in the app data folder.

use std::path::{Path, PathBuf};

pub struct Entry {
    pub path: PathBuf,
    /// Last opened or saved, seconds since the Unix epoch.
    pub opened: u64,
}

#[derive(Default)]
pub struct Library {
    pub entries: Vec<Entry>,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn index_path() -> Option<PathBuf> {
    crate::platform::app_data_dir().map(|d| d.join("library.json"))
}

fn same(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

impl Library {
    pub fn load() -> Library {
        let Some(p) = index_path() else { return Library::default() };
        let Ok(text) = std::fs::read_to_string(p) else { return Library::default() };
        Library::parse(&text)
    }

    fn parse(text: &str) -> Library {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let entries = v
            .get("boards")
            .and_then(|b| b.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        Some(Entry {
                            path: PathBuf::from(e.get("path")?.as_str()?),
                            opened: e.get("opened").and_then(|o| o.as_u64()).unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Library { entries }
    }

    fn to_json(&self) -> String {
        let boards: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(|e| serde_json::json!({"path": e.path.to_string_lossy(), "opened": e.opened}))
            .collect();
        serde_json::to_string_pretty(&serde_json::json!({ "boards": boards })).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = index_path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, self.to_json()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }

    /// Remember a board (or bump it to the top).
    pub fn touch(&mut self, path: &Path) {
        match self.entries.iter_mut().find(|e| same(&e.path, path)) {
            Some(e) => e.opened = now(),
            None => self.entries.push(Entry { path: path.to_path_buf(), opened: now() }),
        }
    }

    pub fn remove(&mut self, path: &Path) {
        self.entries.retain(|e| !same(&e.path, path));
    }

    pub fn rename(&mut self, old: &Path, new: &Path) {
        for e in self.entries.iter_mut().filter(|e| same(&e.path, old)) {
            e.path = new.to_path_buf();
        }
    }

    /// Most recently opened first.
    pub fn sorted(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by(|a, b| b.opened.cmp(&a.opened));
        v
    }
}

/// "just now", "5 min ago", "yesterday", "Mar 3"...
pub fn ago(t: u64) -> String {
    let d = now().saturating_sub(t);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", d / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_roundtrip_and_ordering() {
        let mut l = Library::default();
        l.entries.push(Entry { path: PathBuf::from("C:\\a\\Old.bpaint"), opened: 10 });
        l.entries.push(Entry { path: PathBuf::from("D:\\b\\New.bpaint"), opened: 20 });
        let l2 = Library::parse(&l.to_json());
        assert_eq!(l2.sorted()[0].path, PathBuf::from("D:\\b\\New.bpaint"));
        let mut l3 = l2;
        l3.touch(Path::new("C:\\a\\Old.bpaint"));
        assert_eq!(l3.entries.len(), 2, "touching an existing board doesn't duplicate it");
        assert_eq!(l3.sorted()[0].path, PathBuf::from("C:\\a\\Old.bpaint"));
        l3.rename(Path::new("C:\\a\\Old.bpaint"), Path::new("C:\\a\\Renamed.bpaint"));
        l3.remove(Path::new("D:\\b\\New.bpaint"));
        assert_eq!(l3.entries.len(), 1);
        assert_eq!(l3.entries[0].path, PathBuf::from("C:\\a\\Renamed.bpaint"));
        assert!(Library::parse("not json").entries.is_empty());
        assert_eq!(ago(now()), "just now");
    }
}
