//! A read's log made into steps (rules `pcot-draft-1` and `steps-draft-2`), which follow
//! Pathology-CoT (arXiv:2510.04587 §4.1–4.2):
//!
//! - A **stay** is a view held still; a **movement** is views less than 400 ms apart.
//! - A stay of 1 s or more is an **orient** when it shows half the slide or more, else a
//!   **look** (`<10x-inspect>`). A stay of 300 ms or more at 20x or above is a **peek**.
//! - A movement of 2 s or more below 20x is a **sweep** (Pathology-CoT's PanInspect); one whose
//!   zoom changes more than 2× is travel and no step.
//! - Looks overlapping the step before by IoU ≥ 0.5 merge into it; a later return to the same
//!   place (IoU ≥ 0.5) is a revisit of the first.
//! - Time away (window unfocused, idle) is never looking.

use crate::log::{Log, Viewport};
use serde::{Deserialize, Serialize};

/// This module's rules, named as the platform names its own.
pub const STEPS_VERSION: &str = "wsi-viewer-steps-1 (pcot-draft-1, steps-draft-2)";

/// The thresholds (`discretise.py` `RULES`, `steps.py`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Rules {
    pub inspect_min_stay_ms: f64,
    pub inspect_min_pan_ms: f64,
    pub high_mag_threshold: f64,
    pub peek_min_stay_ms: f64,
    pub pan_gap_ms: f64,
    /// A view showing this share of the slide's area or more orients.
    pub orient_share: f64,
    pub merge_iou: f64,
    /// A movement whose zoom changes more than this is travel.
    pub travel_zoom: f64,
    /// Views this alike (IoU) are one stay.
    pub still_iou: f64,
}

pub const RULES: Rules = Rules { inspect_min_stay_ms: 1000.0, inspect_min_pan_ms: 2000.0, high_mag_threshold: 20.0, peek_min_stay_ms: 300.0, pan_gap_ms: 400.0, orient_share: 0.5, merge_iou: 0.5, travel_zoom: 2.0, still_iou: 0.9 };

/// The objective a magnification is read as (Pathology-CoT bins to the nearest).
pub const OBJECTIVES: [f64; 5] = [2.5, 5.0, 10.0, 20.0, 40.0];
/// The magnification a region counts as read at.
pub const READ_MAG: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Orient,
    Look,
    Sweep,
    Peek,
}

/// How much of the slide's width a view shows (`steps.py` bands).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Overview,
    Low,
    Medium,
    Close,
}

impl Band {
    pub fn of(view_w: f64, slide_w: f64) -> Band {
        let share = view_w / slide_w.max(1.0);
        if share < 0.125 {
            Band::Close
        } else if share < 0.25 {
            Band::Medium
        } else if share < 0.5 {
            Band::Low
        } else {
            Band::Overview
        }
    }
}

/// The slide a frame reference names.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub reference: String,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// `s<n>`, in order.
    pub id: String,
    #[serde(rename = "type")]
    pub kind: StepKind,
    pub t_ms: f64,
    pub end_ms: f64,
    pub dwell_ms: f64,
    #[serde(rename = "box")]
    pub viewport: Viewport,
    /// Share of the slide's area shown.
    pub view_share: f64,
    pub band: Band,
    pub magnification: Option<f64>,
    /// The Pathology-CoT command: `<10x-inspect>`, `<40x-peek>`, `<overview>`.
    pub command: String,
    /// Views merged into it.
    pub parts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisit_of: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimeByView {
    pub overview: f64,
    pub low: f64,
    pub medium: f64,
    pub close: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    pub orient: u32,
    pub look: u32,
    pub sweep: u32,
    pub peek: u32,
    pub revisits: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// The time this slide was the one in front, from its first view to the read's end.
    pub total_ms: f64,
    /// Of it, the time spent looking at it.
    pub active_ms: f64,
    /// Of it, the time away: the window in the background, or nothing touched for two minutes.
    pub away_ms: f64,
    pub time_by_view: TimeByView,
    pub counts: Counts,
    /// Share of the slide's area seen at [`READ_MAG`] or more (64 × 64 grid).
    pub read_share: f64,
}

