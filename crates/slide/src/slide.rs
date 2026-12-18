//! Opening a slide file: OpenSlide directly when the file's own levels reach an overview, else
//! through the disk-cached pyramid.

use crate::builder::{BuildError, BuildReport};
use crate::cached::{CachedSource, OVERVIEW_SIDE};
use crate::image::RgbaImage;
use crate::openslide::OpenSlideSource;
use crate::pyramid::TileCoord;
use crate::source::{BuildProgress, SlideError, SlideInfo, TileError, TileSource};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// An open slide file.
pub enum Slide {
    /// The file's own pyramid serves every level.
    Native(Box<OpenSlideSource>),
    /// The file's coarse levels come from a built pyramid.
    Cached(Arc<CachedSource>),
}

impl Slide {
    /// Opens `path`, finding its built pyramid in `cache_root` when it needs one.
    pub fn open(path: &Path, cache_root: &Path) -> Result<Slide, SlideError> {
        let base = OpenSlideSource::open(path)?;
        if base.cheap_overview_level(OVERVIEW_SIDE).is_some() {
            Ok(Slide::Native(Box::new(base)))
        } else {
            Ok(Slide::Cached(Arc::new(CachedSource::new(base, cache_root)?)))
        }
    }

    fn source(&self) -> &dyn TileSource {
        match self {
            Slide::Native(s) => s.as_ref(),
            Slide::Cached(s) => s.as_ref(),
        }
    }

    /// A pyramid has to be built before the slide can be seen zoomed out.
    pub fn needs_build(&self) -> bool {
        matches!(self, Slide::Cached(c) if !c.is_complete())
    }

    /// The cached pyramid, for slides that use one.
    pub fn cached(&self) -> Option<&Arc<CachedSource>> {
        match self {
            Slide::Cached(c) => Some(c),
            Slide::Native(_) => None,
        }
    }

    /// Builds the pyramid if it needs one (see [`CachedSource::build`]).
    pub fn build(&self, threads: usize, cancel: &AtomicBool) -> Result<BuildReport, BuildError> {
        match self {
            Slide::Cached(c) => c.build(threads, cancel),
            Slide::Native(_) => Err(BuildError::NotNeeded),
        }
    }

    /// Called from a build thread whenever its progress moves.
    pub fn on_progress(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Slide::Cached(c) = self {
            c.on_progress(f);
        }
    }

    /// A thumbnail at most `max_side` pixels on its longer side, from the overview level; `None`
    /// while the pyramid it would come from isn't built.
    pub fn thumbnail(&self, max_side: u32) -> Result<Option<RgbaImage>, TileError> {
        if self.needs_build() {
            return Ok(None);
        }
        let p = self.pyramid();
        // The finest level at most twice the size asked for, then area-averaged down to it.
        let k = p.level_fitting(max_side as u64 * 2);
        let (w, h) = p.level_size(k);
        let img = self.read_region(k, 0, 0, w as u32, h as u32)?;
        let scale = (max_side as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
        Ok(Some(img.resize_area(tw, th)))
    }
}

impl TileSource for Slide {
    fn info(&self) -> &SlideInfo {
        self.source().info()
    }
    fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError> {
        self.source().read_tile(t)
    }
    fn tile_generation(&self, t: TileCoord) -> u32 {
        self.source().tile_generation(t)
    }
    fn is_ready(&self, t: TileCoord) -> bool {
        self.source().is_ready(t)
    }
    fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError> {
        self.source().associated_image(name)
    }
    fn build_progress(&self) -> Option<BuildProgress> {
        self.source().build_progress()
    }
}
