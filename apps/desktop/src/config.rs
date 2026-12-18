//! The app's settings, from the environment (`WSI_*`), read once at launch.

use std::path::PathBuf;

/// Tile cache budget when `WSI_CACHE_MB` doesn't say.
pub const DEFAULT_BUDGET_MB: usize = 1024;

#[derive(Clone, Debug)]
pub struct Config {
    /// Decoded-tile cache budget in bytes (`WSI_CACHE_MB`).
    pub budget: usize,
    /// Draw on the GPU (`WSI_GPU=0` draws on the CPU, through Rune's CPU painter).
    pub gpu: bool,
    /// A folder to open at launch (`WSI_LIBRARY`), else none until one is chosen.
    pub library: Option<PathBuf>,
    /// Where built pyramids go (`WSI_CACHE_DIR`, else the app's cache folder: see `wsi-places`).
    pub cache_root: PathBuf,
    /// Tile decode threads (`WSI_THREADS`).
    pub threads: usize,
    /// Show the debug overlay from the start (`WSI_DEBUG=1`).
    pub debug: bool,
    /// Build every unbuilt slide's pyramid in the background, one at a time, after the slides
    /// being viewed (`WSI_PREBUILD=0` builds only what's opened).
    pub prebuild: bool,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn flag(name: &str, default: bool) -> bool {
    match var(name).as_deref() {
        Some("0" | "false" | "no" | "off") => false,
        Some(_) => true,
        None => default,
    }
}

impl Config {
    pub fn from_env() -> Config {
        let mb = var("WSI_CACHE_MB").and_then(|v| v.parse::<usize>().ok()).filter(|v| *v >= 64).unwrap_or(DEFAULT_BUDGET_MB);
        Config {
            budget: mb << 20,
            gpu: flag("WSI_GPU", true),
            library: var("WSI_LIBRARY").map(PathBuf::from),
            cache_root: wsi_slide::default_cache_root(),
            threads: var("WSI_THREADS").and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or_else(wsi_render::loader::default_threads),
            debug: flag("WSI_DEBUG", false),
            prebuild: flag("WSI_PREBUILD", true),
        }
    }
}
