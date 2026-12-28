//! One view onto one slide: its camera, the live transform that moves its tiles without
//! rebuilding the view, its gesture state and its measurement.
//!
//! The tiles sit in a *world* element in slide points times `ws` (the world scale, fixed while
//! the pyramid level stays), and the world is moved and scaled by two `Live` values: a pan or a
//! pinch changes only those, so the frame is the GPU moving textures it already has.

use crate::cells::Cells;
use crate::services::Opened;
use rune::Live;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wsi_render::viewport::{level_for, magnification, zoom_for_magnification};
use wsi_render::{Camera, Plan};

/// How a pane places its camera once it has a size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Fit,
    /// A magnification (`40.0` for 40x) centred on a point given as a fraction of the slide.
    Mag { mag: f64, at: [f64; 2] },
    /// A magnification centred on a point in level-0 pixels.
    Point { mag: f64, center: [f64; 2] },
    /// Exactly this camera (a slide swapped in keeps its neighbour's view).
    Camera(Camera),
}

/// A drag that pans: where it was and recent samples, for the fling's speed.
#[derive(Clone, Debug, Default)]
pub struct DragTrack {
    pub last: [f32; 2],
    /// `(seconds, x, y)`, the last 100 ms of moves.
    pub samples: Vec<(f64, f32, f32)>,
}

impl DragTrack {
    const WINDOW: f64 = 0.1;

    pub fn sample(&mut self, t: f64, x: f32, y: f32) {
        self.samples.push((t, x, y));
        self.samples.retain(|s| t - s.0 <= Self::WINDOW);
    }

    /// Points a second over the last samples; nothing when the pointer rested before letting go.
    pub fn velocity(&self, now: f64) -> Option<[f64; 2]> {
        let (first, last) = (self.samples.first()?, self.samples.last()?);
        let dt = last.0 - first.0;
        if dt < 0.008 || now - last.0 > 0.05 {
            return None;
        }
        Some([(last.1 - first.1) as f64 / dt, (last.2 - first.2) as f64 / dt])
    }
}

/// A fling's speed decays by e every `FLING_TAU` seconds and stops under `FLING_STOP` points a second.
pub const FLING_TAU: f64 = 0.32;
pub const FLING_STOP: f64 = 12.0;
pub const FLING_START: f64 = 120.0;

pub struct Pane {
    pub id: u64,
    pub path: PathBuf,
    pub slide: Option<Arc<Opened>>,
    pub error: Option<String>,
    pub camera: Option<Camera>,
    pub start: Start,
    /// The pane's size in points (0 until laid out).
    pub view: [f64; 2],
    /// Where the pane is in the window, in points.
    pub at: [f64; 2],
    /// Screen position of the world's origin, and its scale: the live transform.
    pub offset: Live<[f32; 2]>,
    pub scale: Live<f32>,
    /// The view's rectangle on the minimap, in the minimap's points.
    pub mini: Live<[f32; 4]>,
    /// World points a slide point.
    pub ws: f64,
    pub plan: Plan,
    pub drag: Option<DragTrack>,
    pub fling: Option<[f64; 2]>,
    /// A measurement, both ends in slide points.
    pub ruler: Option<[[f64; 2]; 2]>,
    /// A box being drawn (to count cells in, or the Box tool's), corners in slide points: used
    /// on release.
    pub sketch: Option<[[f64; 2]; 2]>,
    /// The cells counted in a box.
    pub cells: Option<Cells>,
    /// When the pane asked for its slide, while the open hasn't come back.
    pub opening: Option<Instant>,
}

/// What linking needs to know about a pane's slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Facts {
    pub size: (u64, u64),
    pub mpp: Option<f64>,
    pub objective: Option<f64>,
}

/// An open still pending this long shows as `opening` in the agent's state.
pub const OPEN_SLOW: Duration = Duration::from_secs(3);
/// An open still pending this long shows as an error (a late open still lands).
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// What a pane's pending open looks like after `waited`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Opening {
    /// Under [`OPEN_SLOW`]: nothing to say yet.
    Quick,
    /// Slow: worth saying.
    Slow,
    /// Past [`OPEN_TIMEOUT`]: an error.
    TimedOut,
}

