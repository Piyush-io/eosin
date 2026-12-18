//! One view onto one slide: its camera, the live transform that moves its tiles without
//! rebuilding the view, its gesture state and its measurement.
//!
//! The tiles sit in a *world* element in slide points times `ws` (the world scale, fixed while
//! the pyramid level stays), and the world is moved and scaled by two `Live` values: a pan or a
//! pinch changes only those, so the frame is the GPU moving textures it already has.

use crate::services::Opened;
use rune::Live;
use std::path::PathBuf;
use std::sync::Arc;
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
    /// A box being drawn (the Box tool), corners in slide points: saved on release.
    pub sketch: Option<[[f64; 2]; 2]>,
}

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
            offset: Live::new([0.0, 0.0]),
            scale: Live::new(1.0),
            mini: Live::new([0.0, 0.0, 0.0, 0.0]),
            ws: 1.0,
            plan: Plan::default(),
            drag: None,
            fling: None,
            ruler: None,
            sketch: None,
        }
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
        if self.camera.is_some() || self.view[0] < 1.0 || self.view[1] < 1.0 {
            return false;
        }
        let Some(size) = self.size() else { return false };
        let mut cam = match self.start {
            Start::Fit => Camera::fit(size, self.view, 0.94),
            Start::Mag { mag, at } => {
                let objective = self.objective().unwrap_or(40.0);
                Camera { center: [size.0 as f64 * at[0], size.1 as f64 * at[1]], zoom: zoom_for_magnification(mag, scale, objective) }
            }
            Start::Point { mag, center } => Camera { center, zoom: zoom_for_magnification(mag, scale, self.objective().unwrap_or(40.0)) },
            Start::Camera(c) => c,
        };
        cam.clamp(size, self.view, scale, [self.view[0] * 0.5, self.view[1] * 0.5]);
        self.camera = Some(cam);
        true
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
        let Some(c) = &mut self.camera else { return 1.0 };
        let before = c.zoom;
        c.zoom_about(factor, anchor, self.view);
        c.clamp(size, self.view, scale, anchor);
        c.zoom / before
    }

    /// Sets the zoom outright, about the view's centre.
    pub fn set_zoom(&mut self, zoom: f64, scale: f64) {
        if let Some(c) = &self.camera {
            let factor = zoom / c.zoom;
            let centre = [self.view[0] * 0.5, self.view[1] * 0.5];
            self.zoom(factor, centre, scale);
        }
    }

    pub fn fit(&mut self, scale: f64) {
        if let Some(size) = self.size() {
            let mut c = Camera::fit(size, self.view, 0.94);
            c.clamp(size, self.view, scale, [self.view[0] * 0.5, self.view[1] * 0.5]);
            self.camera = Some(c);
        }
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

    /// Pushes the camera into the live transform and the minimap's rectangle.
    pub fn sync_live(&self, mini_box: Option<[f64; 2]>) {
        let Some(c) = self.camera else { return };
        let origin = c.slide_to_screen(self.view, [0.0, 0.0]);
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
    let digits = format!("{:.0}", um2.max(0.0));
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(d);
    }
    format!("{grouped} µm²")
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
