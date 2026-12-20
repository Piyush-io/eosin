//! The interface every slide is read through, whatever stores it: a vendor file through OpenSlide,
//! a cached pyramid beside it, or (later) a remote tile server.

use crate::image::RgbaImage;
use crate::pyramid::{Pyramid, TILE, TileCoord};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

/// One of the file's own levels, as the vendor stored it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NativeLevel {
    pub width: u64,
    pub height: u64,
    pub downsample: f64,
}

/// An image stored beside the slide: `label`, `macro`, `thumbnail`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AssociatedImage {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// Where a slide's calibration was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MetaSource {
    /// OpenSlide's standard properties (`openslide.mpp-x`, `openslide.objective-power`).
    OpenSlide,
    /// The scanner's free-text image description (`MPP = ...`, `AppMag = ...`), which OpenSlide
    /// doesn't parse for generic TIFFs.
    Description,
}

impl MetaSource {
    pub fn label(self) -> &'static str {
        match self {
            MetaSource::OpenSlide => "file metadata",
            MetaSource::Description => "image description",
        }
    }
}

/// What a slide is.
#[derive(Clone, Debug, Serialize)]
pub struct SlideInfo {
    pub path: PathBuf,
    /// The format's vendor as OpenSlide names it (`aperio`, `generic-tiff`, ...).
    pub vendor: String,
    pub width: u64,
    pub height: u64,
    pub native_levels: Vec<NativeLevel>,
    /// Microns per pixel at level 0, `(x, y)`; none when the file doesn't say (it's uncalibrated).
    pub mpp: Option<(f64, f64)>,
    /// Where `mpp` came from.
    pub mpp_source: Option<MetaSource>,
    /// The scanning objective's power (`40` for 40x), when the file says.
    pub objective: Option<f64>,
    /// Where `objective` came from.
    pub objective_source: Option<MetaSource>,
    pub associated: Vec<AssociatedImage>,
    pub properties: BTreeMap<String, String>,
    pub pyramid: Pyramid,
}

impl SlideInfo {
    /// The mean microns per level-0 pixel, for lengths that aren't along one axis.
    pub fn mpp_mean(&self) -> Option<f64> {
        self.mpp.map(|(x, y)| (x + y) * 0.5)
    }

    /// The objective power the slide's level 0 was scanned at: the file's, or else one inferred
    /// from its pixel size (0.25 µm/px is 40x by the usual convention).
    pub fn effective_objective(&self) -> Option<f64> {
        self.objective.or_else(|| self.mpp_mean().map(|m| (10.0 / m).round().clamp(1.0, 100.0)))
    }

    pub fn has_associated(&self, name: &str) -> bool {
        self.associated.iter().any(|a| a.name == name)
    }
}

/// A slide whose pyramid is still being built: how far along it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BuildProgress {
    pub done: u64,
    pub total: u64,
}

impl BuildProgress {
    /// The share done, 0..=1. A build that hasn't counted its work yet (queued behind another,
    /// `total` 0) is at 0: the pyramid is still missing.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64) as f32 }
    }
}

#[cfg(test)]
mod build_progress_tests {
    use super::BuildProgress;

    #[test]
    fn a_queued_build_is_at_zero_not_done() {
        assert_eq!(BuildProgress { done: 0, total: 0 }.fraction(), 0.0);
        assert_eq!(BuildProgress { done: 25, total: 100 }.fraction(), 0.25);
        assert_eq!(BuildProgress { done: 100, total: 100 }.fraction(), 1.0);
    }
}

/// Why a tile couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileError {
    /// The tile will exist once a pyramid build reaches it: ask again after the source's next
    /// progress notification.
    Pending,
    /// It can't be read (a corrupt file, an I/O error): don't ask again.
    Failed(String),
}

impl fmt::Display for TileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TileError::Pending => f.write_str("tile not built yet"),
            TileError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for TileError {}