pub fn opening_after(waited: Duration) -> Opening {
    if waited >= OPEN_TIMEOUT {
        Opening::TimedOut
    } else if waited >= OPEN_SLOW {
        Opening::Slow
    } else {
        Opening::Quick
    }
}

/// What a slow open tells the agent and the reader.
pub const OPEN_SLOW_NOTE: &str = "waiting to read the file (macOS may be asking for access to this folder)";
/// The error a timed-out open shows.
pub const OPEN_TIMEOUT_ERROR: &str = "the file could not be read after 30 s. macOS may be asking for access to its folder: allow it, or turn it on in System Settings > Privacy & Security > Files and Folders. The slide opens by itself once the file can be read";

impl Pane {
    pub fn new(id: u64, path: PathBuf, start: Start) -> Pane {
        Pane {
            id,
            path,
            slide: None,
            error: None,
            camera: None,
            start,
            view: [0.0, 0.0],
            at: [0.0, 0.0],
            offset: Live::new([0.0, 0.0]),
            scale: Live::new(1.0),
            mini: Live::new([0.0, 0.0, 0.0, 0.0]),
            ws: 1.0,
            plan: Plan::default(),
            drag: None,
            fling: None,
            ruler: None,
            sketch: None,
            cells: None,
            opening: Some(Instant::now()),
        }
    }

    /// The slide's size, calibration and objective, once it is open.
    pub fn facts(&self) -> Option<Facts> {
        Some(Facts { size: self.size()?, mpp: self.mpp(), objective: self.objective() })
    }

    pub fn size(&self) -> Option<(u64, u64)> {
        let i = self.slide.as_ref()?.slide_info();
        Some((i.width, i.height))
    }

    pub fn mpp(&self) -> Option<f64> {
        self.slide.as_ref()?.slide_info().mpp_mean()
    }

    pub fn objective(&self) -> Option<f64> {
        self.slide.as_ref()?.slide_info().effective_objective()
    }

    /// Places the camera if it can (a slide and a size) and hasn't been.
    pub fn place(&mut self, scale: f64) -> bool {
        let (size, objective) = (self.size(), self.objective());
        self.place_for(size, objective, scale)
    }

    /// [`Pane::place`] for a slide of `size` scanned at `objective`.
    fn place_for(&mut self, size: Option<(u64, u64)>, objective: Option<f64>, scale: f64) -> bool {
        if self.camera.is_some() || !self.laid_out() {
            return false;
        }
        let Some(size) = size else { return false };
        let objective = objective.unwrap_or(40.0);
        let mut cam = match self.start {
            Start::Fit => Camera::fit(size, self.view, 0.94),
            Start::Mag { mag, at } => Camera { center: [size.0 as f64 * at[0], size.1 as f64 * at[1]], zoom: zoom_for_magnification(mag, scale, objective) },
            Start::Point { mag, center } => Camera { center, zoom: zoom_for_magnification(mag, scale, objective) },
            Start::Camera(c) => c,
        };
        cam.clamp(size, self.view, scale, [self.view[0] * 0.5, self.view[1] * 0.5]);
        self.camera = Some(cam);
        true
    }

    /// How far the slide's pyramid build has got (0..=1); none when it has none to build.
    pub fn building(&self) -> Option<f32> {
        use wsi_slide::TileSource;
        self.slide.as_ref()?.slide.build_progress().map(|b| b.fraction())
    }

    /// The pane shows all it can: it failed, or it is placed, sharp, and its slide has no
    /// pyramid still to build (until then its zoomed-out levels are blank or partial).
    pub fn drawn(&self) -> bool {
        self.error.is_some() || is_drawn(self.camera.is_some(), self.plan.sharp, self.building().is_some())
    }

    /// The pane has a size on screen: a camera can be placed against it.
    pub fn laid_out(&self) -> bool {
        self.view[0] >= 1.0 && self.view[1] >= 1.0
    }

