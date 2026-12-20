//! A slide whose file has no usable coarse levels (a single-level 9-gigapixel TIFF): its fine
//! levels read from the file on demand, its coarse ones from a pyramid built once into the disk
//! cache ([`crate::pack`]).
//!
//! While the pyramid builds ([`crate::builder`]) the slide stays viewable: levels finer than
//! [`FIRST_CACHED_LEVEL`] read straight from the file as ever, built tiles are served as they
//! land, and an in-memory overview (the slide at the overview level, painted in as each part
//! is built) stands in for the coarse levels, so a zoomed-out view fills in progressively.

use crate::image::RgbaImage;
use crate::openslide::OpenSlideSource;
use crate::pack::{Fingerprint, Pack, cache_dir_for};
use crate::pyramid::{TILE, TileCoord};
use crate::source::{BuildProgress, SlideError, SlideInfo, TileError, TileSource};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Levels from here up are built into the cache; finer ones read from the file. Level 2 (4x) is
/// the first a screen can't afford to read from level 0 (16 times its pixels decoded); level 1
/// costs 4, the same as any 2x step, and caching it would hold three quarters of the cache's
/// bytes (a 9-gigapixel slide's level 1 is 2.3 gigapixels).
pub const FIRST_CACHED_LEVEL: u8 = 2;

/// The overview's longer side at most: the level thumbnails, the minimap and the always-drawn
/// backdrop come from, and what the build paints in as it goes (16 MB of RGBA at most).
pub const OVERVIEW_SIDE: u64 = 2048;

pub(crate) type Listener = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Overview {
    pub level: u8,
    pub image: Mutex<Option<RgbaImage>>,
    pub generation: AtomicU32,
}

pub struct CachedSource {
    pub(crate) base: OpenSlideSource,
    pub(crate) dir: PathBuf,
    pub(crate) fingerprint: Fingerprint,
    pub(crate) pack: RwLock<Option<Arc<Pack>>>,
    pub(crate) complete: AtomicBool,
    pub(crate) overview: Overview,
    pub(crate) done: AtomicU64,
    pub(crate) total: AtomicU64,
    pub(crate) building: AtomicBool,
    pub(crate) failed: Mutex<Option<String>>,
    pub(crate) listeners: Mutex<Vec<Listener>>,
}

impl CachedSource {
    /// Wraps `base`, using a complete pyramid already in `cache_root` if there is one.
    pub fn new(base: OpenSlideSource, cache_root: &Path) -> Result<Self, SlideError> {
        let path = base.info().path.clone();
        let fingerprint = Fingerprint::of(&path)?;
        let dir = cache_dir_for(cache_root, &path);
        let pyramid = base.info().pyramid;
        let pack = Pack::open(&dir, fingerprint, pyramid).filter(|p| p.first_level() == FIRST_CACHED_LEVEL).map(Arc::new);
        // A pack that doesn't match (the slide was replaced, or the index is damaged) is dropped
        // now, so the cache never holds two pyramids of one slide; the build starts from nothing.
        if pack.is_none() {
            crate::cache::drop_pack(&dir);
        }
        let complete = pack.is_some();
        let level = pyramid.level_fitting(OVERVIEW_SIDE).max(FIRST_CACHED_LEVEL);
        Ok(Self {
            base,
            dir,
            fingerprint,
            pack: RwLock::new(pack),
            complete: AtomicBool::new(complete),
            overview: Overview { level, image: Mutex::new(None), generation: AtomicU32::new(0) },
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            building: AtomicBool::new(false),
            failed: Mutex::new(None),
            listeners: Mutex::new(Vec::new()),
        })
    }

    /// The pyramid is built and on disk.
    pub fn is_complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }

    pub fn cache_dir(&self) -> &Path {
        &self.dir
    }

    /// Records that a viewer opened the slide (for the cache's least-recently-used order). Does
    /// file I/O: call it off the UI thread.
    pub fn record_open(&self) {
        if self.is_complete()
            && let Err(e) = crate::cache::record_open(&self.dir, &self.base.info().path, self.fingerprint)
        {
            eprintln!("eosin: couldn't record a cache use in {}: {e}", self.dir.display());
        }
    }

    /// Why the last build failed, if it did.
    pub fn failure(&self) -> Option<String> {
        self.failed.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Called (from a build thread) whenever built tiles or overview pixels land.
    pub fn on_progress(&self, f: impl Fn() + Send + Sync + 'static) {
        self.listeners.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::new(f));
    }

    pub(crate) fn notify(&self) {
        let ls: Vec<Listener> = self.listeners.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for l in ls {
            l();
        }
    }

    fn pack(&self) -> Option<Arc<Pack>> {
        self.pack.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Tile `t` cut from the overview being painted in (`t.level >= overview.level`).
    fn cut_from_overview(&self, t: TileCoord) -> Option<RgbaImage> {
        let p = self.base.info().pyramid;
        let guard = self.overview.image.lock().unwrap_or_else(|e| e.into_inner());
        let ov = guard.as_ref()?;
        let f = 1u32 << (t.level - self.overview.level);
        let (_, _, w, h) = p.tile_rect(t);
        let part = ov.crop(t.col * TILE * f, t.row * TILE * f, w * f, h * f);
        drop(guard);
        Some(crate::openslide::fit(part, w, h))
    }
}

impl TileSource for CachedSource {
    fn info(&self) -> &SlideInfo {
        self.base.info()
    }

    fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError> {
        if t.level < FIRST_CACHED_LEVEL {
            return self.base.read_tile(t);
        }
        if let Some(pack) = self.pack()
            && let Some(r) = pack.get(t)
        {
            return r.map_err(TileError::Failed);
        }
        if self.is_complete() {
            return Err(TileError::Failed(format!("tile {t:?} is missing from the cache")));
        }
        if t.level >= self.overview.level
            && let Some(img) = self.cut_from_overview(t)
        {
            return Ok(img);
        }
        Err(TileError::Pending)
    }

    fn tile_generation(&self, t: TileCoord) -> u32 {
        if t.level >= self.overview.level && !self.is_complete() {
            self.overview.generation.load(Ordering::Acquire)
        } else {
            0
        }
    }

    fn is_ready(&self, t: TileCoord) -> bool {
        if t.level < FIRST_CACHED_LEVEL {
            return self.base.is_ready(t);
        }
        if self.is_complete() {
            return true;
        }
        t.level >= self.overview.level && self.building.load(Ordering::Acquire) || self.pack().is_some_and(|p| p.has(t))
    }

    fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError> {
        self.base.associated_image(name)
    }

    fn build_progress(&self) -> Option<BuildProgress> {
        if self.is_complete() {
            return None;
        }
        Some(BuildProgress { done: self.done.load(Ordering::Acquire), total: self.total.load(Ordering::Acquire) })
    }
}