/// A view sample of one slide and how long it stood, up to the next event that ends it.
#[derive(Clone, Copy, Debug)]
struct Sample {
    t: f64,
    end: f64,
    viewport: Viewport,
    mag: Option<f64>,
    zoom: f64,
}

/// A view held: one or more samples alike.
#[derive(Clone, Copy, Debug)]
struct Stay {
    t: f64,
    end: f64,
    viewport: Viewport,
    mag: Option<f64>,
    zoom: f64,
}

impl Stay {
    fn ms(&self) -> f64 {
        self.end - self.t
    }
}

/// The frame's view samples, each ending at the next view (of any slide), at time away (focus
/// lost, idle, the library in front), or at `end`.
fn samples(log: &Log, frame: &Frame, end: f64) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    let mut open: Option<usize> = None;
    let close = |out: &mut Vec<Sample>, open: &mut Option<usize>, at: f64| {
        if let Some(i) = open.take() {
            out[i].end = at.max(out[i].t);
        }
    };
    for e in &log.events {
        match e.kind.as_str() {
            "view" => {
                close(&mut out, &mut open, e.t_ms);
                // A view an agent moved to is not one the reader chose to look at.
                let by_agent = e.payload.as_ref().and_then(|p| p.get("driver")).is_some();
                if !by_agent
                    && e.frame_ref.as_deref() == Some(frame.reference.as_str())
                    && let Some(v) = e.viewport
                {
                    let zoom = e.payload.as_ref().and_then(|p| p.get("image_zoom")).and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                    out.push(Sample { t: e.t_ms, end: e.t_ms, viewport: v.clipped(frame.width, frame.height), mag: e.mag, zoom });
                    open = Some(out.len() - 1);
                }
            }
            "focus_lost" | "view_hidden" => close(&mut out, &mut open, e.t_ms),
            "idle_start" => {
                let last = e.payload.as_ref().and_then(|p| p.get("last_input_t_ms")).and_then(serde_json::Value::as_f64).unwrap_or(e.t_ms);
                close(&mut out, &mut open, last);
            }
            _ => {}
        }
    }
    close(&mut out, &mut open, end);
    out
}

/// Samples alike, one after another, as stays.
fn stays(samples: &[Sample], rules: &Rules) -> Vec<Stay> {
    let mut out: Vec<Stay> = Vec::new();
    for s in samples {
        if let Some(last) = out.last_mut()
            && (s.t - last.end).abs() < 1.0
            && last.viewport.iou(&s.viewport) >= rules.still_iou
            && zoom_ratio(last.zoom, s.zoom) <= 1.1
        {
            last.end = s.end;
            continue;
        }
        out.push(Stay { t: s.t, end: s.end, viewport: s.viewport, mag: s.mag, zoom: s.zoom });
    }
    out
}

fn zoom_ratio(a: f64, b: f64) -> f64 {
    if a <= 0.0 || b <= 0.0 { 1.0 } else { a.max(b) / a.min(b) }
}

/// The nearest objective to `mag`.
pub fn objective_bin(mag: f64) -> f64 {
    OBJECTIVES.iter().copied().min_by(|a, b| (mag.ln() - a.ln()).abs().total_cmp(&(mag.ln() - b.ln()).abs())).unwrap_or(10.0)
}

fn command(kind: StepKind, mag: Option<f64>) -> String {
    let bin = |m: f64| {
        let b = objective_bin(m);
        if b.fract() == 0.0 { format!("{b:.0}x") } else { format!("{b}x") }
    };
    match (kind, mag) {
        (StepKind::Orient, _) => "<overview>".into(),
        (StepKind::Peek, Some(m)) => format!("<{}-peek>", bin(m)),
        (StepKind::Peek, None) => "<peek>".into(),
        (_, Some(m)) => format!("<{}-inspect>", bin(m)),
        (_, None) => "<inspect>".into(),
    }
}