    /// Pans by `delta` view points.
    pub fn pan(&mut self, delta: [f64; 2], scale: f64) {
        let Some(size) = self.size() else { return };
        let Some(c) = &mut self.camera else { return };
        c.pan(delta);
        c.clamp(size, self.view, scale, [0.0, 0.0]);
    }

    /// Zooms by `factor` about `anchor` (view points), within the slide's limits; returns the
    /// factor applied.
    pub fn zoom(&mut self, factor: f64, anchor: [f64; 2], scale: f64) -> f64 {
        let Some(size) = self.size() else { return 1.0 };
        self.zoom_in(size, factor, anchor, scale)
    }

    /// [`Pane::zoom`] for a slide of `size`.
    pub fn zoom_in(&mut self, size: (u64, u64), factor: f64, anchor: [f64; 2], scale: f64) -> f64 {
        let Some(c) = &mut self.camera else { return 1.0 };
        let before = c.zoom;
        c.zoom_about(factor, anchor, self.view);
        c.clamp(size, self.view, scale, anchor);
        c.zoom / before
    }

    /// Looks at slide point `centre` (level-0 pixels), at the same zoom.
    pub fn center_at(&mut self, centre: [f64; 2], scale: f64) {
        let Some(size) = self.size() else { return };
        let Some(c) = &mut self.camera else { return };
        c.center = centre;
        c.clamp(size, self.view, scale, [self.view[0] * 0.5, self.view[1] * 0.5]);
    }

    /// Sets the zoom outright, about the view's centre.
    pub fn set_zoom(&mut self, zoom: f64, scale: f64) {
        if let Some(size) = self.size() {
            self.set_zoom_in(size, zoom, scale);
        }
    }

    /// [`Pane::set_zoom`] for a slide of `size`.
    pub fn set_zoom_in(&mut self, size: (u64, u64), zoom: f64, scale: f64) {
        if let Some(c) = &self.camera {
            let factor = zoom / c.zoom;
            let centre = [self.view[0] * 0.5, self.view[1] * 0.5];
            self.zoom_in(size, factor, centre, scale);
        }
    }

    /// Fits the whole slide. A pane that has no size yet (a tab just opened, panes just added) or
    /// no slide yet keeps the request and fits when it is placed: a camera fitted to a zero view
    /// has a zero zoom, which no later layout repairs.
    pub fn fit(&mut self, scale: f64) {
        let (size, objective) = (self.size(), self.objective());
        self.fit_for(size, objective, scale);
    }

    pub fn fit_for(&mut self, size: Option<(u64, u64)>, objective: Option<f64>, scale: f64) {
        self.start = Start::Fit;
        self.camera = None;
        self.place_for(size, objective, scale);
    }

    /// The pane is placed and not zoomed in past its fit: nobody is reading a detail in it.
    pub fn at_overview(&self) -> bool {
        self.size().is_some_and(|size| self.at_overview_in(size))
    }

    /// [`Pane::at_overview`] for a slide of `size`.
    pub fn at_overview_in(&self, size: (u64, u64)) -> bool {
        self.camera.is_some_and(|c| c.zoom <= Camera::fit(size, self.view, 1.0).zoom * 1.05)
    }

    /// The whole slide is in view (to within 2% of its size each way): it's fitted, or smaller.
    pub fn whole_slide_visible(&self) -> bool {
        let (Some(c), Some(size)) = (self.camera, self.size()) else { return false };
        covers(c.visible(self.view), size)
    }

    /// The magnification shown, as a microscope's objective would give it.
    pub fn magnification(&self, scale: f64) -> Option<f64> {
        Some(magnification(self.camera?.zoom, scale, self.objective()?))
    }

    /// How far past the scan's own resolution the view is blown up (`2.0`: each slide pixel
    /// two device pixels across); none at or below it. Digital zoom shows no new detail.
    pub fn digital_zoom(&self, scale: f64) -> Option<f64> {
        digital_zoom(self.camera?.zoom, scale)
    }

