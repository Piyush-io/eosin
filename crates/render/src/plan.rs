//! What a view draws and what it asks the loader for, in priority order.
//!
//! A view draws, coarse to fine, over each other:
//! 1. the **backdrop**: the slide's overview level (about 2048 pixels across, a handful of
//!    tiles), so any pan or zoom shows the slide at once, if soft;
//! 2. a **bridge** level two steps coarser than the target (a sixteenth of its pixels), so a big
//!    zoom refines in two visible steps rather than one long wait;
//! 3. the **target** level ([`crate::viewport::level_for`]), nearest the centre first.
//!
//! While target tiles are missing, the levels next to it that are still cached are drawn too:
//! a zoom that crosses into a new level keeps showing the sharp one it came from, rather than
//! flashing the soft bridge until the new tiles land.
//!
//! and then asks for, after all of that, a **prefetch** of the target level half a screen
//! around the view and the next coarser level over the view (the first zoom-out step). A
//! compare view's panes take turns within each step, so every pane sharpens together.

use crate::cache::{Priority, TileImage, TileKey};
use crate::loader::{Job, TileLoader};
use crate::viewport::{Camera, inflate, level_for, tiles_covering, tile_slide_rect};
use std::collections::HashSet;
use std::sync::Arc;
use wsi_slide::{Pyramid, TileCoord, TileSource};

/// The backdrop level's longer side at most, in pixels.
pub const BACKDROP_SIDE: u64 = 2048;

/// The bridge is this many levels coarser than the target.
const BRIDGE_STEPS: u8 = 2;

/// Prefetch reaches this fraction of the view's size beyond each edge.
const PREFETCH_MARGIN: f64 = 0.5;

/// One pane's view of a slide.
#[derive(Clone)]
pub struct ViewRequest {
    pub slide: u64,
    pub source: Arc<dyn TileSource>,
    pub camera: Camera,
    /// The pane's size in view points.
    pub view: [f64; 2],
    /// Device pixels a view point.
    pub scale: f64,
}

/// A tile to draw: where (in slide points: `[x, y, w, h]`) and its pixels.
#[derive(Clone, Debug)]
pub struct DrawTile {
    pub key: TileKey,
    pub rect: [f64; 4],
    pub image: Arc<TileImage>,
}

/// One pane's plan.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// Coarse first: draw in order.
    pub draw: Vec<DrawTile>,
    pub level: u8,
    /// Every target tile on screen is drawn: the view is sharp.
    pub sharp: bool,
}

pub fn backdrop_level(p: &Pyramid) -> u8 {
    p.level_fitting(BACKDROP_SIDE)
}

/// The tiles each layer wants for one pane, before merging.
struct Layers {
    backdrop: Vec<TileCoord>,
    bridge: Vec<TileCoord>,
    target: Vec<TileCoord>,
    prefetch: Vec<TileCoord>,
    level: u8,
}

fn layers(r: &ViewRequest) -> Layers {
    let p = r.source.pyramid();
    let visible = r.camera.visible(r.view);
    let focus = r.camera.center;
    let level = level_for(r.camera.zoom, r.scale, p.levels);
    let back = backdrop_level(&p).max(level);
    let backdrop = if back > level { tiles_covering(&p, back, visible, focus) } else { Vec::new() };
    let bridge_level = level + BRIDGE_STEPS;
    let bridge = if bridge_level < back { tiles_covering(&p, bridge_level, visible, focus) } else { Vec::new() };
    let target = tiles_covering(&p, level, visible, focus);
    let mut prefetch: Vec<TileCoord> = tiles_covering(&p, level, inflate(visible, PREFETCH_MARGIN), focus).into_iter().filter(|t| !target.contains(t)).collect();
    if level + 1 < back && level + 1 != bridge_level {
        prefetch.extend(tiles_covering(&p, level + 1, visible, focus));
    }
    // Prefetch only what's cheap to read: never make a slow source decode what isn't on screen.
    prefetch.retain(|t| r.source.is_ready(*t));
    Layers { backdrop, bridge, target, prefetch, level }
}

/// The tiles over the view of the levels next to the target, coarser first, less those the
/// other layers have: drawn if cached, never asked for here.
fn neighbours(r: &ViewRequest, l: &Layers) -> Vec<TileCoord> {
    let p = r.source.pyramid();
    let visible = r.camera.visible(r.view);
    [l.level.checked_add(1), l.level.checked_sub(1)]
        .into_iter()
        .flatten()
        .filter(|n| *n < p.levels && l.backdrop.first().is_none_or(|b| b.level != *n))
        .flat_map(|n| tiles_covering(&p, n, visible, r.camera.center))
        .collect()
}

