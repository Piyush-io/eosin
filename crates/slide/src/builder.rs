//! Builds a [`CachedSource`]'s pyramid into the disk cache, streaming level 0 in bounded blocks.
//!
//! The naive way to see a 104k x 89k single-level slide zoomed out (or to make its thumbnail) is
//! to decode all of it at once: 37 GB of RGBA. Instead the slide is cut into units, one tile of
//! a middle level `P` each (8192 level-0 pixels square on a large slide), built in parallel:
//! a unit's level-0 pixels are read 1024 pixels square at a time and box-filtered straight into
//! the first cached level, each tile of which then folds into the level above, depth first, so
//! a worker holds one tile a level (about 1 MB each) plus the block it is reading. Every tile
//! a unit makes is written to the pack as it's made, and the unit's level-`P` tile is painted
//! into the in-memory overview, so a zoomed-out view fills in as the build goes. Levels above
//! `P` are then folded from the pack's level-`P` tiles.

use crate::cached::CachedSource;
use crate::image::RgbaImage;
use crate::pack::Pack;
use crate::pyramid::{TILE, TileCoord};
use crate::source::TileSource;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Level 0 is read in blocks this many pixels square (4 MB of RGBA).
const READ_BLOCK: u32 = 1024;

/// What a finished build did.
#[derive(Clone, Copy, Debug)]
pub struct BuildReport {
    pub seconds: f64,
    pub tiles: u64,
    pub disk_bytes: u64,
    /// Level-0 pixels decoded.
    pub pixels: u64,
}

/// Why a build stopped.
#[derive(Debug)]
pub enum BuildError {
    Cancelled,
    /// The pyramid is already complete, or another build of it runs in this process.
    NotNeeded,
    Failed(String),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::Cancelled => f.write_str("cancelled"),
            BuildError::NotNeeded => f.write_str("already built"),
            BuildError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for BuildError {}

impl CachedSource {
    /// Builds the pyramid on `threads` threads (this one among them), blocking until it's done
    /// or `cancel` is set. Listeners hear about every unit as it lands.
    pub fn build(self: &Arc<Self>, threads: usize, cancel: &AtomicBool) -> Result<BuildReport, BuildError> {
        if self.is_complete() || self.building.swap(true, Ordering::AcqRel) {
            return Err(BuildError::NotNeeded);
        }
        *self.failed.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let result = self.build_inner(threads.max(1), cancel);
        if let Err(BuildError::Failed(e)) = &result {
            *self.failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.clone());
        }
        self.building.store(false, Ordering::Release);
        self.notify();
        result
    }

