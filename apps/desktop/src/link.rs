//! Linked panes show one magnification wherever every slide can: the same microns a screen point,
//! whatever each was scanned at. A zoom, a magnification or a `go_to` on one pane sets the others
//! to its microns a point, each about the same point of its own view. Where a pair isn't
//! calibrated, they match by objective; failing that a zoom moves each by the same factor.
//!
//! No slide is shrunk below its own whole-slide view to match: at overview, where a small slide
//! linked to a large one would be a speck, each pane shows its whole slide; from the zoom where
//! both fill their panes, they match exactly. A linked fit fits every pane to its own slide.
//!
//! These work on a tab's panes and are handed each pane's [`Facts`], so they run without slides.

use crate::pane::{Facts, Pane};
use wsi_render::Camera;

/// Pane fit margin, as [`Pane::fit`] uses.
const FIT_MARGIN: f64 = 0.94;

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

/// The zoom a linked pane takes to follow `matched`: never below its own whole-slide view.
fn follow(matched: f64, size: (u64, u64), view: [f64; 2]) -> f64 {
    matched.max(Camera::fit(size, view, FIT_MARGIN).zoom)
}

/// Zooms pane `i` by `factor` about `anchor` (its view points); with `linked`, the others follow
/// it, each about the same point of its own view.
pub fn zoom(panes: &mut [Pane], i: usize, factor: f64, anchor: [f64; 2], linked: bool, scale: f64, facts: impl Fn(&Pane) -> Option<Facts>) {
    let Some(src) = panes.get(i).and_then(&facts) else { return };
    let applied = panes[i].zoom_in(src.size, factor, anchor, scale);
    if !linked {
        return;
    }
    let Some(z) = panes[i].camera.map(|c| c.zoom) else { return };
    for (j, p) in panes.iter_mut().enumerate() {
        if j == i {
            continue;
        }
        let (Some(to), Some(c)) = (facts(p), p.camera) else { continue };
        let factor = match matched_zoom(z, &src, &to) {
            Some(m) => follow(m, to.size, p.view) / c.zoom,
            None => applied,
        };
        p.zoom_in(to.size, factor, anchor, scale);
    }
}

/// Sets every other pane to follow pane `from`'s microns a point, about each view's centre. An
/// uncalibrated pair takes the same zoom.
pub fn match_to(panes: &mut [Pane], from: usize, scale: f64, facts: impl Fn(&Pane) -> Option<Facts>) {
    let Some(src) = panes.get(from).and_then(&facts) else { return };
    let Some(z) = panes[from].camera.map(|c| c.zoom) else { return };
    for (j, p) in panes.iter_mut().enumerate() {
        if j == from {
            continue;
        }
        let Some(to) = facts(p) else { continue };
        let m = matched_zoom(z, &src, &to).unwrap_or(z);
        p.set_zoom_in(to.size, follow(m, to.size, p.view), scale);
    }
}

