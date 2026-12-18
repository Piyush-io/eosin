//! The observation layer in the app: the read's capture log (`wsi_capture`), written silently as
//! the viewer is used and saved beside the other per-user files, and the steps of each slide's
//! read for the copilot and agents (which infer why a place was looked at; nobody is asked).
//!
//! The log is this user's, on this machine (`<data folder>/capture/
//! <read>.json`); `WSI_CAPTURE=0` turns recording off.

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use wsi_capture::steps::{RULES, Summary};
use wsi_capture::{Frame, Recorder, Step, Viewport};

/// How often the log is written while it changes.
const SAVE_EVERY_MS: f64 = 5000.0;

/// The capture log's name for a slide.
pub fn frame_ref(path: &Path) -> String {
    format!("slide:{}", path.display())
}

/// Where capture logs live: `WSI_CAPTURE_DIR`, else the app's data folder.
pub fn default_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WSI_CAPTURE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    wsi_places::data_root().join("capture")
}

/// Writes a log to `<dir>/<task id>.json` atomically (a temp file renamed over it).
fn write_log(dir: &Path, log: &wsi_capture::Log) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", log.session.task_id));
    let body = serde_json::to_vec(log).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub struct Layer {
    pub recorder: Recorder,
    /// `None`: recording is off.
    dir: Option<PathBuf>,
    clock: Instant,
    saved_ms: f64,
    /// The steps and summary last made for each slide.
    steps: HashMap<PathBuf, (Vec<Step>, Summary)>,
}

impl Layer {
    pub fn new(dir: Option<PathBuf>) -> Layer {
        let unix = crate::observations::unix_now();
        let task = format!("read-{}-{}", unix as u64, std::process::id());
        let agent = Some(format!("eosin/{} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS));
        Layer { recorder: Recorder::new(task, unix, agent), dir, clock: Instant::now(), saved_ms: 0.0, steps: HashMap::new() }
    }

    /// Recording as configured: off with `WSI_CAPTURE=0`.
    pub fn from_env() -> Layer {
        let on = std::env::var("WSI_CAPTURE").map_or(true, |v| v != "0");
        Layer::new(on.then(default_dir))
    }

    pub fn recording(&self) -> bool {
        self.dir.is_some()
    }

    /// Milliseconds on the app's monotonic clock.
    pub fn now_ms(&self) -> f64 {
        self.clock.elapsed().as_secs_f64() * 1000.0
    }

    /// Moves the clock on so that now reads `ms`, after a read was replayed into the recorder
    /// at explicit times (headless scenes); never moves it back.
    pub fn resume_at(&mut self, ms: f64) {
        let ahead = std::time::Duration::from_secs_f64((ms - self.now_ms()).max(0.0) / 1000.0);
        if let Some(earlier) = self.clock.checked_sub(ahead) {
            self.clock = earlier;
        }
    }

    /// Records an event now (nothing when recording is off).
    pub fn record(&mut self, kind: &str, slide: Option<&Path>, viewport: Option<Viewport>, mag: Option<f64>, payload: Option<Value>) -> Option<u64> {
        if !self.recording() {
            return None;
        }
        let now = self.now_ms();
        self.recorder.record(now, kind, slide.map(frame_ref).as_deref(), viewport, mag, payload)
    }

    /// The reader did something.
    pub fn input(&mut self) {
        if self.recording() {
            let now = self.now_ms();
            self.recorder.input(now);
        }
    }

    /// Writes the log if it changed and the last write is old enough (`force`: now).
    pub fn save(&mut self, force: bool) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let now = self.now_ms();
        if !force && now - self.saved_ms < SAVE_EVERY_MS {
            return Ok(());
        }
        if !self.recorder.take_dirty() {
            return Ok(());
        }
        self.saved_ms = now;
        let written = write_log(dir, self.recorder.log());
        if written.is_err() {
            // Not on disk: the next save tries again.
            self.recorder.mark_dirty();
        }
        written
    }

    /// The path of this read's log file, when recording.
    pub fn file(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{}.json", self.recorder.log().session.task_id)))
    }

    /// A slide's steps and summary for this read up to now (`size`: its level-0 size). The
    /// open view still counts, so this is made on every call (on demand, never per frame).
    pub fn read(&mut self, slide: &Path, size: (u64, u64)) -> (&[Step], &Summary) {
        let end = self.recorder.elapsed(self.now_ms());
        let frame = Frame { reference: frame_ref(slide), width: size.0 as f64, height: size.1 as f64 };
        let log = self.recorder.log();
        let steps = wsi_capture::steps::steps(log, &frame, &RULES, end);
        let summary = wsi_capture::steps::summary(log, &frame, &steps, end);
        let (steps, summary) = self.steps.entry(slide.to_path_buf()).insert_entry((steps, summary)).into_mut();
        (steps, summary)
    }

    /// The steps last made for a slide (for the view: never recomputes).
    pub fn cached_steps(&self, slide: &Path) -> &[Step] {
        self.steps.get(slide).map_or(&[], |(s, _)| s.as_slice())
    }

    /// Views shown from now on were moved by an agent (`true`, until the reader's next input)
    /// or by the reader (`false`).
    pub fn agent_driving(&mut self, on: bool) {
        self.recorder.drive(on.then_some("agent"));
    }

    /// Closes the read (the app quits): the open view ends now and the log is written.
    pub fn end(&mut self) -> Result<(), String> {
        if self.recording() {
            let now = self.now_ms();
            self.recorder.end(now);
        }
        self.save(true)
    }
}