/// The steps of one slide's read, up to `end_ms` (the log's [`Log::end_ms`] for a finished
/// read; now, for one still going, so the stay held now counts).
pub fn steps(log: &Log, frame: &Frame, rules: &Rules, end_ms: f64) -> Vec<Step> {
    let stays = stays(&samples(log, frame, end_ms), rules);
    let area = (frame.width * frame.height).max(1.0);
    let high = |m: Option<f64>| m.is_some_and(|m| m >= rules.high_mag_threshold);
    let mut out: Vec<Step> = Vec::new();
    let mut push = |kind: StepKind, t: f64, end: f64, dwell: f64, viewport: Viewport, mag: Option<f64>, parts: u32| {
        let share = viewport.area() / area;
        // A look over the step just before merges into it; a return elsewhere is a revisit.
        if kind == StepKind::Look
            && let Some(last) = out.last_mut()
            && last.kind == StepKind::Look
            && last.viewport.iou(&viewport) >= rules.merge_iou
        {
            last.end_ms = end;
            last.dwell_ms += dwell;
            last.parts += parts;
            last.viewport = last.viewport.union(&viewport).rounded();
            return;
        }
        let revisit_of = (kind == StepKind::Look).then(|| out.iter().find(|s| s.kind == StepKind::Look && s.viewport.iou(&viewport) >= rules.merge_iou).map(|s| s.id.clone())).flatten();
        let id = format!("s{}", out.len() + 1);
        out.push(Step { id, kind, t_ms: t, end_ms: end, dwell_ms: dwell, viewport: viewport.rounded(), view_share: (share * 1e4).round() / 1e4, band: Band::of(viewport.w, frame.width), magnification: mag, command: command(kind, mag), parts, revisit_of });
    };
    let mut i = 0;
    while i < stays.len() {
        let s = stays[i];
        if s.ms() >= rules.pan_gap_ms {
            if s.ms() >= rules.inspect_min_stay_ms {
                let kind = if s.viewport.area() / area >= rules.orient_share { StepKind::Orient } else { StepKind::Look };
                push(kind, s.t, s.end, s.ms(), s.viewport, s.mag, 1);
            } else if high(s.mag) && s.ms() >= rules.peek_min_stay_ms {
                push(StepKind::Peek, s.t, s.end, s.ms(), s.viewport, s.mag, 1);
            }
            i += 1;
            continue;
        }
        // A movement: short stays one after another.
        let mut j = i;
        while j + 1 < stays.len() && stays[j + 1].ms() < rules.pan_gap_ms && stays[j + 1].t - stays[j].end < rules.pan_gap_ms {
            j += 1;
        }
        let run = &stays[i..=j];
        let (t, end) = (run[0].t, run[run.len() - 1].end);
        let zooms = run.iter().map(|s| s.zoom).filter(|z| *z > 0.0);
        let (lo, hi) = zooms.fold((f64::MAX, 0.0f64), |(lo, hi), z| (lo.min(z), hi.max(z)));
        let travel = hi > 0.0 && hi / lo > rules.travel_zoom;
        let mag = run[run.len() - 1].mag;
        if !travel && end - t >= rules.inspect_min_pan_ms && !high(mag) {
            let viewport = run.iter().skip(1).fold(run[0].viewport, |u, s| u.union(&s.viewport));
            push(StepKind::Sweep, t, end, end - t, viewport, mag, run.len() as u32);
        } else if high(mag) && run.len() == 1 && s.ms() >= rules.peek_min_stay_ms {
            push(StepKind::Peek, s.t, s.end, s.ms(), s.viewport, s.mag, 1);
        }
        i = j + 1;
    }
    out
}

/// A slide's read summarised, up to `end_ms` (as for [`steps`]).
pub fn summary(log: &Log, frame: &Frame, steps: &[Step], end_ms: f64) -> Summary {
    let samples = samples(log, frame, end_ms);
    let Some(first) = samples.first() else { return Summary::default() };
    let total = in_front(log, frame, first.t, end_ms);
    let mut by = TimeByView::default();
    let mut looking = 0.0;
    for s in &samples {
        let ms = s.end - s.t;
        looking += ms;
        match Band::of(s.viewport.w, frame.width) {
            Band::Overview => by.overview += ms,
            Band::Low => by.low += ms,
            Band::Medium => by.medium += ms,
            Band::Close => by.close += ms,
        }
    }
    let mut counts = Counts::default();
    for s in steps {
        match s.kind {
            StepKind::Orient => counts.orient += 1,
            StepKind::Look => counts.look += 1,
            StepKind::Sweep => counts.sweep += 1,
            StepKind::Peek => counts.peek += 1,
        }
        counts.revisits += u32::from(s.revisit_of.is_some());
    }
    let away = (total - looking).max(0.0);
    Summary { total_ms: total, active_ms: looking, away_ms: away, time_by_view: by, counts, read_share: read_share(&samples, frame) }
}

