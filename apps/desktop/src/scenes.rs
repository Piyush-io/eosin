//! Named states for headless captures (`--snap out.png --scene NAME --settle`): the library, a
//! slide fitted and at 40x, a single-level (Motic) slide zoomed out, a compare view, the panels,
//! observations, and the Ask panel. They read the folder from `WSI_LIBRARY`, else
//! `~/openslide-testdata`, and default to the public OpenSlide test slides (`CMU-1`, ...).
//!
//! Every scene keeps its findings, observations and capture log in a temporary folder of its
//! own: a capture never reads or writes the user's.

use crate::annotations::{Kind, Store};
use crate::app::{App, Panel, SettingsPage, Tool};
use crate::copilot::Answer;
use crate::observations::Said;
use crate::pane::Start;
use crate::recent::Recent;
use serde_json::json;
use std::path::{Path, PathBuf};
use wsi_capture::Viewport;
use wsi_render::Adjust;

#[allow(clippy::type_complexity)]
pub const SCENES: &[(&str, fn(&mut App))] = &[
    ("library", |s| scene(s, library)),
    ("recent", |s| scene(s, recent)),
    ("first", |s| scene(s, first)),
    ("drop", |s| scene(s, drop)),
    ("fit", |s| scene(s, fit)),
    ("x20", |s| scene(s, x20)),
    ("x40", |s| scene(s, x40)),
    ("cells", |s| scene(s, cells)),
    ("motic", |s| scene(s, motic)),
    ("compare", |s| scene(s, compare)),
    ("compare-x10", |s| scene(s, compare_x10)),
    ("unlinked", |s| scene(s, unlinked)),
    ("consent", |s| scene(s, consent)),
    ("loose", |s| scene(s, loose)),
    ("settings", |s| scene(s, |s| settings(s, SettingsPage::General))),
    ("appearance", |s| scene(s, |s| settings(s, SettingsPage::Appearance))),
    ("about", |s| scene(s, |s| settings(s, SettingsPage::About))),
    ("settings-search", |s| scene(s, settings_search)),
    ("keys", |s| scene(s, keys)),
    ("keys-change", |s| scene(s, keys_change)),
    ("alone", |s| scene(s, alone)),
    ("info", |s| scene(s, info)),
    ("display", |s| scene(s, display)),
    ("annotated", |s| scene(s, annotated)),
    ("observations", |s| scene(s, observations)),
    ("ask", |s| scene(s, ask)),
    ("debug", |s| scene(s, debug)),
    ("update", |s| scene(s, update)),
];

/// A newer release staged: the titlebar's "Restart to update", over a fitted slide.
fn update(s: &mut App) {
    fit(s);
    s.updater.show(crate::update::Status::Ready("0.1.1".into()));
}

/// Runs a scene on stores of its own, in a temporary folder.
fn scene(s: &mut App, f: fn(&mut App)) {
    let dir = std::env::temp_dir().join(format!("wsi-scene-{}", std::process::id()));
    s.recent = crate::recent::Store::open(dir.join("recent.json"));
    s.keymap = crate::keymap::Keymap::open(dir.join("keys.json"));
    s.prefs = crate::prefs::Store::open(dir.join("settings.json"));
    s.annotations = Store::new(dir.join("annotations"));
    s.observations = crate::observations::Store::new(dir.join("observations"));
    s.layer = crate::layer::Layer::new(Some(dir.join("capture")));
    f(s);
}

fn ensure_library(s: &mut App) {
    if s.library.is_some() {
        return;
    }
    let root = std::env::var_os("WSI_LIBRARY").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("openslide-testdata"));
    s.open_library(&root);
}

/// A slide in the library by file stem (case-insensitive).
fn find(s: &App, stem: &str) -> Option<PathBuf> {
    s.library.as_ref()?.slides().find(|e| e.stem.eq_ignore_ascii_case(stem)).map(|e| e.path.clone())
}

fn open(s: &mut App, stems: &[&str], start: Start) {
    ensure_library(s);
    let paths: Vec<PathBuf> = stems.iter().filter_map(|st| find(s, st)).collect();
    s.open_tab(&paths, start);
}

/// Where the scenes look: `WSI_SCENE_SLIDE`, else OpenSlide's public Aperio H&E `CMU-1`.
fn slide() -> String {
    std::env::var("WSI_SCENE_SLIDE").unwrap_or_else(|_| "CMU-1".into())
}

