//! A fast native whole-slide image viewer: a Rune shell over `wsi-slide` (slide I/O and
//! pyramids), `wsi-render` (viewport math, tile scheduling and cache) and `wsi-library` (cases
//! and stains).
//!
//! Environment: `WSI_LIBRARY` opens a folder at launch, `WSI_CACHE_MB` sets the tile cache budget
//! (1024), `WSI_GPU=0` draws on the CPU, `WSI_THREADS` sets the decode threads, `WSI_DEBUG=1`
//! shows the cache readout, `WSI_PREBUILD=0` builds pyramids only for slides opened,
//! `WSI_CACHE_DIR` moves the pyramid cache.

pub mod annotations;
pub mod app;
pub mod config;
pub mod consent;
pub mod control;
pub mod copilot;
pub mod display;
pub mod export;
pub mod keys;
pub mod layer;
pub mod observations;
pub mod pane;
pub mod scenes;
pub mod services;
pub mod theme;
pub mod view;
pub mod voice;

use rune::AppSpec;
use std::time::Duration;

pub const NAME: &str = wsi_places::APP;
pub const WINDOW: (f32, f32) = (1440.0, 900.0);

/// A headless `--settle` capture waits this long at most for tiles, thumbnails and builds.
const SETTLE: Duration = Duration::from_secs(120);

pub fn run() {
    let gpu = config::Config::from_env().gpu;
    let spec = AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        min_size: Some((720.0, 480.0)),
        scenes: scenes::SCENES,
        ..AppSpec::new(NAME, WINDOW, app::init, view::view)
    };
    let a = rune::App::new(spec)
        .settle_ready(SETTLE, |s: &app::App| s.settled())
        .titlebar(rune::Titlebar::new(theme::TITLEBAR_H).traffic_lights(theme::TRAFFIC_LIGHTS.0, theme::TRAFFIC_LIGHTS.1))
        .on_key_capture(keys::dispatch)
        .on_key_up_capture(keys::release)
        .on_focus(app::window_focus)
        .on_quit(app::quit);
    // `WSI_GPU=0`: Rune's CPU painter draws the same tile elements, for machines without a
    // usable GPU and for comparing.
    let a = if gpu { a } else { a.cpu_first(rune::CpuFirst::Only) };
    a.run();
}
