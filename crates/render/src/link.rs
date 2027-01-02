//! How linked views of different slides match: the same microns a view point, whatever each was
//! scanned at. Shared by the viewer and the agents' server.

use crate::viewport::Camera;

/// What linking needs to know about a view's slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Facts {
    pub size: (u64, u64),
    pub mpp: Option<f64>,
    pub objective: Option<f64>,
}

/// How much of its view a fitted slide fills.
pub const FIT_MARGIN: f64 = 0.94;

/// The zoom a slide described by `to` needs to show what a slide described by `from` shows at
/// `zoom`: the same microns a point where both are calibrated, else the same magnification
/// where both objectives are known; none otherwise.
pub fn matched_zoom(zoom: f64, from: &Facts, to: &Facts) -> Option<f64> {
    match (from.mpp, to.mpp, from.objective, to.objective) {
        (Some(a), Some(b), _, _) => Some(zoom * b / a),
        (_, _, Some(a), Some(b)) => Some(zoom * a / b),
        _ => None,
    }
}

/// The zoom a linked view takes to follow `matched`: never below its own whole-slide view.
pub fn follow(matched: f64, size: (u64, u64), view: [f64; 2]) -> f64 {
    matched.max(Camera::fit(size, view, FIT_MARGIN).zoom)
}