/// A point of the slide as fractions, `WSI_SCENE_AT=x,y`, else its centre.
fn at() -> [f64; 2] {
    std::env::var("WSI_SCENE_AT")
        .ok()
        .and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
        })
        .unwrap_or([0.5, 0.5])
}

fn library(s: &mut App) {
    ensure_library(s);
    if let Some(at) = find(s, &slide()).and_then(|p| s.locate(&p)) {
        s.sel = at;
    }
}

/// The start screen with a few things opened before: the library's own slides, then made-up
/// names (nothing there to picture).
fn recent(s: &mut App) {
    ensure_library(s);
    let real: Vec<PathBuf> = s.library.iter().flat_map(|l| l.slides()).map(|e| e.path.clone()).take(2).collect();
    s.library = None;
    s.recent.clear();
    let at = |p: &str| PathBuf::from("/Volumes/Slides").join(p);
    s.recent.add(Recent::Folder(at("Demo")));
    s.recent.add(Recent::Folder(at("Teaching set")));
    s.recent.add(Recent::Slides(vec![at("Demo/AB-1001/AB-1001-HE.svs"), at("Demo/AB-1001/AB-1001-Ki67.svs")]));
    if real.len() == 2 {
        s.recent.add(Recent::Slides(real.clone()));
    }
    for p in real {
        s.recent.add(Recent::Slides(vec![p]));
    }
    s.want_recent_thumbs();
}

/// The start screen on a first launch.
fn first(s: &mut App) {
    s.library = None;
    s.recent.clear();
}

/// Files from another app held over a slide.
fn drop(s: &mut App) {
    fit(s);
    s.dropping = true;
}

/// The website's picture.
fn x20(s: &mut App) {
    open(s, &[&slide()], Start::Mag { mag: 20.0, at: at() });
}

fn fit(s: &mut App) {
    open(s, &[&slide()], Start::Fit);
}

fn x40(s: &mut App) {
    open(s, &[&slide()], Start::Mag { mag: 40.0, at: at() });
}

/// 10x with the cells of a 0.6 × 0.4 mm box about the scene point counted.
fn cells(s: &mut App) {
    let Some((path, _, c)) = placed(s) else { return };
    s.open_tab(std::slice::from_ref(&path), Start::Mag { mag: 10.0, at: at() });
    s.tool = Tool::Count;
    let Ok(o) = s.services.registry.open(&path) else { return };
    let um = o.slide_info().mpp_mean().unwrap_or(0.25);
    if let Some(p) = s.tab_mut().and_then(|t| t.panes.first_mut()) {
        p.slide = Some(o);
    }
    crate::cells::start(s, 0, [c[0] - 300.0 / um, c[1] - 200.0 / um], [c[0] + 300.0 / um, c[1] + 200.0 / um], None);
}

fn motic(s: &mut App) {
    let stem = std::env::var("WSI_SCENE_MOTIC").unwrap_or_else(|_| slide());
    open(s, &[&stem], Start::Fit);
}

fn compare(s: &mut App) {
    let stems = std::env::var("WSI_SCENE_COMPARE").unwrap_or_else(|_| "CMU-1,CMU-2,CMU-3".into());
    let stems: Vec<&str> = stems.split(',').map(str::trim).collect();
    // Serial sections aren't registered: fitted, each shows its whole section side by side.
    open(s, &stems, Start::Fit);
}

/// The compare slides linked at 10x: one magnification, each pane with its own minimap.
fn compare_x10(s: &mut App) {
    let stems = std::env::var("WSI_SCENE_COMPARE").unwrap_or_else(|_| "CMU-1,CMU-2,CMU-3".into());
    let stems: Vec<&str> = stems.split(',').map(str::trim).collect();
    open(s, &stems, Start::Mag { mag: 10.0, at: at() });
}

/// The compare slides each on its own: every pane has its magnifications.
fn unlinked(s: &mut App) {
    compare(s);
    s.toggle_link();
}

/// An agent asked for a screenshot: the reader is asked first.
fn consent(s: &mut App) {
    fit(s);
    let (reply, _) = std::sync::mpsc::channel();
    let ask = crate::control::Command { req: serde_json::json!({ "cmd": "screenshot", "path": "/dev/null" }), reply };
    let _ = s.captures.admit(ask);
}

fn info(s: &mut App) {
    fit(s);
    s.toggle_panel(Panel::Info);
}

