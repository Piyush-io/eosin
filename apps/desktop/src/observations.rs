//! Observations: what the pathologist says about a slide, typed or dictated through Hex, each
//! anchored to the view it was made at (level-0 pixels and magnification). They are clinical
//! notes, kept per slide across sessions in a JSON file of this user's (`~/Library/Application
//! Support/Eosin/observations/<hash>.json`, named as the annotations are). The viewing
//! trail that goes with them is the capture log (`wsi_capture`).

use wsi_capture::Viewport;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Said {
    Typed,
    /// Through Hex: machine speech recognition, so words can be misheard.
    Dictated,
    /// By an agent over the control socket.
    Agent,
}

impl Said {
    pub fn label(self) -> &'static str {
        match self {
            Said::Typed => "typed",
            Said::Dictated => "dictated",
            Said::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub id: u64,
    /// Seconds since the Unix epoch.
    pub at: f64,
    pub text: String,
    pub said: Said,
    /// What was on screen, in level-0 pixels.
    pub viewport: Viewport,
    pub magnification: Option<f64>,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    slide: PathBuf,
    observations: Vec<Observation>,
    /// The id the next observation takes: ids are never reused, so a reference to a deleted
    /// one (in the capture log, in an answer) never points at another.
    #[serde(default)]
    next_id: u64,
}

/// A slide's observations as read: or why its file couldn't be (it is then never written over).
type Loaded = Result<File, String>;

/// Where observations live: `WSI_OBSERVATIONS_DIR`, else the app's data folder.
pub fn default_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WSI_OBSERVATIONS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    wsi_places::data_root().join("observations")
}

/// Seconds since the Unix epoch, now.
pub fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub struct Store {
    dir: PathBuf,
    loaded: HashMap<PathBuf, Loaded>,
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir, loaded: HashMap::new() }
    }

    fn file(&self, slide: &Path) -> PathBuf {
        wsi_slide::pack::cache_dir_for(&self.dir, slide).with_extension("json")
    }

    /// A slide's observations, read from disk the first time (none if its file is unreadable).
    pub fn of(&mut self, slide: &Path) -> &[Observation] {
        match self.load(slide) {
            Ok(f) => &f.observations,
            Err(_) => &[],
        }
    }

    fn load(&mut self, slide: &Path) -> &mut Loaded {
        if !self.loaded.contains_key(slide) {
            let path = self.file(slide);
            let read = match std::fs::read(&path) {
                Ok(b) => serde_json::from_slice::<File>(&b).map_err(|e| format!("{} can't be read ({e}); it was left as it is", path.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(File { slide: slide.to_path_buf(), ..File::default() }),
                Err(e) => Err(format!("{} can't be read: {e}", path.display())),
            };
            self.loaded.insert(slide.to_path_buf(), read);
        }
        self.loaded.get_mut(slide).expect("inserted above")
    }

    /// The observations already read (for drawing: never touches the disk).
    pub fn cached(&self, slide: &Path) -> &[Observation] {
        match self.loaded.get(slide) {
            Some(Ok(f)) => &f.observations,
            _ => &[],
        }
    }

    /// Records an observation made at `viewport`; returns it with its id.
    pub fn add(&mut self, slide: &Path, text: &str, said: Said, viewport: Viewport, magnification: Option<f64>) -> Result<Observation, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("an observation needs some text".into());
        }
        let f = self.load(slide).as_mut().map_err(|e| e.clone())?;
        // Files from before the counter: past the highest id there.
        let id = f.next_id.max(f.observations.iter().map(|o| o.id).max().unwrap_or(0) + 1);
        f.next_id = id + 1;
        let o = Observation { id, at: unix_now(), text: text.to_string(), said, viewport, magnification };
        f.observations.push(o.clone());
        self.save(slide)?;
        Ok(o)
    }

    /// Removes one observation (`Some(id)`) or all; how many went.
    pub fn remove(&mut self, slide: &Path, id: Option<u64>) -> Result<usize, String> {
        let f = self.load(slide).as_mut().map_err(|e| e.clone())?;
        let before = f.observations.len();
        f.observations.retain(|o| id.is_some_and(|id| o.id != id));
        let gone = before - f.observations.len();
        if gone > 0 {
            self.save(slide)?;
        }
        Ok(gone)
    }

    fn save(&self, slide: &Path) -> Result<(), String> {
        let Some(Ok(f)) = self.loaded.get(slide) else { return Err("not loaded".into()) };
        let path = self.file(slide);
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let body = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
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
    fn observations_persist_per_slide() {
        let dir = std::env::temp_dir().join(format!("wsi-observations-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let slide = Path::new("/slides/a.svs");
        let vp = Viewport { x: 0.0, y: 0.0, w: 1000.0, h: 800.0 };
        let mut s = Store::new(dir.clone());
        assert!(s.add(slide, "   ", Said::Typed, vp, Some(10.0)).is_err());
        let o = s.add(slide, "Sheets of large atypical cells", Said::Dictated, vp, Some(20.0)).unwrap();
        assert_eq!(o.id, 1);
        let mut again = Store::new(dir.clone());
        assert_eq!(again.of(slide).len(), 1);
        assert_eq!(again.of(slide)[0].said, Said::Dictated);
        assert_eq!(again.remove(slide, None).unwrap(), 1);
        // Ids are never reused, even after the newest was deleted.
        assert_eq!(again.add(slide, "Necrosis", Said::Typed, vp, None).unwrap().id, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_file_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("wsi-observations-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let slide = Path::new("/slides/b.svs");
        let mut s = Store::new(dir.clone());
        let file = s.file(slide);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, b"{ not json").unwrap();
        assert!(s.of(slide).is_empty());
        let vp = Viewport { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        assert!(s.add(slide, "x", Said::Typed, vp, None).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