/// Fits every pane to its own slide, linked or not: each shows its whole section, and the next
/// zoom brings linked panes to one magnification.
pub fn fit(panes: &mut [Pane], scale: f64, facts: impl Fn(&Pane) -> Option<Facts>) {
    for p in panes.iter_mut() {
        let f = facts(p);
        p.fit_for(f.map(|f| f.size), f.and_then(|f| f.objective), scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::{Start, digital_zoom};
    use std::path::PathBuf;
    use wsi_render::viewport::MAX_OVERZOOM;

    const SCALE: f64 = 2.0;
    const MID: [f64; 2] = [320.0, 350.0];

    /// A large generic TIFF at 0.25 µm/px (40x) and a small Aperio slide at 0.499 µm/px (20x):
    /// each fits at a very different magnification.
    fn two() -> (Vec<Pane>, impl Fn(&Pane) -> Option<Facts>) {
        let facts = |p: &Pane| {
            Some(match p.id {
                1 => Facts { size: (100_000, 50_000), mpp: Some(0.25), objective: Some(40.0) },
                _ => Facts { size: (2_220, 2_967), mpp: Some(0.499), objective: Some(20.0) },
            })
        };
        let mut panes = vec![Pane::new(1, PathBuf::from("AB-1001.tiff"), Start::Fit), Pane::new(2, PathBuf::from("AB-1002.svs"), Start::Fit)];
        for p in &mut panes {
            p.view = [640.0, 700.0];
            let f = facts(p).unwrap();
            p.fit_for(Some(f.size), f.objective, SCALE);
        }
        (panes, facts)
    }

    fn um_per_point(p: &Pane, facts: &impl Fn(&Pane) -> Option<Facts>) -> f64 {
        facts(p).unwrap().mpp.unwrap() / p.camera.unwrap().zoom
    }

    fn assert_same(panes: &[Pane], facts: &impl Fn(&Pane) -> Option<Facts>, when: &str) {
        let (a, b) = (um_per_point(&panes[0], facts), um_per_point(&panes[1], facts));
        assert!((a / b - 1.0).abs() < 1e-9, "{when}: {a} µm/pt against {b} µm/pt");
    }

    fn fitted(p: &Pane, facts: &impl Fn(&Pane) -> Option<Facts>) -> f64 {
        Camera::fit(facts(p).unwrap().size, p.view, FIT_MARGIN).zoom
    }

    #[test]
    fn a_linked_fit_shows_every_whole_slide() {
        let (mut panes, facts) = two();
        zoom(&mut panes, 0, 50.0, MID, true, SCALE, &facts);
        fit(&mut panes, SCALE, &facts);
        for p in &panes {
            assert!((p.camera.unwrap().zoom / fitted(p, &facts) - 1.0).abs() < 1e-9, "pane {} fits its own slide", p.id);
        }
    }

    #[test]
    fn at_overview_a_small_slide_stays_whole_instead_of_a_speck() {
        let (mut panes, facts) = two();
        // A small step in on the large slide: matching it would shrink the small one far below
        // its whole-slide view, so it keeps that view.
        zoom(&mut panes, 0, 1.2, MID, true, SCALE, &facts);
        let small = &panes[1];
        assert!((small.camera.unwrap().zoom / fitted(small, &facts) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn once_both_fill_their_panes_they_keep_one_magnification() {
        let (mut panes, facts) = two();
        // Far enough in that the small slide's match is above its fit, short of either limit.
        zoom(&mut panes, 0, 100.0, MID, true, SCALE, &facts);
        assert_same(&panes, &facts, "after zooming in on pane 0");
        zoom(&mut panes, 1, 2.0, MID, true, SCALE, &facts);
        assert_same(&panes, &facts, "after zooming in on pane 1");
        // `go_to` / `view {mag}`: one pane set outright, the others matched.
        let size = facts(&panes[1]).unwrap().size;
        panes[1].set_zoom_in(size, 1.0, SCALE);
        match_to(&mut panes, 1, SCALE, &facts);
        assert_same(&panes, &facts, "after a magnification on pane 1");
        zoom(&mut panes, 1, 0.8, MID, true, SCALE, &facts);
        assert_same(&panes, &facts, "after a small zoom out on pane 1");
    }

    #[test]
    fn unlinked_panes_move_alone() {
        let (mut panes, facts) = two();
        let other = panes[1].camera;
        zoom(&mut panes, 0, 4.0, MID, false, SCALE, &facts);
        assert_eq!(panes[1].camera.map(|c| c.zoom), other.map(|c| c.zoom));
    }

    #[test]
    fn uncalibrated_slides_match_by_objective_then_by_factor() {
        let a = Facts { size: (1000, 1000), mpp: None, objective: Some(40.0) };
        let b = Facts { size: (1000, 1000), mpp: None, objective: Some(20.0) };
        assert_eq!(matched_zoom(0.1, &a, &b), Some(0.2));
        let bare = Facts { size: (1000, 1000), mpp: None, objective: None };
        assert_eq!(matched_zoom(0.1, &a, &bare), None);
    }

    #[test]
    fn over_zoom_stops_at_the_limit_and_reads_as_digital() {
        let (mut panes, facts) = two();
        // Far past both slides' limits: each stops at eight device pixels a slide pixel.
        zoom(&mut panes, 0, 1e6, MID, true, SCALE, &facts);
        let max = MAX_OVERZOOM / SCALE;
        for p in &panes {
            let z = p.camera.unwrap().zoom;
            assert!((z - max).abs() < 1e-9, "zoom {z} against the limit {max}");
            assert!(p.digital_zoom(SCALE).is_some_and(|d| (d - MAX_OVERZOOM).abs() < 1e-9));
        }
        // At the scan's own resolution and below, the view isn't digital.
        assert_eq!(digital_zoom(1.0 / SCALE, SCALE), None);
        assert_eq!(digital_zoom(0.1, SCALE), None);
    }
}
