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
pub mod cells;
pub mod config;
pub mod consent;
pub mod control;
pub mod copilot;
pub mod display;
pub mod export;
pub mod icons;
pub mod keymap;
pub mod keys;
pub mod layer;
pub mod link;
pub mod observations;
pub mod pane;
pub mod prefs;
pub mod recent;
pub mod scenes;
pub mod services;
pub mod theme;
pub mod update;
pub mod view;
pub mod voice;

use rune::AppSpec;
use std::time::Duration;

pub const NAME: &str = wsi_places::APP;
/// The bundle's identifier (`Cargo.toml`'s bundle metadata and the packaging scripts say the same).
pub const BUNDLE_ID: &str = "io.github.piyush-io.eosin";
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
        // Dark only: the slide is the brightest thing shown.
        .color_scheme(rune::ColorScheme::Dark)
        .settle_ready(SETTLE, |s: &app::App| s.settled())
        .titlebar(rune::Titlebar::new(theme::TITLEBAR_H).traffic_lights(theme::TRAFFIC_LIGHTS.0, theme::TRAFFIC_LIGHTS.1))
        .on_key_capture(keys::dispatch)
        .on_key_up_capture(keys::release)
        .on_focus(app::window_focus)
        .on_quit(app::quit)
        .on_open_files(|s: &mut app::App, paths, tx| {
            s.open_paths(paths);
            tx.instant();
        })
        .menu_item(rune::MenuItem::new("Settings…", app::show_settings).id("settings").key_equivalent("cmd+,".parse().expect("keys")).keys_first())
        .menu_item(rune::MenuItem::new("Check for Updates…", app::check_for_updates).id("check-for-updates"))
        .menu_item(rune::MenuItem::new("Set Up Agents…", app::set_up_agents).id("set-up-agents"));
    // After the first frame: a waiting update supervisor hears the new version is up, and the
    // updater starts (its first check waits a while longer).
    let handle = a.handle();
    let a = a.on_ready(move |_: &rune::WindowHandle| {
        update::first_frame();
        handle.update(|s: &mut app::App, _: &mut rune::Tx| {
            s.updater.start(s.prefs.get());
        });
        // The `eosin` command goes on the PATH, for people and agents (an installed app only).
        std::thread::spawn(|| app::agent_machine().map(|m| wsi_agents::link_command(&m)));
    });
    // `WSI_GPU=0`: Rune's CPU painter draws the same tile elements, for machines without a
    // usable GPU and for comparing.
    let a = if gpu { a } else { a.cpu_first(rune::CpuFirst::Only) };
    a.run();
}