/// 20x with the display panel open and the slide brightened, more contrast, less saturation.
fn display(s: &mut App) {
    open(s, &[&slide()], Start::Mag { mag: 20.0, at: at() });
    if let Some(path) = s.tab().map(|t| t.focused().path.clone()) {
        s.set_adjustment(&path, Adjust { brightness: 0.06, contrast: 1.25, gamma: 1.1, saturation: 0.8 });
    }
    s.toggle_panel(Panel::Display);
}

/// The scene slide, opened now (not in the background) to place things on it: its path, size
/// and the scene point in level-0 pixels.
fn placed(s: &mut App) -> Option<(PathBuf, (f64, f64), [f64; 2])> {
    ensure_library(s);
    let path = find(s, &slide())?;
    let o = s.services.registry.open(&path).ok()?;
    let (w, h) = (o.slide_info().width as f64, o.slide_info().height as f64);
    let [fx, fy] = at();
    Some((path, (w, h), [w * fx, h * fy]))
}

/// A mark, a box and a line in different colours about `c`.
fn findings(s: &mut App, path: &Path, c: [f64; 2]) {
    let notes = [
        (Kind::Point, vec![[c[0] - 600.0, c[1] - 300.0]], "mitosis", "yellow"),
        (Kind::Rect, vec![[c[0] - 200.0, c[1] - 500.0], [c[0] + 900.0, c[1] + 300.0]], "tumour", "green"),
        (Kind::Line, vec![[c[0] - 1100.0, c[1] + 600.0], [c[0] + 400.0, c[1] + 600.0]], "margin", "cyan"),
    ];
    for (kind, points, label, color) in notes {
        let _ = s.annotations.add(path, kind, points, label.into(), color);
    }
}

/// 10x with a mark, a box and a line in different colours, and the findings panel.
fn annotated(s: &mut App) {
    let Some((path, _, c)) = placed(s) else { return };
    findings(s, &path, c);
    s.open_tab(&[path], Start::Mag { mag: 10.0, at: at() });
    s.ink = 1;
    s.tool = Tool::Box;
    s.toggle_panel(Panel::Annotations);
}

/// A box of the slide shown at `mag` about `c` (a 1400 × 1000 point view at 40x).
fn view_at(c: [f64; 2], mag: f64) -> Viewport {
    let (w, h) = (1400.0 * 40.0 / mag, 1000.0 * 40.0 / mag);
    Viewport { x: c[0] - w / 2.0, y: c[1] - h / 2.0, w, h }
}

/// A short read replayed into the capture: the overview, a sweep at 5x, looks at 10x and 20x, a
/// peek at 40x, a return to the first look, then zooming out. Returns when it ended (ms).
fn replay_read(s: &mut App, path: &Path, size: (f64, f64), c: [f64; 2]) -> f64 {
    let frame = crate::layer::frame_ref(path);
    let whole = Viewport { x: 0.0, y: 0.0, w: size.0, h: size.1 };
    let first = [c[0] - 2600.0, c[1] - 1400.0];
    // (from ms, to ms, viewport at the start, at the end, magnification)
    let plan: [(f64, f64, Viewport, Viewport, f64); 7] = [
        (0.0, 3000.0, whole, whole, 1.0),
        (3000.0, 7000.0, view_at([c[0] - 9000.0, c[1] + 3000.0], 5.0), view_at([c[0] + 3000.0, c[1] + 3000.0], 5.0), 5.0),
        (7000.0, 11000.0, view_at(first, 10.0), view_at(first, 10.0), 10.0),
        (11000.0, 14000.0, view_at([c[0] + 2200.0, c[1] - 600.0], 20.0), view_at([c[0] + 2200.0, c[1] - 600.0], 20.0), 20.0),
        (14000.0, 14700.0, view_at([c[0] + 2500.0, c[1] - 400.0], 40.0), view_at([c[0] + 2500.0, c[1] - 400.0], 40.0), 40.0),
        (14700.0, 17500.0, view_at(first, 10.0), view_at(first, 10.0), 10.0),
        (17500.0, 18000.0, view_at(c, 2.5), view_at(c, 2.5), 2.5),
    ];
    let rec = &mut s.layer.recorder;
    rec.open_frame(0.0, &frame, size.0 as u64, size.1 as u64, Some(40.0), Some(0.2669));
    for (t0, t1, a, b, mag) in plan {
        let mut t = t0;
        while t < t1 {
            let f = (t - t0) / (t1 - t0);
            let v = Viewport { x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f, w: a.w, h: a.h };
            rec.view(t, &frame, v, Some(mag), mag / 40.0, Some("objective"));
            rec.input(t);
            t += 50.0;
        }
    }
    s.layer.recorder.tick(18000.0);
    18000.0
}