    /// Microns a view point spans.
    pub fn um_per_point(&self) -> Option<f64> {
        Some(self.mpp()? / self.camera?.zoom)
    }

    /// The world scale the target level wants: its pixels one device pixel each at live scale 1.
    pub fn world_scale(&self, scale: f64) -> f64 {
        let (Some(c), Some(o)) = (self.camera, &self.slide) else { return self.ws };
        let level = level_for(c.zoom, scale, o.slide_info().pyramid.levels);
        1.0 / ((1u64 << level) as f64 * scale)
    }

    /// A device pixel in the world's points, at the scale the world is drawn now.
    pub fn device_px(&self, scale: f64) -> f64 {
        self.camera.map_or(0.0, |c| self.ws / (c.zoom * scale))
    }

    /// Pushes the camera into the live transform and the minimap's rectangle, on a screen of
    /// `scale` device pixels a point.
    pub fn sync_live(&self, mini_box: Option<[f64; 2]>, scale: f64) {
        let Some(c) = self.camera else { return };
        let mut origin = c.slide_to_screen(self.view, [0.0, 0.0]);
        if is_one_to_one(c.zoom, self.ws) {
            origin = [on_grid(origin[0], self.at[0], scale), on_grid(origin[1], self.at[1], scale)];
        }
        self.offset.set([origin[0] as f32, origin[1] as f32]);
        self.scale.set((c.zoom / self.ws) as f32);
        if let (Some(b), Some(size)) = (mini_box, self.size()) {
            let k = b[0] / size.0 as f64;
            let v = c.visible(self.view);
            let x0 = (v[0] * k).clamp(0.0, b[0]);
            let y0 = (v[1] * k).clamp(0.0, b[1]);
            let x1 = (v[2] * k).clamp(0.0, b[0]);
            let y1 = (v[3] * k).clamp(0.0, b[1]);
            // Never smaller than a mark the eye finds, centred where the view is.
            let (w, h) = ((x1 - x0).max(6.0), (y1 - y0).max(6.0));
            let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            self.mini.set([(cx - w * 0.5) as f32, (cy - h * 0.5) as f32, w as f32, h as f32]);
        }
    }

    /// The ruler's length in microns (`None` uncalibrated) and in slide pixels.
    pub fn ruler_length(&self) -> Option<(Option<f64>, f64)> {
        let [a, b] = self.ruler?;
        let px = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        Some((self.mpp().map(|m| px * m), px))
    }
}

impl Opened {
    pub fn slide_info(&self) -> &wsi_slide::SlideInfo {
        use wsi_slide::TileSource;
        self.slide.info()
    }
}

/// The tiles are drawn pixel for pixel: worth putting on the device's grid, where they are sharp
/// (at any other scale they are resampled wherever they sit).
fn is_one_to_one(zoom: f64, ws: f64) -> bool {
    (zoom / ws - 1.0).abs() < 1e-6
}

/// `v` (points from a pane at `at`) moved to the nearest device pixel of the window.
fn on_grid(v: f64, at: f64, scale: f64) -> f64 {
    ((v + at) * scale).round() / scale - at
}

/// A pane is drawn once it is placed and sharp, and its slide has no pyramid still building.
fn is_drawn(placed: bool, sharp: bool, building: bool) -> bool {
    placed && sharp && !building
}

/// What a `wait` tells an agent about slides on screen whose pyramid is still building, as
/// `(file name, fraction)`: their zoomed-out levels are blank or partial until it ends.
pub fn building_note(building: &[(String, f32)]) -> Option<String> {
    if building.is_empty() {
        return None;
    }
    let each: Vec<String> = building.iter().map(|(name, f)| format!("{name} {:.0}%", f * 100.0)).collect();
    Some(format!(
        "building the zoomed-out levels of {} (first open of a single-level slide); full resolution is readable now, wait again for the overview",
        each.join(", ")
    ))
}

