//! The raw viewing log of a read, in the `CaptureLog` shape (spec `0.1`), sampled by fixed
//! rules: pans at most every 150 ms, zooms every 500 ms, one `settled` sample
//! once the view has been still 150 ms, a switch of slide at once, duplicates dropped; idle
//! after two minutes without input, back-dated to the last input.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The log format (`CAPTURE_SPEC_VERSION`).
pub const SPEC: &str = "0.1";
pub const MAX_EVENTS: usize = 50_000;
pub const PAN_THROTTLE_MS: f64 = 150.0;
pub const ZOOM_THROTTLE_MS: f64 = 500.0;
pub const SETTLE_MS: f64 = 150.0;
pub const IDLE_MS: f64 = 120_000.0;

/// A rectangle of a slide in level-0 pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Viewport {
    /// From `[x0, y0, x1, y1]`.
    pub fn from_corners(r: [f64; 4]) -> Viewport {
        let (x0, x1) = (r[0].min(r[2]), r[0].max(r[2]));
        let (y0, y1) = (r[1].min(r[3]), r[1].max(r[3]));
        Viewport { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    pub fn corners(&self) -> [f64; 4] {
        [self.x, self.y, self.x + self.w, self.y + self.h]
    }

    pub fn area(&self) -> f64 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub fn center(&self) -> [f64; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }

    /// Kept inside a `width` × `height` slide (the view can show beyond its edges).
    pub fn clipped(&self, width: f64, height: f64) -> Viewport {
        let [x0, y0, x1, y1] = self.corners();
        Viewport::from_corners([x0.clamp(0.0, width), y0.clamp(0.0, height), x1.clamp(0.0, width), y1.clamp(0.0, height)])
    }

    pub fn intersection(&self, o: &Viewport) -> f64 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        w.max(0.0) * h.max(0.0)
    }

    /// Intersection over union.
    pub fn iou(&self, o: &Viewport) -> f64 {
        let i = self.intersection(o);
        let u = self.area() + o.area() - i;
        if u > 0.0 { i / u } else { 0.0 }
    }

    pub fn union(&self, o: &Viewport) -> Viewport {
        let (a, b) = (self.corners(), o.corners());
        Viewport::from_corners([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }

    /// Rounded to whole pixels, as the log stores boxes.
    pub fn rounded(&self) -> Viewport {
        Viewport { x: self.x.round(), y: self.y.round(), w: self.w.round(), h: self.h.round() }
    }
}

/// One thing that happened in a read (`CaptureEvent`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    /// Milliseconds since the read started, from a monotonic clock.
    pub t_ms: f64,
    pub kind: String,
    /// The slide: `slide:<path>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
    /// Effective magnification (scan objective × screen pixels per level-0 pixel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mag: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

impl Event {
    pub fn settled(&self) -> bool {
        self.payload.as_ref().and_then(|p| p.get("settled")).and_then(Value::as_bool) == Some(true)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub task_id: String,
    pub mode: String,
    /// RFC 3339, UTC.
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

/// A read's log (`CaptureLog`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Log {
    pub spec: String,
    pub session: SessionInfo,
    pub events: Vec<Event>,
    pub truncated: bool,
}

impl Log {
    /// The time of the last event, which is where a read without an end ends.
    pub fn end_ms(&self) -> f64 {
        self.events.last().map_or(0.0, |e| e.t_ms)
    }
}

/// A view as shown: the slide, what of it, how large.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    frame: String,
    viewport: Viewport,
    mag: Option<f64>,
    /// Screen pixels per level-0 pixel.
    zoom: f64,
    mag_from: Option<&'static str>,
    /// Who moved the view there when it wasn't the reader (`agent`).
    driver: Option<&'static str>,
}

impl Shown {
    /// Equal up to a pixel's jitter (the platform drops duplicate view signatures).
    fn same(&self, o: &Shown) -> bool {
        let tol = self.viewport.w.abs().max(1.0) * 0.001;
        let v = (self.viewport.corners(), o.viewport.corners());
        self.frame == o.frame && v.0.iter().zip(v.1).all(|(a, b)| (a - b).abs() <= tol) && (self.zoom - o.zoom).abs() <= self.zoom * 1e-3
    }
}

/// Records a read as the viewer shows it. Times come in as milliseconds on the caller's
/// monotonic clock; the log counts from the first.
pub struct Recorder {
    log: Log,
    seq: u64,
    start_ms: Option<f64>,
    /// The view now shown, and since when.
    view: Option<(Shown, f64)>,
    /// The last view written, and when.
    written: Option<(Shown, f64)>,
    settled_written: bool,
    last_input_ms: Option<f64>,
    idle: bool,
    focused: bool,
    frames: Vec<String>,
    dirty: bool,
    /// Who moves the view now, when it isn't the reader.
    driver: Option<&'static str>,
}

impl Recorder {
    /// A read named `task_id`, begun at `unix_seconds`.
    pub fn new(task_id: impl Into<String>, unix_seconds: f64, user_agent: Option<String>) -> Recorder {
        let session = SessionInfo { task_id: task_id.into(), mode: "read".into(), started_at: rfc3339(unix_seconds), user_agent };
        Recorder { log: Log { spec: SPEC.into(), session, events: Vec::new(), truncated: false }, seq: 0, start_ms: None, view: None, written: None, settled_written: false, last_input_ms: None, idle: false, focused: true, frames: Vec::new(), dirty: false, driver: None }
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    /// Whether events were written since the last call.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Views shown from now on were moved there by `driver` (`Some("agent")`), not the reader,
    /// until the reader's next input (or `None`) gives the view back.
    pub fn drive(&mut self, driver: Option<&'static str>) {
        self.driver = driver;
    }

    /// A save of the log failed: it is still to be written.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// `now_ms` on the log's clock (ms since the read began): where a read still going ends.
    pub fn elapsed(&self, now_ms: f64) -> f64 {
        self.start_ms.map_or(0.0, |s| (now_ms - s).max(0.0))
    }

    /// The read ends: the view held is written, and the end marked, so the last stay has its
    /// length.
    pub fn end(&mut self, now_ms: f64) {
        self.flush(now_ms);
        self.record(now_ms, "session_end", None, None, None, None);
    }

    fn t(&mut self, now_ms: f64) -> f64 {
        let start = *self.start_ms.get_or_insert(now_ms);
        ((now_ms - start).max(0.0) * 10.0).round() / 10.0
    }

    /// Writes an event; returns its `seq` (none once the log is full).
    pub fn record(&mut self, now_ms: f64, kind: &str, frame: Option<&str>, viewport: Option<Viewport>, mag: Option<f64>, payload: Option<Value>) -> Option<u64> {
        if self.log.events.is_empty() && kind != "session_start" {
            self.record(now_ms, "session_start", None, None, None, None);
        }
        if self.log.events.len() >= MAX_EVENTS {
            self.dirty |= !self.log.truncated;
            self.log.truncated = true;
            return None;
        }
        let t_ms = self.t(now_ms);
        self.seq += 1;
        self.log.events.push(Event { seq: self.seq, t_ms, kind: kind.into(), frame_ref: frame.map(str::to_string), viewport: viewport.map(|v| v.rounded()), mag: mag.map(|m| (m * 1000.0).round() / 1000.0), payload });
        self.dirty = true;
        Some(self.seq)
    }

    /// A slide opened (once a read): its size, objective and microns per level-0 pixel.
    pub fn open_frame(&mut self, now_ms: f64, frame: &str, width: u64, height: u64, objective_power: Option<f64>, mpp: Option<f64>) {
        if self.frames.iter().any(|f| f == frame) {
            return;
        }
        self.frames.push(frame.to_string());
        self.record(now_ms, "frame_open", Some(frame), None, None, Some(json!({ "width": width, "height": height, "objective_power": objective_power, "mpp": mpp })));
    }

    /// The view shown now. Returns when to call [`Self::tick`] next (ms), if a sample is due.
    pub fn view(&mut self, now_ms: f64, frame: &str, viewport: Viewport, mag: Option<f64>, zoom: f64, mag_from: Option<&'static str>) -> Option<f64> {
        let shown = Shown { frame: frame.to_string(), viewport, mag, zoom, mag_from, driver: self.driver };
        if self.view.as_ref().is_some_and(|(v, _)| v.same(&shown)) {
            return self.next_due(now_ms);
        }
        let switched = self.view.as_ref().is_none_or(|(v, _)| v.frame != shown.frame);
        self.view = Some((shown, now_ms));
        self.settled_written = false;
        if switched {
            self.write_view(now_ms, false);
        }
        self.tick(now_ms)
    }

    /// Writes what's due: a held view once its throttle passed, the settled sample, idle.
    /// Returns when to call again (ms), if anything is still due. Nothing is sampled while the
    /// window is in the background: that time is never time looking.
    pub fn tick(&mut self, now_ms: f64) -> Option<f64> {
        if !self.focused {
            return None;
        }
        if let (Some((v, _)), written) = (&self.view, &self.written) {
            let pending = written.as_ref().is_none_or(|(w, _)| !w.same(v));
            if pending && now_ms >= self.throttle_until() {
                self.write_view(now_ms, false);
            }
        }
        if let Some((_, since)) = &self.view
            && !self.settled_written
            && now_ms - since >= SETTLE_MS
        {
            self.write_view(now_ms, true);
        }
        if let Some(last) = self.last_input_ms
            && !self.idle
            && now_ms - last >= IDLE_MS
        {
            let last_t = self.t(last);
            self.record(now_ms, "idle_start", None, None, None, Some(json!({ "last_input_t_ms": last_t })));
            self.idle = true;
        }
        self.next_due(now_ms)
    }

    /// When the reader goes idle if nothing happens (ms), so a timer can be set for it.
    pub fn idle_due(&self) -> Option<f64> {
        self.last_input_ms.filter(|_| !self.idle).map(|t| t + IDLE_MS)
    }

    fn next_due(&self, now_ms: f64) -> Option<f64> {
        if !self.focused {
            return None;
        }
        let (v, since) = self.view.as_ref()?;
        let pending = self.written.as_ref().is_none_or(|(w, _)| !w.same(v));
        let mut due: Option<f64> = None;
        if pending {
            due = Some(self.throttle_until());
        }
        if !self.settled_written {
            let s = since + SETTLE_MS;
            due = Some(due.map_or(s, |d| d.min(s)));
        }
        due.map(|d| d.max(now_ms))
    }

    /// When the held view may be written: a zoom waits longer than a pan.
    fn throttle_until(&self) -> f64 {
        match (&self.view, &self.written) {
            (Some((v, _)), Some((w, at))) => {
                let zoomed = (v.zoom - w.zoom).abs() > w.zoom * 1e-3;
                at + if zoomed { ZOOM_THROTTLE_MS } else { PAN_THROTTLE_MS }
            }
            _ => 0.0,
        }
    }

    fn write_view(&mut self, now_ms: f64, settled: bool) {
        let Some((v, _)) = self.view.clone() else { return };
        if settled {
            self.settled_written = true;
        }
        let mut payload = json!({ "image_zoom": (v.zoom * 1e6).round() / 1e6, "settled": settled, "rotation": 0 });
        if let Some(from) = v.mag_from {
            payload["mag_from"] = json!(from);
        }
        if let Some(by) = v.driver {
            payload["driver"] = json!(by);
        }
        self.record(now_ms, "view", Some(&v.frame), Some(v.viewport), v.mag, Some(payload));
        self.written = Some((v, now_ms));
    }

    /// A view still held back is written now (before attention changes and at the end).
    pub fn flush(&mut self, now_ms: f64) {
        if let Some((v, _)) = &self.view
            && self.written.as_ref().is_none_or(|(w, _)| !w.same(v))
        {
            self.write_view(now_ms, false);
        }
    }

    /// The reader pressed, dragged, scrolled or typed.
    pub fn input(&mut self, now_ms: f64) {
        self.last_input_ms = Some(now_ms);
        // The reader acts: what is shown next is theirs again.
        self.driver = None;
        if self.idle {
            self.idle = false;
            self.record(now_ms, "idle_end", None, None, None, None);
            self.resume(now_ms);
        }
    }

    /// The window gained or lost focus: time away is never time looking.
    pub fn focus(&mut self, now_ms: f64, focused: bool) {
        if focused == self.focused {
            return;
        }
        self.flush(now_ms);
        self.focused = focused;
        self.record(now_ms, if focused { "focus_gained" } else { "focus_lost" }, None, None, None, None);
        if focused {
            self.resume(now_ms);
        }
    }

    /// No slide is shown (the library is in front): the view held ends here.
    pub fn hide(&mut self, now_ms: f64) {
        if self.view.is_none() {
            return;
        }
        self.flush(now_ms);
        self.view = None;
        self.written = None;
        self.record(now_ms, "view_hidden", None, None, None, None);
    }

    /// Back after time away: the view still shown starts a new stay, written now.
    fn resume(&mut self, now_ms: f64) {
        if let Some((_, since)) = &mut self.view {
            *since = now_ms;
            self.written = None;
            self.settled_written = false;
            self.write_view(now_ms, false);
        }
    }
}

/// `unix_seconds` as RFC 3339 in UTC, to the millisecond.
pub fn rfc3339(unix_seconds: f64) -> String {
    let ms = (unix_seconds * 1000.0).round() as i64;
    let (secs, milli) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{milli:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(x: f64) -> Viewport {
        Viewport { x, y: 0.0, w: 1000.0, h: 800.0 }
    }

    fn kinds(r: &Recorder) -> Vec<(String, f64, bool)> {
        r.log().events.iter().map(|e| (e.kind.clone(), e.t_ms, e.settled())).collect()
    }

    #[test]
    fn views_are_sampled_at_the_capture_rates() {
        let mut r = Recorder::new("t", 0.0, None);
        r.input(1000.0);
        // A new slide is written at once; the settled sample follows 150 ms of stillness.
        r.view(1000.0, "slide:a", vp(0.0), Some(10.0), 0.25, Some("objective"));
        r.tick(1100.0);
        r.tick(1150.0);
        // A pan held back to 150 ms after the last write, then written.
        r.view(1200.0, "slide:a", vp(10.0), Some(10.0), 0.25, None);
        r.view(1250.0, "slide:a", vp(20.0), Some(10.0), 0.25, None);
        assert_eq!(r.tick(1260.0), Some(1300.0));
        r.tick(1300.0);
        // A zoom waits 500 ms.
        r.view(1310.0, "slide:a", vp(20.0), Some(20.0), 0.5, None);
        assert_eq!(r.tick(1320.0), Some(1460.0));
        let ks = kinds(&r);
        assert_eq!(ks[0].0, "session_start");
        assert_eq!(ks[1], ("view".into(), 0.0, false));
        assert_eq!(ks[2], ("view".into(), 150.0, true));
        assert_eq!(ks[3], ("view".into(), 300.0, false));
        assert_eq!(ks.len(), 4);
    }

    #[test]
    fn idle_is_back_dated_and_attention_flushes_the_view() {
        let mut r = Recorder::new("t", 0.0, None);
        r.input(0.0);
        r.view(0.0, "slide:a", vp(0.0), Some(5.0), 0.1, None);
        r.view(50.0, "slide:a", vp(5.0), Some(5.0), 0.1, None);
        r.focus(60.0, false);
        r.focus(60.0, false);
        r.focus(5000.0, true);
        r.input(6000.0);
        r.tick(6000.0 + IDLE_MS);
        r.input(6000.0 + IDLE_MS + 10.0);
        let ks: Vec<String> = r.log().events.iter().map(|e| e.kind.clone()).collect();
        // Back from away and from idle, the view still shown is written again.
        assert_eq!(ks, ["session_start", "view", "view", "focus_lost", "focus_gained", "view", "view", "idle_start", "idle_end", "view"]);
        let idle = r.log().events.iter().find(|e| e.kind == "idle_start").unwrap();
        assert_eq!(idle.payload.as_ref().unwrap()["last_input_t_ms"], 6000.0);
    }

    #[test]
    fn the_log_stops_at_its_cap_and_says_so() {
        let mut r = Recorder::new("t", 0.0, None);
        // `session_start` is the first event.
        for i in 1..MAX_EVENTS {
            r.record(i as f64, "x", None, None, None, None);
        }
        assert_eq!(r.log().events.len(), MAX_EVENTS);
        r.take_dirty();
        for i in 0..5 {
            r.record((MAX_EVENTS + i) as f64, "x", None, None, None, None);
        }
        assert_eq!(r.log().events.len(), MAX_EVENTS);
        assert!(r.log().truncated);
        // The flag came after the last save: it is still to be written.
        assert!(r.take_dirty());
    }

    #[test]
    fn views_an_agent_moved_are_the_agent_s_until_the_reader_acts() {
        let mut r = Recorder::new("t", 0.0, None);
        r.drive(Some("agent"));
        r.view(0.0, "slide:a", vp(0.0), Some(10.0), 0.25, None);
        r.input(500.0);
        r.view(500.0, "slide:b", vp(0.0), Some(10.0), 0.25, None);
        let by: Vec<Option<&Value>> = r.log().events.iter().filter(|e| e.kind == "view").map(|e| e.payload.as_ref().and_then(|p| p.get("driver"))).collect();
        assert_eq!(by, [Some(&json!("agent")), None]);
    }

    #[test]
    fn times_read_as_rfc3339() {
        assert_eq!(rfc3339(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339(1_766_016_000.25), "2025-12-18T00:00:00.250Z");
    }

    #[test]
    fn boxes_overlap_as_expected() {
        let a = Viewport { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let b = Viewport { x: 50.0, y: 0.0, w: 100.0, h: 100.0 };
        assert!((a.iou(&b) - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(a.union(&b), Viewport { x: 0.0, y: 0.0, w: 150.0, h: 100.0 });
        assert_eq!(Viewport { x: -10.0, y: -10.0, w: 50.0, h: 50.0 }.clipped(30.0, 30.0), Viewport { x: 0.0, y: 0.0, w: 30.0, h: 30.0 });
    }
}