/// The Findings panel with two observations, one dictated.
fn observations(s: &mut App) {
    let Some((path, _, c)) = placed(s) else { return };
    findings(s, &path, c);
    let notes = [
        ("Sheets of atypical cells with frequent mitoses", view_at([c[0] - 2600.0, c[1] - 1400.0], 10.0), 10.0, Said::Dictated),
        ("No capsular invasion in this field", view_at([c[0] + 2200.0, c[1] - 600.0], 20.0), 20.0, Said::Typed),
    ];
    for (text, v, mag, said) in notes {
        let _ = s.observations.add(&path, text, said, v, Some(mag));
    }
    s.open_tab(&[path], Start::Mag { mag: 5.0, at: at() });
    s.toggle_panel(Panel::Annotations);
}

/// The Ask panel: one question answered with references, a second one out.
fn ask(s: &mut App) {
    let Some((path, size, c)) = placed(s) else { return };
    findings(s, &path, c);
    let end = replay_read(s, &path, size, c);
    s.layer.resume_at(end);
    let _ = s.observations.add(&path, "Sheets of atypical cells with frequent mitoses", Said::Dictated, view_at([c[0] - 2600.0, c[1] - 1400.0], 10.0), Some(10.0));
    s.open_tab(std::slice::from_ref(&path), Start::Mag { mag: 5.0, at: at() });
    s.toggle_panel(Panel::Ask);
    // The references point at the replayed read's longest looks at 10x and 20x.
    let steps = s.read_of(&path).map(|(steps, _)| steps).unwrap_or_default();
    let look_at = |mag: f64| steps.iter().filter(|st| st.kind == wsi_capture::StepKind::Look && st.magnification == Some(mag)).max_by(|a, b| a.dwell_ms.total_cmp(&b.dwell_ms)).map(|st| st.id.clone()).unwrap_or_default();
    let (at10, at20) = (look_at(10.0), look_at(20.0));
    if let Ok(id) = s.ask_copilot("Where did I see the most mitoses?", Said::Dictated) {
        let answer = Answer {
            text: "Most in the field you held longest at 10x and came back to; you noted frequent mitoses there and marked one (finding 1). The 20x field just right of it is where you noted no capsular invasion.".into(),
            sources: vec![json!({ "step": at10 }), json!({ "finding": 1 }), json!({ "observation": 1 }), json!({ "step": at20 })],
        };
        let _ = s.answer_copilot(id, answer);
    }
    // An assistant is connected and has the second question.
    let (tx, _rx) = std::sync::mpsc::channel();
    s.copilot.next_question(0.0, 60.0, tx);
    let _ = s.ask_copilot("Is the Ki67 hot spot in the same area?", Said::Typed);
}

fn debug(s: &mut App) {
    x40(s);
    s.show_debug = true;
}

/// The settings, over a fitted slide.
fn settings(s: &mut App, page: SettingsPage) {
    fit(s);
    s.show_page(page);
}

fn keys(s: &mut App) {
    settings(s, SettingsPage::Shortcuts);
}

/// What a search finds, on every page.
fn settings_search(s: &mut App) {
    settings(s, SettingsPage::General);
    s.settings_search = rune::TextEdit::new("slide");
}

/// A slide opened by itself, from no library.
fn loose(s: &mut App) {
    fit(s);
    s.library = None;
}

/// Some shortcuts changed, and another waiting for keys that are already taken.
fn keys_change(s: &mut App) {
    use crate::keymap::{Command, Taken};
    keys(s);
    s.change_keys(|map| map.set(Command::CountCells, &["mod+shift+k".parse().expect("keys")]));
    s.change_keys(|map| map.set(Command::Library, &["mod+j".parse().expect("keys")]));
    s.change_keys(|map| map.set(Command::Link, &[]));
    s.rebind(Command::NextSlide);
    if let Some(r) = &mut s.rebinding {
        r.refused = Some(("c".parse().expect("keys"), Taken::By(Command::Compare)));
    }
}

/// ⌘\ over the info panel: the slide alone in the frame.
fn alone(s: &mut App) {
    info(s);
    s.toggle_sides();
}