/// Whether a view's visible rectangle (`[x0, y0, x1, y1]`, slide points) takes in all of a slide
/// of `size`, to within 2% of it each way.
pub fn covers(visible: [f64; 4], size: (u64, u64)) -> bool {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let [x0, y0, x1, y1] = visible;
    let (sx, sy) = (w * 0.02, h * 0.02);
    x0 <= sx && y0 <= sy && x1 >= w - sx && y1 >= h - sy
}

/// A scale bar's length in microns: 1, 2 or 5 times a power of ten, the longest that fits in
/// `max_points` at `um_per_point`.
pub fn scale_bar_um(um_per_point: f64, max_points: f64) -> f64 {
    let max_um = um_per_point * max_points;
    if !(max_um.is_finite() && max_um > 0.0) {
        return 0.0;
    }
    let p = 10f64.powf(max_um.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|m| m * p).find(|v| *v <= max_um).unwrap_or(p)
}

/// A length for people: µm below a millimetre, mm above.
pub fn format_um(um: f64) -> String {
    if um >= 1000.0 {
        let mm = um / 1000.0;
        if mm >= 10.0 { format!("{mm:.0} mm") } else { format!("{mm:.2} mm").replace(".00 ", " ") }
    } else if um >= 10.0 {
        format!("{um:.0} µm")
    } else {
        format!("{um:.1} µm")
    }
}

/// An area given in µm², as pathology reports write it: mm² from 0.1 mm², else whole µm² with
/// thousands grouped (`62,689 µm²`).
pub fn format_um2(um2: f64) -> String {
    let mm2 = um2 / 1e6;
    if mm2 >= 0.1 {
        return format!("{mm2:.2} mm²");
    }
    format!("{} µm²", grouped(um2.max(0.0).round() as u64))
}

/// A whole number with its thousands grouped: `62,689`.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// Device pixels a slide pixel spans at `zoom` (points a slide pixel) on a screen of `scale`,
/// when that is more than one: the view is past the scan's own resolution.
pub fn digital_zoom(zoom: f64, scale: f64) -> Option<f64> {
    let k = zoom * scale;
    (k > 1.0 + 1e-6).then_some(k)
}