/// Why a slide couldn't be opened or read.
#[derive(Debug)]
pub enum SlideError {
    /// Not a slide OpenSlide reads, or a damaged one.
    Unsupported(String),
    NotFound(PathBuf),
    Io(std::io::Error),
    /// The slide has no associated image of that name.
    NoAssociated(String),
    Read(String),
}

impl fmt::Display for SlideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SlideError::Unsupported(e) => write!(f, "not a readable slide: {e}"),
            SlideError::NotFound(p) => write!(f, "no such file: {}", p.display()),
            SlideError::Io(e) => write!(f, "{e}"),
            SlideError::NoAssociated(n) => write!(f, "the slide has no {n} image"),
            SlideError::Read(e) => write!(f, "couldn't read the slide: {e}"),
        }
    }
}

impl std::error::Error for SlideError {}

impl From<std::io::Error> for SlideError {
    fn from(e: std::io::Error) -> Self {
        SlideError::Io(e)
    }
}

impl From<TileError> for SlideError {
    fn from(e: TileError) -> Self {
        SlideError::Read(e.to_string())
    }
}

/// A slide as tiles of its virtual pyramid ([`crate::pyramid`]). Implementations are shared
/// across the tile workers: every method may be called from any thread at once.
pub trait TileSource: Send + Sync {
    fn info(&self) -> &SlideInfo;

    fn pyramid(&self) -> Pyramid {
        self.info().pyramid
    }

    /// The pixels of tile `t`, exactly [`Pyramid::tile_rect`]'s size, opaque.
    fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError>;

    /// A number that changes whenever tile `t`'s pixels do: a tile of a pyramid being built is
    /// painted in as the build goes. Constant for a finished slide.
    fn tile_generation(&self, _t: TileCoord) -> u32 {
        0
    }

    /// Reading tile `t` is cheap enough to ask for freely (it doesn't decode far more than it
    /// shows). A planner asks for coarser levels where this is false.
    fn is_ready(&self, t: TileCoord) -> bool {
        let _ = t;
        true
    }

    fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError>;

    /// How far a pyramid build has got; none when there is none running or needed.
    fn build_progress(&self) -> Option<BuildProgress> {
        None
    }

    /// The `w` x `h` region at `(x, y)` of level `level` (in that level's pixels), composed from
    /// tiles. Blocks on pending tiles' absence by failing: callers wanting a whole pyramid wait
    /// for the build first.
    fn read_region(&self, level: u8, x: u64, y: u64, w: u32, h: u32) -> Result<RgbaImage, TileError> {
        let p = self.pyramid();
        if level >= p.levels {
            return Err(TileError::Failed(format!("level {level} doesn't exist (the pyramid has {})", p.levels)));
        }
        let (lw, lh) = p.level_size(level);
        let mut out = RgbaImage::filled(w, h, [255, 255, 255, 255]);
        if x >= lw || y >= lh || w == 0 || h == 0 {
            return Ok(out);
        }
        let x1 = (x + w as u64).min(lw);
        let y1 = (y + h as u64).min(lh);
        let t = TILE as u64;
        for row in (y / t)..y1.div_ceil(t) {
            for col in (x / t)..x1.div_ceil(t) {
                let coord = TileCoord::new(level, col as u32, row as u32);
                let tile = self.read_tile(coord)?;
                let (tx, ty) = (col * t, row * t);
                // The part of the tile inside the region.
                let sx = x.saturating_sub(tx);
                let sy = y.saturating_sub(ty);
                let ex = (x1 - tx).min(tile.width as u64);
                let ey = (y1 - ty).min(tile.height as u64);
                if ex <= sx || ey <= sy {
                    continue;
                }
                let part = tile.crop(sx as u32, sy as u32, (ex - sx) as u32, (ey - sy) as u32);
                out.blit(&part, (tx + sx - x) as u32, (ty + sy - y) as u32);
            }
        }
        Ok(out)
    }
}