    fn build_inner(self: &Arc<Self>, threads: usize, cancel: &AtomicBool) -> Result<BuildReport, BuildError> {
        let start = Instant::now();
        let p = self.info().pyramid;
        let first = crate::cached::FIRST_CACHED_LEVEL;
        if p.levels <= first {
            return Err(BuildError::NotNeeded);
        }
        let top = p.levels - 1;
        let ov_level = self.overview.level.min(top);
        // The unit level: the coarsest with enough tiles to keep every thread busy to the end.
        let unit_level = (first..=ov_level).rev().find(|&k| p.tile_count(k) >= 4 * threads as u64).unwrap_or(first);
        let units: Vec<TileCoord> = {
            let (c, r) = p.tiles(unit_level);
            (0..r).flat_map(|row| (0..c).map(move |col| TileCoord::new(unit_level, col, row))).collect()
        };
        let upper: u64 = (unit_level + 1..p.levels).map(|k| p.tile_count(k)).sum();
        self.done.store(0, Ordering::Release);
        self.total.store(units.len() as u64 + upper, Ordering::Release);

        let pack = Arc::new(Pack::create(&self.dir, self.fingerprint, p, first).map_err(|e| BuildError::Failed(format!("couldn't create the cache: {e}")))?);
        *self.pack.write().unwrap_or_else(|e| e.into_inner()) = Some(pack.clone());
        let (ow, oh) = p.level_size(ov_level);
        *self.overview.image.lock().unwrap_or_else(|e| e.into_inner()) = Some(RgbaImage::filled(ow as u32, oh as u32, [255, 255, 255, 255]));

        let next = AtomicUsize::new(0);
        let error: Mutex<Option<String>> = Mutex::new(None);
        let stop = || cancel.load(Ordering::Relaxed) || error.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        std::thread::scope(|scope| {
            for i in 0..threads {
                let (units, next, error, pack) = (&units, &next, &error, &pack);
                let work = move || {
                    while !stop() {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&unit) = units.get(n) else { break };
                        match self.build_tile(pack, unit, &stop) {
                            Ok(Some(img)) => {
                                self.paint_overview(unit, &img, ov_level);
                                self.done.fetch_add(1, Ordering::AcqRel);
                                self.notify();
                            }
                            Ok(None) => break,
                            Err(e) => {
                                error.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                                break;
                            }
                        }
                    }
                };
                if i + 1 == threads {
                    work();
                } else {
                    std::thread::Builder::new().name(format!("pyramid-{i}")).spawn_scoped(scope, work).expect("spawn pyramid worker");
                }
            }
        });
        let fail = |pack: &Pack, e: BuildError| {
            pack.discard();
            *self.pack.write().unwrap_or_else(|e| e.into_inner()) = None;
            *self.overview.image.lock().unwrap_or_else(|e| e.into_inner()) = None;
            e
        };
        if let Some(e) = error.into_inner().unwrap_or_else(|e| e.into_inner()) {
            return Err(fail(&pack, BuildError::Failed(e)));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(fail(&pack, BuildError::Cancelled));
        }
        // The levels above the units, each tile folded from four of the level below.
        for k in unit_level + 1..p.levels {
            let (c, r) = p.tiles(k);
            for row in 0..r {
                for col in 0..c {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(fail(&pack, BuildError::Cancelled));
                    }
                    let t = TileCoord::new(k, col, row);
                    let img = self.fold(t, |child| match pack.get(child) {
                        Some(r) => r.map(Some),
                        None => Ok(None),
                    });
                    match img {
                        Ok(img) => pack.put(t, &img).map_err(|e| fail(&pack, BuildError::Failed(e.to_string())))?,
                        Err(e) => return Err(fail(&pack, BuildError::Failed(e))),
                    }
                    self.done.fetch_add(1, Ordering::AcqRel);
                }
            }
        }
        pack.finish().map_err(|e| fail(&pack, BuildError::Failed(format!("couldn't save the cache: {e}"))))?;
        // The entry's record: what it was built from, for housekeeping. The pack is usable
        // without it, so a failure here doesn't fail the build.
        if let Err(e) = crate::cache::record_built(&self.dir, &self.info().path, self.fingerprint) {
            eprintln!("eosin: couldn't record the cache entry in {}: {e}", self.dir.display());
        }
        let tiles: u64 = (first..p.levels).map(|k| p.tile_count(k)).sum();
        let disk_bytes = pack.disk_bytes();
        // Serve from the finished pack (renamed into place; the open handle follows it).
        self.complete.store(true, Ordering::Release);
        *self.overview.image.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(BuildReport { seconds: start.elapsed().as_secs_f64(), tiles, disk_bytes, pixels: p.width * p.height })
    }

    /// Builds tile `t` (and every tile under it down to the first cached level), writing each to
    /// the pack. `None`: stopped.
    fn build_tile(&self, pack: &Pack, t: TileCoord, stop: &dyn Fn() -> bool) -> Result<Option<RgbaImage>, String> {
        if stop() {
            return Ok(None);
        }
        let img = if t.level == crate::cached::FIRST_CACHED_LEVEL {
            self.cut_from_level0(t)?
        } else {
            let mut stopped = false;
            let img = self.fold(t, |child| {
                if stopped {
                    return Ok(None);
                }
                match self.build_tile(pack, child, stop)? {
                    Some(img) => Ok(Some(img)),
                    None => {
                        stopped = true;
                        Ok(None)
                    }
                }
            })?;
            if stopped {
                return Ok(None);
            }
            img
        };
        pack.put(t, &img).map_err(|e| format!("couldn't write the cache: {e}"))?;
        Ok(Some(img))
    }

    /// A first-cached-level tile from level 0, read `READ_BLOCK` pixels square at a time.
    fn cut_from_level0(&self, t: TileCoord) -> Result<RgbaImage, String> {
        let p = self.info().pyramid;
        let (x, y, w, h) = p.tile_rect(t);
        let f = 1u64 << t.level;
        let (x0, y0) = (x * f, y * f);
        let (x1, y1) = ((x0 + w as u64 * f).min(p.width), (y0 + h as u64 * f).min(p.height));
        let mut out = RgbaImage::filled(w, h, [255, 255, 255, 255]);
        let step = READ_BLOCK as u64;
        let mut by = y0;
        while by < y1 {
            let bh = (y1 - by).min(step) as u32;
            let mut bx = x0;
            while bx < x1 {
                let bw = (x1 - bx).min(step) as u32;
                let block = self.base.read_level0(bx, by, bw, bh).map_err(|e| e.to_string())?;
                let small = block.downsample(f as u32);
                out.blit(&small, ((bx - x0) / f) as u32, ((by - y0) / f) as u32);
                bx += step;
            }
            by += step;
        }
        Ok(out)
    }

    /// Tile `t` from its (up to four) children at the level below, each box-filtered by 2.
    fn fold(&self, t: TileCoord, mut child: impl FnMut(TileCoord) -> Result<Option<RgbaImage>, String>) -> Result<RgbaImage, String> {
        let p = self.info().pyramid;
        let (_, _, w, h) = p.tile_rect(t);
        let mut out = RgbaImage::filled(w, h, [255, 255, 255, 255]);
        for dy in 0..2 {
            for dx in 0..2 {
                let c = TileCoord::new(t.level - 1, t.col * 2 + dx, t.row * 2 + dy);
                if !p.contains(c) {
                    continue;
                }
                if let Some(img) = child(c)? {
                    out.blit(&img.downsample(2), dx * TILE / 2, dy * TILE / 2);
                }
            }
        }
        Ok(out)
    }

    /// Paints a built unit into the overview, so the coarse levels show it at once.
    fn paint_overview(&self, unit: TileCoord, img: &RgbaImage, ov_level: u8) {
        if unit.level > ov_level {
            return;
        }
        let f = 1u32 << (ov_level - unit.level);
        let small = img.downsample(f);
        {
            let mut g = self.overview.image.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ov) = g.as_mut() {
                ov.blit(&small, unit.col * TILE / f, unit.row * TILE / f);
            }
        }
        self.overview.generation.fetch_add(1, Ordering::AcqRel);
    }
}