/// A magnification as a microscope labels it: `40x`, `2.5x`, `0.6x`.
pub fn format_mag(mag: f64) -> String {
    if mag >= 9.95 {
        format!("{mag:.0}x")
    } else {
        let s = format!("{mag:.1}");
        format!("{}x", s.strip_suffix(".0").unwrap_or(&s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_covers_the_slide_only_when_all_of_it_shows() {
        let size = (1000, 2000);
        assert!(covers([-50.0, -10.0, 1050.0, 2010.0], size));
        // Within 2% at an edge still counts (fit leaves a margin, rounding nibbles).
        assert!(covers([15.0, 30.0, 990.0, 1970.0], size));
        assert!(!covers([100.0, 0.0, 1000.0, 2000.0], size));
        assert!(!covers([0.0, 0.0, 1000.0, 1500.0], size));
    }

    #[test]
    fn one_to_one_tiles_sit_on_whole_device_pixels() {
        // A pane a third of a point off the grid, on a 2x screen.
        let at = 100.0 / 3.0;
        let v = on_grid(-812.3, at, 2.0);
        assert!((((v + at) * 2.0).fract()).abs() < 1e-9 && (v + 812.3).abs() <= 0.25);
        assert!(is_one_to_one(0.5, 0.5) && !is_one_to_one(0.498, 0.5));
    }

    #[test]
    fn scale_bars_are_round_and_fit() {
        // 0.5 µm a point, 120 points: 60 µm fits, so 50.
        assert_eq!(scale_bar_um(0.5, 120.0), 50.0);
        assert_eq!(scale_bar_um(1.0, 120.0), 100.0);
        assert_eq!(scale_bar_um(3.0, 120.0), 200.0);
        assert_eq!(scale_bar_um(0.01, 120.0), 1.0);
        assert_eq!(scale_bar_um(f64::NAN, 120.0), 0.0);
    }

    #[test]
    fn lengths_and_magnifications_read_as_people_write_them() {
        assert_eq!(format_um(3.25), "3.2 µm");
        assert_eq!(format_um(250.0), "250 µm");
        assert_eq!(format_um(1500.0), "1.50 mm");
        assert_eq!(format_um(2000.0), "2 mm");
        assert_eq!(format_um(25000.0), "25 mm");
        assert_eq!(format_um2(62_689.4), "62,689 µm²");
        assert_eq!(format_um2(950.0), "950 µm²");
        assert_eq!(format_um2(250_000.0), "0.25 mm²");
        assert_eq!(format_mag(40.0), "40x");
        assert_eq!(format_mag(2.5), "2.5x");
        assert_eq!(format_mag(5.0), "5x");
        assert_eq!(format_mag(0.61), "0.6x");
    }

    #[test]
    fn a_fit_before_layout_waits_for_the_panes_size() {
        // A two-pane tab just opened: the panes have no size yet when `fit` arrives.
        let size = Some((100_000, 50_000));
        let mut p = Pane::new(1, PathBuf::from("a.tiff"), Start::Mag { mag: 20.0, at: [0.5, 0.5] });
        p.fit_for(size, Some(20.0), 2.0);
        assert_eq!(p.camera, None, "no camera may be fitted to a zero-size view");
        assert_eq!(p.start, Start::Fit);

        p.view = [800.0, 600.0];
        assert!(p.place_for(size, Some(20.0), 2.0));
        let c = p.camera.unwrap();
        assert!((c.zoom - 800.0 / 100_000.0 * 0.94).abs() < 1e-12, "fitted to the laid-out view, got zoom {}", c.zoom);
        let v = c.visible(p.view);
        assert!(v.iter().all(|x| x.is_finite()));
        assert!(covers(v, (100_000, 50_000)));
    }

    #[test]
    fn a_fit_after_layout_fits_at_once() {
        let size = Some((100_000, 50_000));
        let mut p = Pane::new(1, PathBuf::from("a.tiff"), Start::Fit);
        p.view = [800.0, 600.0];
        p.camera = Some(Camera { center: [10.0, 10.0], zoom: 1.0 });
        p.fit_for(size, Some(20.0), 2.0);
        let c = p.camera.unwrap();
        assert_eq!(c.center, [50_000.0, 25_000.0]);
        assert!(covers(c.visible(p.view), (100_000, 50_000)));
    }

    #[test]
    fn a_slide_still_building_is_not_drawn_and_says_so() {
        assert!(is_drawn(true, true, false));
        assert!(!is_drawn(true, true, true), "a pyramid still building leaves the overview blank");
        assert!(!is_drawn(false, true, false));
        assert_eq!(building_note(&[]), None);
        let note = building_note(&[("AB-1007-25.tiff".into(), 0.42)]).unwrap();
        assert!(note.contains("AB-1007-25.tiff 42%"), "{note}");
        assert!(note.contains("wait again"), "{note}");
    }

    #[test]
    fn a_pending_open_turns_slow_then_times_out() {
        assert_eq!(opening_after(Duration::from_millis(500)), Opening::Quick);
        assert_eq!(opening_after(OPEN_SLOW), Opening::Slow);
        assert_eq!(opening_after(Duration::from_secs(29)), Opening::Slow);
        assert_eq!(opening_after(OPEN_TIMEOUT), Opening::TimedOut);
        assert!(Pane::new(1, PathBuf::from("a.tiff"), Start::Fit).opening.is_some(), "a new pane waits for its slide");
    }

    #[test]
    fn a_fling_needs_recent_motion() {
        let mut d = DragTrack::default();
        d.sample(0.00, 0.0, 0.0);
        d.sample(0.05, 50.0, 0.0);
        let v = d.velocity(0.05).unwrap();
        assert!((v[0] - 1000.0).abs() < 1e-6 && v[1] == 0.0);
        // Rested 100 ms before letting go: no fling.
        assert!(d.velocity(0.15).is_none());
    }
}