/// Plans every pane, asks the loader for what they need (in one request, so the panes share the
/// queue), and returns each pane's draw list from what's cached now.
pub fn plan(requests: &[ViewRequest], loader: &TileLoader) -> Vec<Plan> {
    let all: Vec<Layers> = requests.iter().map(layers).collect();
    let mut jobs = Vec::new();
    let mut keep = HashSet::new();
    let job = |r: &ViewRequest, t: TileCoord, priority: Priority| Job { key: TileKey { slide: r.slide, coord: t }, generation: r.source.tile_generation(t), priority, source: r.source.clone() };
    // Layer by layer, the panes taking turns tile by tile.
    let pick: [fn(&Layers) -> &Vec<TileCoord>; 4] = [|l| &l.backdrop, |l| &l.bridge, |l| &l.target, |l| &l.prefetch];
    for (step, layer) in pick.iter().enumerate() {
        let longest = all.iter().map(|l| layer(l).len()).max().unwrap_or(0);
        for i in 0..longest {
            for (r, l) in requests.iter().zip(&all) {
                if let Some(&t) = layer(l).get(i) {
                    let priority = if step == 0 { Priority::Overview } else { Priority::Normal };
                    jobs.push(job(r, t, priority));
                    if step < 3 {
                        keep.insert(TileKey { slide: r.slide, coord: t });
                    }
                }
            }
        }
    }
    // What's cached now, in draw order (coarse first), looked up in one lock.
    let mut plans = Vec::with_capacity(requests.len());
    let mut keys = Vec::new();
    for (r, l) in requests.iter().zip(&all) {
        for t in l.backdrop.iter().chain(&l.bridge).chain(&l.target) {
            keys.push(TileKey { slide: r.slide, coord: *t });
        }
    }
    let found = loader.get_many(&keys);
    loader.request(jobs, keep);
    let mut found = found.into_iter();
    for (r, l) in requests.iter().zip(&all) {
        let p = r.source.pyramid();
        let tile = |t: TileCoord, image| DrawTile { key: TileKey { slide: r.slide, coord: t }, rect: tile_slide_rect(&p, t), image };
        let mut cached = |tiles: &[TileCoord]| -> Vec<DrawTile> { tiles.iter().zip(found.by_ref()).filter_map(|(t, image)| Some(tile(*t, image?))).collect() };
        let (backdrop, bridge, target) = (cached(&l.backdrop), cached(&l.bridge), cached(&l.target));
        let sharp = target.len() == l.target.len();
        // Coarse tiles under a whole target add nothing: left out, so a sharp view draws each
        // pixel once.
        let mut draw = Vec::new();
        if !sharp || l.target.is_empty() {
            draw.extend(backdrop);
            draw.extend(bridge);
            let near = neighbours(r, l);
            let keys: Vec<TileKey> = near.iter().map(|t| TileKey { slide: r.slide, coord: *t }).collect();
            draw.extend(near.iter().zip(loader.get_many(&keys)).filter_map(|(t, image)| Some(tile(*t, image?))));
        }
        draw.extend(target);
        plans.push(Plan { draw, level: l.level, sharp });
    }
    plans
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use wsi_slide::{RgbaImage, SlideError, SlideInfo, TileError};

    /// A blank slide that stops giving level 0 while `held`.
    struct Blank {
        info: SlideInfo,
        held: AtomicBool,
    }

    impl TileSource for Blank {
        fn info(&self) -> &SlideInfo {
            &self.info
        }
        fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError> {
            if t.level == 0 && self.held.load(Ordering::Acquire) {
                return Err(TileError::Pending);
            }
            let (_, _, w, h) = self.pyramid().tile_rect(t);
            Ok(RgbaImage::filled(w, h, [255; 4]))
        }
        fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError> {
            Err(SlideError::NoAssociated(name.into()))
        }
    }

    fn settle(r: &ViewRequest, loader: &TileLoader) -> Plan {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let p = plan(std::slice::from_ref(r), loader).remove(0);
            if p.sharp || Instant::now() > end {
                return p;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_zoom_into_a_new_level_keeps_the_one_it_left() {
        let info = SlideInfo {
            path: "blank".into(),
            vendor: "test".into(),
            width: 40_000,
            height: 30_000,
            native_levels: Vec::new(),
            mpp: None,
            mpp_source: None,
            objective: None,
            objective_source: None,
            associated: Vec::new(),
            properties: Default::default(),
            pyramid: Pyramid::new(40_000, 30_000),
        };
        let source = Arc::new(Blank { info, held: AtomicBool::new(true) });
        let loader = TileLoader::new(2, 256 << 20);
        let at = |zoom| ViewRequest { slide: 1, source: source.clone(), camera: Camera { center: [20_000.0, 15_000.0], zoom }, view: [1000.0, 800.0], scale: 1.0 };
        let before = settle(&at(0.5), &loader);
        assert!(before.sharp && before.level == 1);
        assert!(before.draw.iter().all(|d| d.key.coord.level == 1), "a sharp view draws one level");

        // Level 0 isn't there yet: the level 1 tiles over the view still are.
        let during = plan(&[at(0.6)], &loader).remove(0);
        assert!(!during.sharp && during.level == 0);
        let visible = at(0.6).camera.visible([1000.0, 800.0]);
        for t in tiles_covering(&source.pyramid(), 1, visible, [0.0, 0.0]) {
            assert!(during.draw.iter().any(|d| d.key.coord == t), "{t:?} went");
        }
        assert!(during.draw.windows(2).all(|w| w[0].key.coord.level >= w[1].key.coord.level), "coarse first");

        source.held.store(false, Ordering::Release);
        loader.retry_pending();
        let after = settle(&at(0.6), &loader);
        assert!(after.sharp && after.draw.iter().all(|d| d.key.coord.level == 0));
    }
}
