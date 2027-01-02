//! Viewport math: where a slide sits on screen, which pyramid level a zoom wants, and which tiles
//! a view covers. Pure functions of plain numbers, so every rule is testable without a window.
//!
//! Coordinates: *slide* points are level-0 pixels; *view* points are the UI's layout points with
//! the origin at the pane's top-left; a view point spans `scale` device pixels (2 on Retina).

use wsi_slide::{Pyramid, TILE, TileCoord};

/// Zooming out stops when the slide's longer side spans this fraction of the view's...
pub const MIN_FILL: f64 = 0.25;
/// ...and zooming in at this many device pixels a level-0 pixel (beyond the scan's resolution).
pub const MAX_OVERZOOM: f64 = 8.0;

/// A view onto a slide: the slide point at the view's centre, and view points a slide pixel spans.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub center: [f64; 2],
    pub zoom: f64,
}

impl Camera {
    /// The whole slide, centred, filling `fill` of the view's limiting side.
    pub fn fit(slide: (u64, u64), view: [f64; 2], fill: f64) -> Camera {
        let (w, h) = (slide.0.max(1) as f64, slide.1.max(1) as f64);
        let zoom = (view[0] / w).min(view[1] / h) * fill;
        Camera { center: [w * 0.5, h * 0.5], zoom: zoom.max(f64::MIN_POSITIVE) }
    }

    pub fn screen_to_slide(&self, view: [f64; 2], p: [f64; 2]) -> [f64; 2] {
        [self.center[0] + (p[0] - view[0] * 0.5) / self.zoom, self.center[1] + (p[1] - view[1] * 0.5) / self.zoom]
    }

    pub fn slide_to_screen(&self, view: [f64; 2], s: [f64; 2]) -> [f64; 2] {
        [(s[0] - self.center[0]) * self.zoom + view[0] * 0.5, (s[1] - self.center[1]) * self.zoom + view[1] * 0.5]
    }

    /// The slide rectangle in view: `[x0, y0, x1, y1]` in slide points.
    pub fn visible(&self, view: [f64; 2]) -> [f64; 4] {
        let a = self.screen_to_slide(view, [0.0, 0.0]);
        let b = self.screen_to_slide(view, view);
        [a[0], a[1], b[0], b[1]]
    }

    /// Moves the content by `delta` view points (a drag's travel).
    pub fn pan(&mut self, delta: [f64; 2]) {
        self.center[0] -= delta[0] / self.zoom;
        self.center[1] -= delta[1] / self.zoom;
    }

    /// Multiplies the zoom by `factor`, keeping the slide point under view point `anchor` there.
    pub fn zoom_about(&mut self, factor: f64, anchor: [f64; 2], view: [f64; 2]) {
        let before = self.screen_to_slide(view, anchor);
        self.zoom *= factor;
        let after = self.screen_to_slide(view, anchor);
        self.center[0] += before[0] - after[0];
        self.center[1] += before[1] - after[1];
    }

    /// The zoom limits for a slide in a view: out to `MIN_FILL` of the view, in to
    /// `MAX_OVERZOOM` device pixels a slide pixel.
    pub fn zoom_limits(slide: (u64, u64), view: [f64; 2], scale: f64) -> (f64, f64) {
        let fit = Camera::fit(slide, view, 1.0).zoom;
        let min = fit * MIN_FILL;
        let max = (MAX_OVERZOOM / scale).max(min);
        (min, max)
    }

    /// Keeps the zoom within [`Camera::zoom_limits`] (about `anchor`) and the slide's centre
    /// within reach: the view's centre stays over the slide, so it can't be lost off screen.
    pub fn clamp(&mut self, slide: (u64, u64), view: [f64; 2], scale: f64, anchor: [f64; 2]) {
        let (min, max) = Camera::zoom_limits(slide, view, scale);
        if self.zoom < min {
            self.zoom_about(min / self.zoom, anchor, view);
        } else if self.zoom > max {
            self.zoom_about(max / self.zoom, anchor, view);
        }
        self.center[0] = self.center[0].clamp(0.0, slide.0 as f64);
        self.center[1] = self.center[1].clamp(0.0, slide.1 as f64);
    }
}

