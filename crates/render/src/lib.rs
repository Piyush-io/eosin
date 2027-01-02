//! Everything between a slide's tiles and a view of it, with no UI: viewport math, what a view
//! draws and asks for, the background loader and its bounded cache, and rendering a view to an
//! image. The desktop app turns plans into Rune elements; the CLI renders with `export`.

pub mod adjust;
pub mod cache;
pub mod export;
pub mod link;
pub mod loader;
pub mod plan;
pub mod tissue;
pub mod viewport;

pub use adjust::Adjust;
pub use cache::{Priority, TileImage, TileKey};
pub use loader::{Job, LoaderStats, TileLoader};
pub use plan::{DrawTile, Plan, ViewRequest, plan};
pub use viewport::Camera;
