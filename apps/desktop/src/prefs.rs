//! What the reader chose in the settings (⌘,), kept in a JSON file of this user's
//! (`~/Library/Application Support/Eosin/settings.json`). The keyboard's are `keymap`'s.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub minimap: bool,
    /// Build the zoomed-out views of every slide of an opened folder, not only of slides opened.
    pub prepare: bool,
    pub check_updates: bool,
    pub install_on_quit: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { minimap: true, prepare: true, check_updates: true, install_on_quit: true }
    }
}

/// The choices and their file.
pub struct Store {
    file: PathBuf,
    now: Prefs,
}

/// Where the choices live.
pub fn default_file() -> PathBuf {
    wsi_places::data_root().join("settings.json")
}

impl Store {
    /// The choices in `file`: the defaults where there is none or it can't be read.
    pub fn open(file: PathBuf) -> Store {
        let now = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Store { file, now }
    }

    pub fn get(&self) -> &Prefs {
        &self.now
    }

    /// Changes a choice; it holds until Eosin quits if it can't be saved.
    pub fn change(&mut self, f: impl FnOnce(&mut Prefs)) -> io::Result<()> {
        f(&mut self.now);
        write_json(&self.file, &self.now)
    }
}

/// Writes `value` to `file` whole: a reader never finds half of it.
pub fn write_json(file: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept_and_a_file_may_lack_some_or_have_old_ones() {
        let dir = std::env::temp_dir().join(format!("eosin-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");
        let mut store = Store::open(file.clone());
        assert_eq!(*store.get(), Prefs::default());
        store.change(|p| p.prepare = false).unwrap();
        assert!(!Store::open(file.clone()).get().prepare);
        std::fs::write(&file, r#"{"theme": "light", "minimap": false}"#).unwrap();
        assert_eq!(*Store::open(file.clone()).get(), Prefs { minimap: false, ..Prefs::default() });
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(*Store::open(file).get(), Prefs::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