/// The pyramid level to draw at: the coarsest whose pixels are each at least one device pixel
/// on screen, so a tile is drawn between half and full size (never shrunk past half, where
/// bilinear filtering without mipmaps starts to alias).
pub fn level_for(zoom: f64, scale: f64, levels: u8) -> u8 {
    let device_per_slide_px = zoom * scale;
    if device_per_slide_px >= 1.0 || levels <= 1 {
        return 0;
    }
    let k = (1.0 / device_per_slide_px).log2().floor() + 1e-9;
    (k.max(0.0) as u8).min(levels - 1)
}

/// The magnification a view shows, as a microscope's objective would: device pixels a slide pixel
/// spans, times the power the slide was scanned at (40x shown 1:1 is 40x).
pub fn magnification(zoom: f64, scale: f64, objective: f64) -> f64 {
    objective * zoom * scale
}

/// The zoom that shows `mag` (the inverse of [`magnification`]).
pub fn zoom_for_magnification(mag: f64, scale: f64, objective: f64) -> f64 {
    mag / (objective * scale)
}

/// Device pixels a slide pixel spans at `zoom` (points a slide pixel) on a screen of `scale`,
/// when that is more than one: the view is past the scan's own resolution.
pub fn digital_zoom(zoom: f64, scale: f64) -> Option<f64> {
    let k = zoom * scale;
    (k > 1.0 + 1e-6).then_some(k)
}

/// The tiles of `level` covering slide rectangle `rect` (`[x0, y0, x1, y1]`, slide points),
/// nearest `focus` (a slide point) first.
pub fn tiles_covering(p: &Pyramid, level: u8, rect: [f64; 4], focus: [f64; 2]) -> Vec<TileCoord> {
    let span = TILE as f64 * (1u64 << level) as f64;
    let (cols, rows) = p.tiles(level);
    let c0 = (rect[0] / span).floor().max(0.0) as i64;
    let r0 = (rect[1] / span).floor().max(0.0) as i64;
    let c1 = ((rect[2] / span).ceil() as i64).min(cols as i64);
    let r1 = ((rect[3] / span).ceil() as i64).min(rows as i64);
    let mut out = Vec::new();
    for r in r0..r1 {
        for c in c0..c1 {
            out.push(TileCoord::new(level, c as u32, r as u32));
        }
    }
    let dist = |t: &TileCoord| {
        let x = (t.col as f64 + 0.5) * span - focus[0];
        let y = (t.row as f64 + 0.5) * span - focus[1];
        x * x + y * y
    };
    out.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    out
}

/// A tile's rectangle in slide points: `[x, y, w, h]`.
pub fn tile_slide_rect(p: &Pyramid, t: TileCoord) -> [f64; 4] {
    let (x, y, w, h) = p.tile_rect(t);
    let f = (1u64 << t.level) as f64;
    // The last tile's level pixels may reach past level 0's edge by rounding: clip to the slide.
    let x0 = x as f64 * f;
    let y0 = y as f64 * f;
    let w0 = (w as f64 * f).min(p.width as f64 - x0);
    let h0 = (h as f64 * f).min(p.height as f64 - y0);
    [x0, y0, w0, h0]
}

