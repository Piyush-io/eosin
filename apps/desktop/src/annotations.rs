//! Marks and annotations on slides: points, boxes and lines in level-0 pixels, each with a
//! label, kept per slide in a JSON file of this user's (`~/Library/Application Support/
//! Eosin/annotations/<hash>.json`, the hash of the slide's path, as the pyramid cache
//! names its folders). The slide files are never written.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// One point.
    Point,
    /// A box from one corner to the other.
    Rect,
    /// A line from one end to the other (its length is shown).
    Line,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "point" | "mark" => Some(Kind::Point),
            "rect" | "box" => Some(Kind::Rect),
            "line" => Some(Kind::Line),
            _ => None,
        }
    }

    pub fn points(self) -> usize {
        match self {
            Kind::Point => 1,
            Kind::Rect | Kind::Line => 2,
        }
    }
}

/// Annotation colours that stand out on H&E (pinks, purples) and IHC (browns, blues) alike: no
/// purple, pink or brown. The first is the default.
pub const PALETTE: [(&str, u32); 6] = [("yellow", 0xffd60a), ("green", 0x30d158), ("cyan", 0x64d2ff), ("orange", 0xff9f0a), ("red", 0xff453a), ("white", 0xf5f5f7)];

/// A colour given as a palette name or `#rrggbb`, as `#rrggbb`.
pub fn parse_color(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some((_, rgb)) = PALETTE.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return Some(format!("#{rgb:06x}"));
    }
    let hex = s.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("#{}", hex.to_ascii_lowercase()))
}

fn default_color() -> String {
    format!("#{:06x}", PALETTE[0].1)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub kind: Kind,
    /// Level-0 pixels: one point, or two (corners, or ends).
    pub points: Vec<[f64; 2]>,
    #[serde(default)]
    pub label: String,
    /// `#rrggbb` (files from before colours read as the default).
    #[serde(default = "default_color")]
    pub color: String,
}

impl Annotation {
    /// The colour as `0xrrggbb`.
    pub fn rgb(&self) -> u32 {
        u32::from_str_radix(self.color.trim_start_matches('#'), 16).unwrap_or(PALETTE[0].1)
    }

    /// The box around it (level-0 pixels), at least `min` on each side so a point has room
    /// around it when it is shown.
    pub fn extent(&self, min: f64) -> wsi_capture::Viewport {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &self.points {
            (x0, y0, x1, y1) = (x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1]));
        }
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (w, h) = ((x1 - x0).max(min), (y1 - y0).max(min));
        wsi_capture::Viewport { x: cx - w * 0.5, y: cy - h * 0.5, w, h }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    slide: PathBuf,
    annotations: Vec<Annotation>,
}

pub struct Store {
    dir: PathBuf,
    loaded: HashMap<PathBuf, Vec<Annotation>>,
}

/// Where annotations live: `WSI_ANNOTATIONS_DIR`, else the app's data folder.
pub fn default_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WSI_ANNOTATIONS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    wsi_places::data_root().join("annotations")
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir, loaded: HashMap::new() }
    }

    fn file(&self, slide: &Path) -> PathBuf {
        wsi_slide::pack::cache_dir_for(&self.dir, slide).with_extension("json")
    }

    /// A slide's annotations, read from disk the first time.
    pub fn of(&mut self, slide: &Path) -> &[Annotation] {
        if !self.loaded.contains_key(slide) {
            let list = std::fs::read(self.file(slide)).ok().and_then(|b| serde_json::from_slice::<File>(&b).ok()).map(|f| f.annotations).unwrap_or_default();
            self.loaded.insert(slide.to_path_buf(), list);
        }
        &self.loaded[slide]
    }

    /// The annotations already read (for drawing: never touches the disk).
    pub fn cached(&self, slide: &Path) -> &[Annotation] {
        self.loaded.get(slide).map_or(&[], Vec::as_slice)
    }

    /// Adds an annotation in `color` (a palette name or `#rrggbb`); returns it with its id.
    pub fn add(&mut self, slide: &Path, kind: Kind, points: Vec<[f64; 2]>, label: String, color: &str) -> Result<Annotation, String> {
        if points.len() != kind.points() {
            return Err(format!("a {kind:?} takes {} point(s), got {}", kind.points(), points.len()).to_lowercase());
        }
        let color = parse_color(color).ok_or_else(|| format!("unknown colour {color:?}: use #rrggbb or one of {}", PALETTE.map(|p| p.0).join(", ")))?;
        let id = self.of(slide).iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let a = Annotation { id, kind, points, label, color };
        self.loaded.get_mut(slide).expect("loaded above").push(a.clone());
        self.save(slide)?;
        Ok(a)
    }

    /// Removes one annotation (`Some(id)`) or all; how many went.
    pub fn remove(&mut self, slide: &Path, id: Option<u64>) -> Result<usize, String> {
        self.of(slide);
        let list = self.loaded.get_mut(slide).expect("loaded above");
        let before = list.len();
        list.retain(|a| id.is_some_and(|id| a.id != id));
        let gone = before - list.len();
        if gone > 0 {
            self.save(slide)?;
        }
        Ok(gone)
    }

    fn save(&self, slide: &Path) -> Result<(), String> {
        let path = self.file(slide);
        let list = self.loaded.get(slide).cloned().unwrap_or_default();
        if list.is_empty() {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let body = serde_json::to_vec_pretty(&File { slide: slide.to_path_buf(), annotations: list }).map_err(|e| e.to_string())?;
        // Written whole, then moved into place: a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_persist_per_slide() {
        let dir = std::env::temp_dir().join(format!("wsi-ann-{}", std::process::id()));
        let slide = Path::new("/slides/a.svs");
        let mut s = Store::new(dir.clone());
        let a = s.add(slide, Kind::Point, vec![[10.0, 20.0]], "mitosis".into(), "green").unwrap();
        let b = s.add(slide, Kind::Rect, vec![[0.0, 0.0], [5.0, 5.0]], String::new(), "#FF00aa").unwrap();
        assert_eq!((a.id, b.id), (1, 2));
        assert_eq!((a.color.as_str(), b.color.as_str(), a.rgb()), ("#30d158", "#ff00aa", 0x30d158));
        assert!(s.add(slide, Kind::Line, vec![[0.0, 0.0]], String::new(), "yellow").is_err());
        assert!(s.add(slide, Kind::Point, vec![[0.0, 0.0]], String::new(), "mauve").is_err());
        // A new store reads them back.
        let mut again = Store::new(dir.clone());
        assert_eq!(again.of(slide), &[a.clone(), b.clone()]);
        assert_eq!(again.remove(slide, Some(1)).unwrap(), 1);
        assert_eq!(Store::new(dir.clone()).of(slide), &[b]);
        assert_eq!(again.remove(slide, None).unwrap(), 1);
        assert!(Store::new(dir.clone()).of(slide).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_from_before_colours_read_as_the_default() {
        let a: Annotation = serde_json::from_str(r#"{"id":1,"kind":"point","points":[[1.0,2.0]]}"#).unwrap();
        assert_eq!(a.color, "#ffd60a");
    }
}
