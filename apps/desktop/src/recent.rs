//! Opening things, and what was opened lately: folders of cases and slides, from the dialog, a
//! drop on the window or the Dock, Finder's "Open With", and the Recent list.
//!
//! The list is a JSON file of this user's (`~/Library/Application Support/Eosin/recent.json`),
//! read once at launch. Things on a drive that isn't connected stay in it.

use crate::app::{App, Front, MAX_PANES};
use crate::pane::Start;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How many folders are kept, and how many slides: opening slides never pushes out the folders
/// they came from.
const KEEP: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Recent {
    Folder(PathBuf),
    /// One slide, or the slides of a compare tab.
    Slides(Vec<PathBuf>),
}

impl Recent {
    pub fn is_folder(&self) -> bool {
        matches!(self, Recent::Folder(_))
    }

    pub fn paths(&self) -> &[PathBuf] {
        match self {
            Recent::Folder(p) => std::slice::from_ref(p),
            Recent::Slides(p) => p,
        }
    }

    /// The folder's name, or the slides' file names without their extensions.
    pub fn title(&self) -> String {
        let part = |p: &PathBuf| if self.is_folder() { p.file_name() } else { p.file_stem() }.unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
        self.paths().iter().map(part).collect::<Vec<_>>().join(" | ")
    }

    /// The name of the folder it's in.
    pub fn folder_name(&self) -> String {
        self.paths().first().and_then(|p| p.parent()?.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The folder it's in, from `~` when that's in the home folder.
    pub fn place(&self) -> String {
        let Some(dir) = self.paths().first().and_then(|p| p.parent()) else { return String::new() };
        match wsi_places::home().and_then(|h| dir.strip_prefix(h).ok().map(Path::to_path_buf)) {
            Some(rest) => Path::new("~").join(rest).to_string_lossy().trim_end_matches('/').to_string(),
            None => dir.to_string_lossy().into_owned(),
        }
    }
}

pub struct Store {
    file: PathBuf,
    /// Newest first.
    items: Vec<Recent>,
}

/// Where the list lives.
pub fn default_file() -> PathBuf {
    wsi_places::data_root().join("recent.json")
}

impl Store {
    /// The list in `file`: empty when there is none or it can't be read.
    pub fn open(file: PathBuf) -> Store {
        let items = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Store { file, items }
    }

    pub fn items(&self) -> &[Recent] {
        &self.items
    }

    pub fn add(&mut self, item: Recent) {
        if self.items.first() == Some(&item) {
            return;
        }
        self.items.retain(|i| *i != item);
        self.items.insert(0, item);
        let mut kept = [0, 0];
        self.items.retain(|i| {
            let n = &mut kept[i.is_folder() as usize];
            *n += 1;
            *n <= KEEP
        });
        self.save();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.save();
    }

    /// The list is a convenience: when it can't be written, it lasts until the app quits.
    fn save(&self) {
        let write = || {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.file.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&self.items)?)?;
            std::fs::rename(&tmp, &self.file)
        };
        if let Err(e) = write() {
            eprintln!("eosin: couldn't save the recent list: {e}");
        }
    }
}

/// Whether the viewer opens `path`: a folder, or a file with a slide's extension.
pub fn opens(path: &Path) -> bool {
    wsi_library::is_slide(path) || path.is_dir()
}

impl App {
    /// Opens what a person handed over: a folder as the library, else the slides, side by side
    /// when there are several.
    pub fn open_paths(&mut self, paths: &[PathBuf]) {
        if let Some(folder) = paths.iter().find(|p| p.is_dir()) {
            return self.open_library(folder);
        }
        let slides: Vec<PathBuf> = paths.iter().filter(|p| wsi_library::is_slide(p)).cloned().collect();
        match slides.as_slice() {
            [] => self.notify("Eosin opens folders and slide files"),
            [one] => self.open_slide(one),
            many => {
                self.open_tab(many, Start::Fit);
                if many.len() > MAX_PANES {
                    self.notify(format!("Opened the first {MAX_PANES} of {} slides", many.len()));
                }
            }
        }
    }

    /// Opens an item of the Recent list again.
    pub fn open_recent(&mut self, item: &Recent) {
        match item.paths().iter().find(|p| !p.exists()) {
            Some(gone) => self.notify(format!("Can't find {}. It was moved, or its drive isn't connected", gone.file_name().unwrap_or_default().to_string_lossy())),
            None => self.open_paths(item.paths()),
        }
    }

    /// Asks for the recent slides' pictures while the start screen shows, each once.
    pub fn want_recent_thumbs(&mut self) {
        if !self.at_start() {
            return;
        }
        let paths: Vec<PathBuf> = self.recent.items().iter().filter(|r| !r.is_folder()).flat_map(|r| r.paths()).cloned().collect();
        for p in paths {
            self.want_thumb(&p);
        }
    }

    /// Whether the start screen shows: the library is in front with nothing in it.
    pub fn at_start(&self) -> bool {
        self.front == Front::Library && self.library.as_ref().is_none_or(|l| l.cases.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsi-recent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("recent.json")
    }

    fn slide(n: usize) -> Recent {
        Recent::Slides(vec![format!("/slides/AB-100{n}.svs").into()])
    }

    #[test]
    fn newest_first_once_each_and_kept_across_launches() {
        let f = file("order");
        let mut s = Store::open(f.clone());
        s.add(slide(1));
        s.add(slide(2));
        s.add(slide(1));
        assert_eq!(s.items(), [slide(1), slide(2)]);
        assert_eq!(Store::open(f.clone()).items(), s.items());
        s.clear();
        assert!(Store::open(f).items().is_empty());
    }

    #[test]
    fn many_slides_never_push_out_a_folder() {
        let mut s = Store::open(file("cap"));
        let folder = Recent::Folder("/slides".into());
        s.add(folder.clone());
        (0..9).for_each(|n| s.add(slide(n)));
        assert_eq!(s.items().len(), KEEP + 1);
        assert_eq!(s.items().last(), Some(&folder));
    }

    #[test]
    fn an_unreadable_list_starts_empty() {
        let f = file("bad");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "not json").unwrap();
        assert!(Store::open(f).items().is_empty());
    }

    #[test]
    fn titles_name_the_folder_or_the_slides() {
        assert_eq!(Recent::Folder("/a/Study 1.2".into()).title(), "Study 1.2");
        let two = Recent::Slides(vec!["/a/AB-1001-HE.svs".into(), "/a/AB-1001-Ki67.svs".into()]);
        assert_eq!((two.title().as_str(), two.place().as_str(), two.folder_name().as_str()), ("AB-1001-HE | AB-1001-Ki67", "/a", "a"));
    }
}