/// Grows a rectangle by `frac` of its size on every side.
pub fn inflate(r: [f64; 4], frac: f64) -> [f64; 4] {
    let dx = (r[2] - r[0]) * frac;
    let dy = (r[3] - r[1]) * frac;
    [r[0] - dx, r[1] - dy, r[2] + dx, r[3] + dy]
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: [f64; 2] = [1000.0, 800.0];

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * a.abs().max(1.0)
    }

    #[test]
    fn fit_centres_the_slide_and_fills_the_limiting_side() {
        let c = Camera::fit((20_000, 10_000), VIEW, 1.0);
        assert_eq!(c.center, [10_000.0, 5_000.0]);
        assert!(close(c.zoom, 0.05));
        let v = c.visible(VIEW);
        assert!(close(v[0], 0.0) && close(v[2], 20_000.0));
    }

    #[test]
    fn screen_and_slide_round_trip() {
        let c = Camera { center: [5_000.0, 3_000.0], zoom: 0.37 };
        let s = c.screen_to_slide(VIEW, [123.0, 456.0]);
        let back = c.slide_to_screen(VIEW, s);
        assert!(close(back[0], 123.0) && close(back[1], 456.0));
    }

    #[test]
    fn zoom_about_keeps_the_anchor_point_still() {
        let mut c = Camera { center: [5_000.0, 3_000.0], zoom: 0.1 };
        let anchor = [250.0, 600.0];
        let before = c.screen_to_slide(VIEW, anchor);
        c.zoom_about(3.7, anchor, VIEW);
        let after = c.screen_to_slide(VIEW, anchor);
        assert!(close(before[0], after[0]) && close(before[1], after[1]));
        assert!(close(c.zoom, 0.37));
    }

    #[test]
    fn pan_moves_content_with_the_pointer() {
        let mut c = Camera { center: [1000.0, 1000.0], zoom: 0.5 };
        let s = [1100.0, 900.0];
        let p0 = c.slide_to_screen(VIEW, s);
        c.pan([30.0, -20.0]);
        let p1 = c.slide_to_screen(VIEW, s);
        assert!(close(p1[0] - p0[0], 30.0) && close(p1[1] - p0[1], -20.0));
    }

    #[test]
    fn clamp_bounds_zoom_and_keeps_the_slide_in_reach() {
        let slide = (10_000, 10_000);
        let mut c = Camera { center: [-500.0, 20_000.0], zoom: 100.0 };
        c.clamp(slide, VIEW, 2.0, [500.0, 400.0]);
        assert!(close(c.zoom, MAX_OVERZOOM / 2.0));
        assert!(c.center[0] >= 0.0 && c.center[1] <= 10_000.0);
        let mut far = Camera { center: [5_000.0, 5_000.0], zoom: 1e-6 };
        far.clamp(slide, VIEW, 2.0, [500.0, 400.0]);
        let (min, _) = Camera::zoom_limits(slide, VIEW, 2.0);
        assert!(close(far.zoom, min));
    }

    #[test]
    fn level_choice_draws_tiles_between_half_and_full_size() {
        // 1:1 on device pixels and closer: level 0.
        assert_eq!(level_for(0.5, 2.0, 9), 0);
        assert_eq!(level_for(4.0, 2.0, 9), 0);
        // A slide pixel at 0.6 device pixels: level 0 would be shrunk; level 1 draws 1.2 px.
        // floor(log2(1/0.6)) = 0: level 0 at 0.6 px is between half and full.
        assert_eq!(level_for(0.3, 2.0, 9), 0);
        assert_eq!(level_for(0.25, 2.0, 9), 1);
        assert_eq!(level_for(0.125, 2.0, 9), 2);
        assert_eq!(level_for(0.124, 2.0, 9), 2);
        assert_eq!(level_for(1e-9, 2.0, 9), 8);
        for zoom in [0.9, 0.3, 0.07, 0.011, 0.0023] {
            let k = level_for(zoom, 2.0, 20);
            let drawn = zoom * 2.0 * (1u64 << k) as f64;
            assert!((0.5..=1.0 + 1e-9).contains(&drawn) || k == 0, "zoom {zoom}: level {k} draws texels at {drawn}");
        }
    }

    #[test]
    fn magnification_and_zoom_are_inverses() {
        let z = zoom_for_magnification(10.0, 2.0, 40.0);
        assert!(close(z, 0.125));
        assert!(close(magnification(z, 2.0, 40.0), 10.0));
        // 40x on a 40x scan is one device pixel a slide pixel.
        assert!(close(zoom_for_magnification(40.0, 2.0, 40.0) * 2.0, 1.0));
    }

    #[test]
    fn tiles_cover_the_rect_nearest_first() {
        let p = Pyramid::new(10_000, 6_000);
        // Level 1 tiles span 1024 slide px.
        let t = tiles_covering(&p, 1, [1000.0, 0.0, 3100.0, 900.0], [2050.0, 450.0]);
        let cols: Vec<u32> = t.iter().map(|t| t.col).collect();
        assert_eq!(t.len(), 4);
        assert_eq!(cols[0], 2);
        assert!(t.iter().all(|t| t.row == 0 && (0..=3).contains(&t.col)));
        // Off the slide: none.
        assert!(tiles_covering(&p, 0, [20_000.0, 0.0, 21_000.0, 100.0], [0.0, 0.0]).is_empty());
        // Negative coordinates clip at zero.
        assert_eq!(tiles_covering(&p, 4, [-5000.0, -5000.0, 100.0, 100.0], [0.0, 0.0]).len(), 1);
    }

    #[test]
    fn edge_tile_rects_stop_at_the_slide_edge() {
        let p = Pyramid::new(1025, 600);
        let r = tile_slide_rect(&p, TileCoord::new(1, 1, 0));
        assert_eq!(r, [1024.0, 0.0, 1.0, 600.0]);
    }
}