/// How long the frame was the slide in front between `from` and `end`: from a view of it until
/// a view of another slide or the library in front. Time away while it stood in front counts.
fn in_front(log: &Log, frame: &Frame, from: f64, end: f64) -> f64 {
    let mut total = 0.0;
    let mut since: Option<f64> = None;
    for e in log.events.iter().filter(|e| e.t_ms >= from && e.t_ms <= end) {
        let shows = match e.kind.as_str() {
            "view" => Some(e.frame_ref.as_deref() == Some(frame.reference.as_str())),
            "view_hidden" => Some(false),
            _ => None,
        };
        match (shows, since) {
            (Some(true), None) => since = Some(e.t_ms),
            (Some(false), Some(t)) => {
                total += e.t_ms - t;
                since = None;
            }
            _ => {}
        }
    }
    total + since.map_or(0.0, |t| (end - t).max(0.0))
}

/// The share of a slide's area shown at [`READ_MAG`] or more, from every view held (a pan marks
/// the fields it passed, not the box around them), on a 64 × 64 grid: a cell counts when any of
/// it was shown.
fn read_share(samples: &[Sample], frame: &Frame) -> f64 {
    const N: usize = 64;
    let mut seen = vec![false; N * N];
    let cells = |a: f64, b: f64, len: f64| {
        let f = N as f64 / len.max(1.0);
        let lo = ((a * f).floor().max(0.0) as usize).min(N);
        let hi = ((b * f).ceil().max(0.0) as usize).min(N);
        lo..hi.max(lo + 1).min(N)
    };
    for s in samples.iter().filter(|s| s.end > s.t && s.mag.is_some_and(|m| m >= READ_MAG * 0.97)) {
        let [x0, y0, x1, y1] = s.viewport.corners();
        for r in cells(y0, y1, frame.height) {
            for c in cells(x0, x1, frame.width) {
                seen[r * N + c] = true;
            }
        }
    }
    seen.iter().filter(|c| **c).count() as f64 / (N * N) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{Event, Recorder, Viewport};

    const F: &str = "slide:a";

    fn frame() -> Frame {
        Frame { reference: F.into(), width: 100_000.0, height: 80_000.0 }
    }

    /// A view at `x` that shows `w` pixels wide at magnification `mag` (zoom = mag / 40).
    fn show(r: &mut Recorder, t: f64, x: f64, w: f64, mag: f64) {
        r.view(t, F, Viewport { x, y: 0.0, w, h: w * 0.8 }, Some(mag), mag / 40.0, None);
    }

    /// A read as the app records it: the script's views, with the recorder's timer every 50 ms.
    fn read(script: &[(f64, f64, f64, f64)], end: f64) -> Log {
        let mut r = Recorder::new("t", 0.0, None);
        let mut clock = 0.0;
        let run_to = |r: &mut Recorder, clock: &mut f64, t: f64| {
            while *clock + 50.0 <= t {
                *clock += 50.0;
                r.tick(*clock);
            }
        };
        for &(t, x, w, mag) in script {
            run_to(&mut r, &mut clock, t);
            show(&mut r, t, x, w, mag);
            clock = t;
        }
        run_to(&mut r, &mut clock, end);
        r.record(end, "submit", None, None, None, None);
        r.log().clone()
    }

    fn kinds(steps: &[Step]) -> Vec<(StepKind, String)> {
        steps.iter().map(|s| (s.kind, s.command.clone())).collect()
    }

    #[test]
    fn stays_become_orient_look_and_peek() {
        // The 40x view at 4500 lasts only until the overview settles at 4750: no step.
        let log = read(&[(0.0, 0.0, 100_000.0, 1.0), (2000.0, 10_000.0, 4000.0, 10.0), (4000.0, 40_000.0, 1000.0, 40.0), (4500.0, 60_000.0, 1000.0, 40.0), (4600.0, 0.0, 100_000.0, 1.0)], 6200.0);
        let s = steps(&log, &frame(), &RULES, log.end_ms());
        assert_eq!(kinds(&s), [(StepKind::Orient, "<overview>".into()), (StepKind::Look, "<10x-inspect>".into()), (StepKind::Peek, "<40x-peek>".into()), (StepKind::Orient, "<overview>".into())]);
        assert_eq!(s[1].band, Band::Close);
        assert!((s[1].dwell_ms - 2000.0).abs() < 2.0);
    }

    #[test]
    fn a_long_pan_sweeps() {
        // A pan of 2.2 s at 10x, a view every 200 ms: a sweep over the union of its views. Its
        // last view rests 700 ms: too short to be a look, so not part of the sweep either.
        let pan: Vec<(f64, f64, f64, f64)> = (0..12).map(|i| (i as f64 * 200.0, i as f64 * 500.0, 4000.0, 10.0)).collect();
        let log = read(&pan, 3000.0);
        let s = steps(&log, &frame(), &RULES, log.end_ms());
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].kind, StepKind::Sweep);
        assert_eq!(s[0].command, "<10x-inspect>");
        assert!(s[0].viewport.w >= 4000.0 + 10.0 * 500.0 - 1.0, "{:?}", s[0].viewport);
    }

    #[test]
    fn a_movement_whose_zoom_changes_more_than_twice_is_travel() {
        // Zooming out from 40x to 2.5x, 100 ms a view (as a log written without throttling).
        let mut events = vec![Event { seq: 1, t_ms: 0.0, kind: "session_start".into(), frame_ref: None, viewport: None, mag: None, payload: None }];
        for i in 0..5 {
            let w = 1000.0 * 2f64.powi(i);
            let zoom = 1.0 / 2f64.powi(i);
            events.push(Event { seq: 2 + i as u64, t_ms: 100.0 * i as f64, kind: "view".into(), frame_ref: Some(F.into()), viewport: Some(Viewport { x: 0.0, y: 0.0, w, h: w }), mag: Some(40.0 * zoom), payload: Some(serde_json::json!({ "image_zoom": zoom })) });
        }
        events.push(Event { seq: 9, t_ms: 600.0, kind: "submit".into(), frame_ref: None, viewport: None, mag: None, payload: None });
        let log = Log { spec: "0.1".into(), session: crate::log::SessionInfo { task_id: "t".into(), mode: "read".into(), started_at: String::new(), user_agent: None }, events, truncated: false };
        assert!(steps(&log, &frame(), &RULES, log.end_ms()).is_empty());
    }

    #[test]
    fn looks_merge_and_returns_are_revisits() {
        // The second view overlaps the first by IoU 0.6: one look of two parts.
        let log = read(&[(0.0, 10_000.0, 4000.0, 10.0), (1500.0, 11_000.0, 4000.0, 10.0), (3000.0, 50_000.0, 4000.0, 10.0), (4500.0, 10_100.0, 4000.0, 10.0)], 6000.0);
        let s = steps(&log, &frame(), &RULES, log.end_ms());
        assert_eq!(s.len(), 3, "{s:?}");
        assert_eq!(s[0].parts, 2);
        assert_eq!(s[2].revisit_of.as_deref(), Some("s1"));
        let sum = summary(&log, &frame(), &s, log.end_ms());
        assert_eq!(sum.counts.look, 3);
        assert_eq!(sum.counts.revisits, 1);
        assert!(sum.read_share > 0.0 && sum.read_share < 0.05);
    }

    #[test]
    fn time_away_is_not_looking() {
        let mut r = Recorder::new("t", 0.0, None);
        show(&mut r, 0.0, 10_000.0, 4000.0, 10.0);
        r.focus(500.0, false);
        // The clock keeps ticking while away: nothing is sampled.
        for t in [1000.0, 5000.0, 30_000.0] {
            assert_eq!(r.tick(t), None);
        }
        assert!(!r.log().events.iter().any(|e| e.kind == "view" && e.t_ms > 500.0 && e.t_ms < 60_000.0));
        r.focus(60_000.0, true);
        // Back: the view still shown is written again, as a new stay.
        assert!(r.log().events.iter().any(|e| e.kind == "view" && e.t_ms == 60_000.0));
        r.record(61_000.0, "submit", None, None, None, None);
        let log = r.log().clone();
        let s = steps(&log, &frame(), &RULES, log.end_ms());
        // 500 ms before the window lost focus: no look; the minute away isn't counted.
        assert!(s.iter().all(|st| st.dwell_ms <= 1_100.0), "{s:?}");
        let sum = summary(&log, &frame(), &s, log.end_ms());
        assert!(sum.active_ms < 1_600.0 && sum.away_ms > 59_000.0, "{sum:?}");
    }

    #[test]
    fn where_an_agent_moved_the_view_is_no_look_until_the_reader_acts() {
        let mut r = Recorder::new("t", 0.0, None);
        r.drive(Some("agent"));
        show(&mut r, 0.0, 10_000.0, 4000.0, 10.0);
        r.tick(200.0);
        // Ten seconds on the agent's field, then the reader pans and holds for two.
        r.input(10_000.0);
        show(&mut r, 10_000.0, 20_000.0, 4000.0, 10.0);
        r.tick(10_200.0);
        r.record(12_000.0, "submit", None, None, None, None);
        let log = r.log().clone();
        let s = steps(&log, &frame(), &RULES, log.end_ms());
        assert!(s.iter().all(|st| st.dwell_ms <= 2_100.0), "{s:?}");
        let sum = summary(&log, &frame(), &s, log.end_ms());
        assert!(sum.active_ms <= 2_100.0, "{sum:?}");
    }

    #[test]
    fn time_on_another_slide_is_not_this_one_s() {
        let mut r = Recorder::new("t", 0.0, None);
        show(&mut r, 0.0, 10_000.0, 4000.0, 10.0);
        r.tick(200.0);
        // Five minutes on another slide, then back for two seconds.
        r.view(1000.0, "slide:b", Viewport { x: 0.0, y: 0.0, w: 4000.0, h: 3200.0 }, Some(10.0), 0.25, None);
        r.view(301_000.0, F, Viewport { x: 10_000.0, y: 0.0, w: 4000.0, h: 3200.0 }, Some(10.0), 0.25, None);
        let log = r.log().clone();
        let s = steps(&log, &frame(), &RULES, 303_000.0);
        let sum = summary(&log, &frame(), &s, 303_000.0);
        assert!((sum.total_ms - 3000.0).abs() < 1.0, "{sum:?}");
        assert!(sum.away_ms < 1.0, "{sum:?}");
    }

    #[test]
    fn a_pan_reads_the_fields_it_passed_not_the_box_around_them() {
        let mut r = Recorder::new("t", 0.0, None);
        // A diagonal pan at 10x across a 64 000 px square slide, 1000 px views, 1 s each.
        for i in 0..8 {
            let x = 8000.0 * i as f64;
            r.view(1000.0 * i as f64, F, Viewport { x, y: x, w: 1000.0, h: 1000.0 }, Some(10.0), 0.25, None);
            r.tick(1000.0 * i as f64 + 200.0);
        }
        r.record(8000.0, "submit", None, None, None, None);
        let log = r.log().clone();
        let square = Frame { reference: F.into(), width: 64_000.0, height: 64_000.0 };
        let s = steps(&log, &square, &RULES, log.end_ms());
        let share = summary(&log, &square, &s, log.end_ms()).read_share;
        // Eight 1000 px views on 1000 px cells: about 8 to 32 of 4096 cells, never the diagonal's box.
        assert!(share > 0.0 && share < 40.0 / 4096.0, "{share}");
    }

    #[test]
    fn the_library_in_front_ends_the_view() {
        let mut r = Recorder::new("t", 0.0, None);
        show(&mut r, 0.0, 10_000.0, 4000.0, 10.0);
        r.hide(3000.0);
        r.record(90_000.0, "submit", None, None, None, None);
        let s = steps(&r.log().clone(), &frame(), &RULES, r.log().end_ms());
        assert_eq!(s.len(), 1);
        assert!(s[0].dwell_ms <= 3000.0, "{s:?}");
    }

    #[test]
    fn magnifications_bin_to_the_nearest_objective() {
        assert_eq!(objective_bin(12.0), 10.0);
        assert_eq!(objective_bin(3.0), 2.5);
        assert_eq!(objective_bin(30.0), 40.0);
        assert_eq!(Band::of(10_000.0, 100_000.0), Band::Close);
        assert_eq!(Band::of(60_000.0, 100_000.0), Band::Overview);
    }
}
