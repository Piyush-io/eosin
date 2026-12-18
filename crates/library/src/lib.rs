//! A folder of slides as cases: one case a subfolder (or the folder itself when the slides sit
//! in it), each slide with what its file name says. Pure file-system work: no slide is opened.

pub mod stain;

use serde::Serialize;
use std::path::{Path, PathBuf};
pub use stain::{HE, SlideName, parse};

/// File extensions OpenSlide reads.
pub const SLIDE_EXTENSIONS: &[&str] = &["svs", "tif", "tiff", "ndpi", "vms", "vmu", "scn", "mrxs", "svslide", "bif", "dcm"];

#[derive(Clone, Debug, Serialize)]
pub struct SlideEntry {
    pub path: PathBuf,
    /// The file name without its extension.
    pub stem: String,
    pub name: SlideName,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Case {
    /// The case as its slides name it (`AB-1001`), else the folder's name.
    pub name: String,
    pub folder: PathBuf,
    /// H&E first, then by block and stain.
    pub slides: Vec<SlideEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Library {
    pub root: PathBuf,
    pub cases: Vec<Case>,
}

impl Library {
    pub fn slide_count(&self) -> usize {
        self.cases.iter().map(|c| c.slides.len()).sum()
    }

    /// Every slide, case by case.
    pub fn slides(&self) -> impl Iterator<Item = &SlideEntry> {
        self.cases.iter().flat_map(|c| c.slides.iter())
    }
}

pub fn is_slide(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| SLIDE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Reads `root`: each subfolder holding slides is a case; slides directly in `root` are one more.
pub fn scan(root: &Path) -> std::io::Result<Library> {
    let mut cases = Vec::new();
    let mut loose = Vec::new();
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        let path = entry.path();
        if ft.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            dirs.push(path);
        } else if ft.is_file() && is_slide(&path) {
            loose.push(path);
        }
    }
    dirs.sort();
    for dir in dirs {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() && is_slide(&entry.path()) {
                files.push(entry.path());
            }
        }
        if !files.is_empty() {
            cases.push(case_of(&dir, files));
        }
    }
    if !loose.is_empty() {
        cases.insert(0, case_of(root, loose));
    }
    Ok(Library { root: root.to_path_buf(), cases })
}

fn case_of(folder: &Path, files: Vec<PathBuf>) -> Case {
    let mut slides: Vec<SlideEntry> = files
        .into_iter()
        .map(|path| {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            SlideEntry { name: parse(&stem), stem, bytes, path }
        })
        .collect();
    slides.sort_by(|a, b| {
        (!a.name.is_he(), &a.name.block, a.name.stain.to_ascii_lowercase(), &a.name.note, &a.stem).cmp(&(!b.name.is_he(), &b.name.block, b.name.stain.to_ascii_lowercase(), &b.name.note, &b.stem))
    });
    // The case its slides agree on, else the folder's name up to its first space ("AB-1001- 14
    // SLIDES" reads as "AB-1001").
    let named = slides.iter().filter_map(|s| s.name.case.clone()).next();
    let folder_name = folder.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = named.unwrap_or_else(|| folder_name.split(' ').next().unwrap_or(&folder_name).trim_end_matches('-').to_string());
    Case { name, folder: folder.to_path_buf(), slides }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_case_folders_and_orders_he_first() {
        let root = std::env::temp_dir().join(format!("wsi-lib-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let case = root.join("AB-1001- 14 SLIDES");
        std::fs::create_dir_all(&case).unwrap();
        for f in ["AB-1001-25C-BCL-6.svs", "AB-1001-25A.svs", "AB-1001-25A-CD5.svs", "notes.txt"] {
            std::fs::write(case.join(f), b"x").unwrap();
        }
        std::fs::create_dir_all(root.join("empty")).unwrap();
        let lib = scan(&root).unwrap();
        assert_eq!(lib.cases.len(), 1);
        let c = &lib.cases[0];
        assert_eq!(c.name, "AB-1001");
        let stains: Vec<String> = c.slides.iter().map(|s| s.name.label()).collect();
        assert_eq!(stains, ["H&E", "CD5", "BCL-6"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
