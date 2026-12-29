//! Slide I/O: every slide as tiles of a uniform 2x pyramid ([`TileSource`]), read through
//! OpenSlide, with a disk-cached pyramid built for files that have no usable coarse levels.
//!
//! Nothing here knows about the UI: the desktop app, the CLI and any future remote tile server
//! all go through [`TileSource`].

pub mod builder;
pub mod cache;
pub mod cached;
pub mod jpeg;
pub mod openslide;
pub mod pack;
pub mod pyramid;
pub mod slide;
pub mod source;

pub use builder::{BuildError, BuildReport};
pub use cached::CachedSource;
pub use wsi_image::{self as image, RgbaImage};
pub use pack::{cache_dir_for, default_cache_root};
pub use pyramid::{Pyramid, TILE, TileCoord};
pub use slide::Slide;
pub use source::{AssociatedImage, BuildProgress, MetaSource, NativeLevel, SlideError, SlideInfo, TileError, TileSource};
