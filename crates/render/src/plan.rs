//! What a view draws and what it asks the loader for, in priority order.
//!
//! A view draws, coarse to fine, over each other:
//! 1. the **backdrop**: the slide's overview level (about 2048 pixels across, a handful of
//!    tiles), so any pan or zoom shows the slide at once, if soft;
//! 2. a **bridge** level two steps coarser than the target (a sixteenth of its pixels), so a big
//!    zoom refines in two visible steps rather than one long wait;
//! 3. the **target** level ([`crate::viewport::level_for`]), nearest the centre first.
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
        let mut draw = Vec::new();
        let n_target = l.target.len();
        let mut target_drawn = 0;
        let coarse = l.backdrop.len() + l.bridge.len();
        for (i, t) in l.backdrop.iter().chain(&l.bridge).chain(&l.target).enumerate() {
            if let Some(Some(image)) = found.next() {
                if i >= coarse {
                    target_drawn += 1;
                }
                draw.push(DrawTile { key: TileKey { slide: r.slide, coord: *t }, rect: tile_slide_rect(&p, *t), image });
            }
        }
        // A coarse tile entirely under drawn target tiles adds nothing: leave it out, so a sharp
        // view draws each pixel once.
        if target_drawn == n_target && n_target > 0 {
            draw.retain(|d| d.key.coord.level == l.level);
        }
        plans.push(Plan { draw, level: l.level, sharp: target_drawn == n_target });
    }
    plans
}
