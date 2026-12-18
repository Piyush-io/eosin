//! Where Eosin keeps things, on each platform.
//!
//! | | macOS | Linux | Windows |
//! |---|---|---|---|
//! | cache | `~/Library/Caches/Eosin` | `$XDG_CACHE_HOME/Eosin` | `%LOCALAPPDATA%\Eosin` |
//! | data | `~/Library/Application Support/Eosin` | `$XDG_DATA_HOME/Eosin` | `%APPDATA%\Eosin` |
//!
//! The app was called "wsi-viewer" before. The first time a folder is asked for, an old
//! folder of that name moves to the new name, so built pyramids and saved work carry over.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The app's name, as people see it.
pub const APP: &str = "Eosin";
/// The folder name the app used before it was named.
const OLD: &str = "wsi-viewer";

/// The cache folder: things that can be rebuilt, like pyramids.
pub fn cache_root() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| settle(dirs::cache_dir())).clone()
}

/// The data folder: things people made, like annotations and capture logs.
pub fn data_root() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| settle(dirs::data_dir())).clone()
}

/// The user's pictures folder, where exports go by default.
pub fn pictures() -> Option<PathBuf> {
    dirs::picture_dir().filter(|p| p.is_dir())
}

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

/// The app's folder inside `base` (the temp folder when the platform has none), with an old
/// folder moved into place.
fn settle(base: Option<PathBuf>) -> PathBuf {
    let base = base.unwrap_or_else(std::env::temp_dir);
    let new = base.join(APP);
    adopt(&base.join(OLD), &new);
    new
}

/// Moves `old` to `new` when only `old` exists. A failed move leaves both as they were: the
/// app then starts with an empty folder instead of losing anything.
fn adopt(old: &Path, new: &Path) {
    if old.is_dir() && !new.exists() {
        let _ = std::fs::rename(old, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsi-places-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_old_folder_moves_to_the_new_name_with_its_files() {
        let base = scratch("move");
        std::fs::create_dir_all(base.join(OLD).join("annotations")).unwrap();
        std::fs::write(base.join(OLD).join("annotations/a.json"), "{}").unwrap();
        let root = settle(Some(base.clone()));
        assert_eq!(root, base.join(APP));
        assert!(root.join("annotations/a.json").is_file());
        assert!(!base.join(OLD).exists());
    }

    #[test]
    fn a_new_folder_that_exists_is_never_replaced() {
        let base = scratch("keep");
        std::fs::create_dir_all(base.join(OLD)).unwrap();
        std::fs::create_dir_all(base.join(APP)).unwrap();
        std::fs::write(base.join(APP).join("mine"), "x").unwrap();
        settle(Some(base.clone()));
        assert!(base.join(APP).join("mine").is_file());
        assert!(base.join(OLD).is_dir(), "the old folder is left for the person to look at");
    }
}
