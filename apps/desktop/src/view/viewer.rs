//! A viewer tab: the case's slides down the side, the toolbar, one to four panes, and the info
//! panel. Each pane draws its tiles in a world the live transform moves (`pane.rs`), so pans and
//! flings never rebuild the view; a rebuild happens when the tiles drawn change.

use super::{overlays, panel, shell};
use crate::annotations::PALETTE;
use crate::app::{App, Front, Panel, Thumb, Tool};
use crate::pane::{DragTrack, FLING_START, Pane};
use crate::theme::{self, INSET, PANE_GAP, PANE_RADIUS, RAIL_THUMB, RAIL_W, TOOLBAR_H};
use rune::{Cursor, Drag, El, GesturePhase, MagnifyEvent, Phase, PointerButton, ScrollSpec, SurfaceFit, Tx, WheelEvent, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, SegmentedControl};
use rune_theme_opencode::icons as ic;
use wsi_control::archive;

pub fn body(s: &App, k: &Kit, dark: bool) -> El {
    let Front::Viewer(ti) = s.front else { unreachable!("a viewer tab is in front") };
    let t = &s.tabs[ti];
    let rail = s.show_rail.then(|| rail(s, k)).flatten();
    let side = s.panel.map(|which| panel::panel(s, k, t.focused(), which));
    let many = t.panes.len() > 1;
    // Each pane is its own rounded card on the frame.
    let panes = row().key(format!("panes-{}", t.id)).w_full().grow(1.0).min_h(0.0).gap(PANE_GAP).px(PANE_GAP).pb(PANE_GAP).children(t.panes.iter().enumerate().map(|(i, p)| pane(s, k, dark, i, p, Seat { focused: i == t.focus, many, linked: t.linked })));
    let content = col().w_full().h_full().child(toolbar(s, k)).child(panes);
    shell(k, rail, content, side)
}

/// Where a pane sits in its tab: what its overlays show depends on it.
#[derive(Clone, Copy)]
pub struct Seat {
    pub focused: bool,
    /// More than one pane.
    pub many: bool,
    pub linked: bool,
}

impl Seat {
    /// Every pane shows its own magnification, scale bar and minimap: linked slides can sit at
    /// different magnifications (each at least its whole-slide view). Linked panes zoom as one,
    /// so the magnification presets show once, on the focused pane.
    pub fn controls(self) -> bool {
        !self.many || !self.linked || self.focused
    }
}

fn tool_button(k: &Kit, key: &str, icon: &'static rune::Icon, help: &str, shortcut: &str, on: bool, f: fn(&mut App)) -> El {
    IconButton::new(icon).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).help(help.to_string()).shortcut(shortcut.to_string()).pressed(on).on_press(move |s: &mut App, tx: &mut Tx| {
        f(s);
        s.refresh();
        tx.instant();
    }).build(k).key(key.to_string())
}

fn tool_name(t: Tool) -> (&'static str, &'static rune::Icon, &'static str) {
    match t {
        Tool::Pan => ("Pan", &ic::WINDOW_CURSOR, "Esc"),
        Tool::Ruler => ("Measure", &ic::PENCIL_LINE, "R"),
        Tool::Count => ("Count cells", &ic::WORKSPACE_NEW, "T"),
        Tool::Mark => ("Mark a finding", &ic::PLUS, "A"),
        Tool::Box => ("Outline a region", &ic::OUTLINE_MAXIMIZE, "B"),
    }
}

/// Three groups: what you're looking at (left), what a drag does (centre), what to show and
/// do with it (right).
fn toolbar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let t = s.tab().expect("a viewer tab");
    let p = t.focused();
    let entry = s.locate(&p.path).and_then(|at| s.entry(at));
    let (title, sub) = match entry {
        Some(e) => (e.name.label(), [e.name.case.clone(), e.name.block.as_ref().map(|b| format!("block {b}"))].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
        None => (p.path.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), String::new()),
    };
    let many = t.panes.len() > 1;
    let leading = row()
        .key("tb-lead")
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(2.0)
        .children(rail_case(s).is_some().then(|| tool_button(k, "t-rail", &ic::SIDEBAR, "Case slides", "S", s.show_rail, |s| s.show_rail = !s.show_rail)))
        .child(row().px(8.0).gap(8.0).items_center().min_w(0.0).child(text(title).font(k.ty.ui_medium).color(c.text_base).truncate()).child(text(sub).font(k.ty.small).color(c.text_faint).truncate()));
    let shown = Tool::shown();
    let picked = shown.iter().position(|x| *x == s.tool);
    let names: Vec<_> = shown.iter().map(|x| (tool_name(*x).0, tool_name(*x).1)).collect();
    let mut tools = SegmentedControl::icons_only(&names, picked).key("t-tools").label("Tool");
    for (i, x) in shown.iter().enumerate() {
        tools = tools.shortcut(i, tool_name(*x).2);
    }
    let tools = tools
        .on_pick(move |s: &mut App, i: usize, tx: &mut Tx| {
            s.tool = shown[i];
            tx.instant();
        })
        .build(k);
    let centre = row().key("tb-centre").items_center().gap(10.0).child(tools).children(s.tool.annotates().then(|| swatches(s, k)));
    let panel_button = |key: &str, icon: &'static rune::Icon, help: &str, shortcut: &str, which: Panel| {
        which.available().then(|| IconButton::new(icon).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).help(help.to_string()).shortcut(shortcut.to_string()).pressed(s.panel == Some(which)).on_press(move |s: &mut App, tx: &mut Tx| {
            s.toggle_panel(which);
            tx.instant();
        }).build(k).key(key.to_string()))
    };
    let trailing = row()
        .key("tb-trail")
        .grow(1.0)
        .min_w(0.0)
        .justify_end()
        .items_center()
        .gap(2.0)
        .child(tool_button(k, "t-split", &ic::SPLIT, "Compare: add the case's next slide (⌥-click a slide in the rail for that one)", "C", false, |s| s.add_pane()))
        .children(many.then(|| tool_button(k, "t-link", &ic::LINK, if t.linked { "Linked: panes move together (⌥-drag nudges one)" } else { "Unlinked: panes move alone" }, "L", t.linked, |s| s.toggle_link())))
        .child(tool_button(k, "t-mini", &ic::EYE, "Minimap", "M", s.show_minimap, |s| s.show_minimap = !s.show_minimap))
        .children(panel_button("t-display", &ic::SLIDERS, "Display: brightness, contrast, gamma, saturation", "⇧C", Panel::Display))
        .children(panel_button("t-notes", &ic::BULLET_LIST, "Findings: marked points, regions and measurements", "N", Panel::Annotations))
        .children(panel_button("t-info", &ic::INFO, "Slide info, label and macro", "I", Panel::Info))
        .children(panel_button("t-ask", &ic::COMMENT, "Ask about this case", "/", Panel::Ask))
        .child(IconButton::new(&ic::DOWNLOAD).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).help("Export view as PNG").shortcut("E").on_press(|s: &mut App, tx: &mut Tx| crate::export::export_dialog(s, tx)).build(k).key("t-export"));
    row().key("toolbar").w_full().h(TOOLBAR_H).px(6.0).items_center().gap(12.0).child(leading).child(centre).child(trailing)
}

/// The marker colours new findings take; the picked one ringed.
pub fn swatches(s: &App, k: &Kit) -> El {
    row().key("swatches").role("radiogroup").label("Marker colour").items_center().gap(4.0).children(PALETTE.iter().enumerate().map(|(i, (name, rgb))| {
        let on = s.ink == i;
        el().key(format!("ink-{name}"))
            .role("radio")
            .label(name.to_string())
            .size(20.0, 20.0)
            .radius(10.0)
            .center()
            .border(1.5, if on { k.c.text_base } else { rune::Color::TRANSPARENT })
            .help(format!("{} marker  K", capitalise(name)))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.ink = i;
                tx.instant();
            })
            .child(el().size(12.0, 12.0).radius(6.0).fill(rune::Color::srgb(*rgb)))
    }))
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The case the rail lists: the focused slide's, when it has other slides to choose. A slide
/// opened outside the library has no case, and a one-slide case would only repeat the title.
fn rail_case(s: &App) -> Option<&wsi_library::Case> {
    let focused = &s.tab()?.focused().path;
    s.locate(focused).and_then(|(ci, _)| s.library.as_ref()?.cases.get(ci)).filter(|case| case.slides.len() > 1)
}

/// The case's slides, H&E first: a press shows one in the focused pane, ⌥-press adds it as a
/// compare pane. None when [`rail_case`] has no case.
fn rail(s: &App, k: &Kit) -> Option<El> {
    let c = &k.c;
    let t = s.tab().expect("a viewer tab");
    let shown: Vec<&std::path::Path> = t.panes.iter().map(|p| p.path.as_path()).collect();
    let focused = &t.focused().path;
    let case = rail_case(s)?;
    let items = case.slides.iter().map(|e| {
        let on = e.path == *focused;
        let other = !on && shown.contains(&e.path.as_path());
        let path = e.path.clone();
        let (tw, th) = RAIL_THUMB;
        let thumb = el().w(tw).h(th).radius(4.0).fill(theme::canvas(k.dark));
        let thumb = match s.thumbs.get(&e.path) {
            Some(Thumb::Ready(px)) => thumb.pixels_fit(px, SurfaceFit::Fit),
            Some(Thumb::Unbuilt) => {
                let f = s.build_fraction(&e.path);
                let help = super::library::preparing_help();
                thumb.child(col().w_full().h_full().center().justify_center().gap(3.0).child(theme::tnum(text(f.map_or("…".into(), |f| format!("{:.0}%", f * 100.0))).font(k.ty.small).color(c.text_faint))).children(f.map(|f| super::library::progress_bar(k, f, tw - 16.0)))).help(help)
            }
            Some(Thumb::Failed(why)) => thumb.help(why.clone()),
            _ => thumb,
        };
        let block = e.name.block.as_ref().map(|b| format!("Block {b}"));
        row()
            .key(format!("rail-{}", e.stem))
            .role("button")
            .label(e.name.label())
            .w_full()
            .padding(5.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .fill(if on { c.layer_02 } else { rune::Color::TRANSPARENT })
            .border(1.5, if on { theme::accent(k) } else if other { c.border_base } else { rune::Color::TRANSPARENT })
            .hover(c.hover)
            .help(if other { "In compare · press to show here" } else { "Show here · ⌥ to compare beside" })
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if tx.mods().alt {
                    s.add_pane_with(&path);
                } else {
                    s.swap_slide(&path);
                }
                tx.instant();
            })
            .child(thumb)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(e.name.label()).font(if on { k.ty.small_medium } else { k.ty.small }).color(if on { c.text_base } else { c.text_muted }).truncate())
                    .children(block.map(|b| text(b).font(k.ty.small).color(c.text_faint).truncate())),
            )
    });
    Some(
        col()
            .key("rail")
            .w(RAIL_W)
            .h_full()
            .px(INSET)
            .child(row().h(TOOLBAR_H).px(6.0).items_center().child(text(case.name.clone()).font(k.ty.small_medium).color(c.text_faint).truncate()))
            .child(col().key("rail-list").w_full().grow(1.0).min_h(0.0).gap(2.0).scroll(ScrollSpec::default()).children(items)),
    )
}

fn pane(s: &App, k: &Kit, dark: bool, i: usize, p: &Pane, seat: Seat) -> El {
    let panning = p.drag.is_some();
    let cursor = match s.tool {
        Tool::Ruler | Tool::Count | Tool::Mark | Tool::Box => Cursor::Default,
        Tool::Pan if panning => Cursor::Grabbing,
        Tool::Pan => Cursor::Grab,
    };
    let mut body = el()
        .key(format!("pane-{}", p.id))
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .clip_soft(0.0)
        .radius(PANE_RADIUS)
        .clip_rounded(PANE_RADIUS)
        .fill(theme::canvas(dark))
        .cursor(cursor)
        .on_layout_tx(move |s: &mut App, r: [f32; 4], tx: &mut Tx| layout(s, i, r, tx))
        .on_wheel(move |s: &mut App, e: WheelEvent, tx: &mut Tx| wheel(s, i, e, tx))
        .on_magnify(move |s: &mut App, e: MagnifyEvent, tx: &mut Tx| magnify(s, i, e, tx))
        .pointer_buttons([PointerButton::Primary, PointerButton::Middle])
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| drag(s, i, d, tx));
    if let Some(e) = &p.error {
        return body.child(super::empty(k, &format!("Can't open this slide: {e}"), None));
    }
    // The world: tiles in slide points times `ws`, moved and scaled by the live transform. Tiles
    // aren't snapped to device pixels one by one (a zoom would shift them against each other);
    // the world is, as one, where that keeps it crisp (`Pane::sync_live`).
    let world = el().key(format!("world-{}", p.id)).absolute(0.0, 0.0).origin(0.0, 0.0).size(1.0, 1.0).pixel_snap(false).live_offset(&p.offset).live_scale(&p.scale).children(tiles(s, p)).children(overlays::cell_outlines(p));
    body = body.child(world);
    if archive::FINDINGS {
        body = body.children(overlays::annotations(k, p, s.annotations.cached(&p.path)));
    }
    body = body.children(overlays::sketch(s, k, p));
    body = body.children(overlays::cells(k, p));
    body = body.children(overlays::ruler(k, p));
    body = body.children(overlays::pane_chips(s, k, i, p, seat));
    if s.show_minimap {
        body = body.children(overlays::minimap(s, k, i, p));
    }
    body = body.children(overlays::building(s, k, p));
    if s.show_debug && seat.controls() {
        body = body.child(overlays::debug(s, k, p));
    }
    // In compare, the focused pane is ringed (as QuPath's active viewer): keys and tools act on it.
    if seat.many && seat.focused {
        body = body.child(el().key("focus-ring").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(PANE_RADIUS).border(2.0, theme::accent(k)).inert());
    }
    body
}

/// The pane's tiles, coarse level first. A tile's edge at a fraction of a device pixel is drawn
/// part transparent, so where two tiles meet the canvas would show through as a hairline grid.
/// Under each level lies a copy of its tiles moved one device pixel right and down: a seam shows
/// the neighbouring tissue instead.
fn tiles(s: &App, p: &Pane) -> Vec<El> {
    let ws = p.ws;
    let nudge = p.device_px(s.scale);
    let mut out = Vec::with_capacity(p.plan.draw.len() * 2);
    for level in p.plan.draw.chunk_by(|a, b| a.key.coord.level == b.key.coord.level) {
        for (name, by) in [("u", nudge), ("t", 0.0)] {
            out.extend(level.iter().filter_map(|d| {
                let t = s.textures.get(&d.key)?;
                let [x, y, w, h] = d.rect;
                let c = d.key.coord;
                Some(el().key(format!("{name}{}-{}-{}-{}", d.key.slide, c.level, c.col, c.row)).absolute((x * ws + by) as f32, (y * ws + by) as f32).size((w * ws) as f32, (h * ws) as f32).pixels(&t.pixels))
            }));
        }
    }
    out
}

// ---- Handlers ----------------------------------------------------------------------------------

fn pane_mut(s: &mut App, i: usize) -> Option<&mut Pane> {
    s.tab_mut()?.panes.get_mut(i)
}

/// After a camera change: the live transform moves; the view rebuilds only if the tiles drawn
/// (or the overlays' figures) changed.
fn moved(s: &mut App, tx: &mut Tx, figures_changed: bool) {
    // A measurement or a count is drawn in view points: it follows the image by rebuilding.
    let figures_changed = figures_changed || s.tab().is_some_and(|t| t.panes.iter().any(|p| p.ruler.is_some() || p.cells.is_some() || p.sketch.is_some() || !s.annotations.cached(&p.path).is_empty()));
    let changed = s.refresh();
    if changed || figures_changed {
        tx.instant();
    } else {
        tx.live_only();
    }
}

fn layout(s: &mut App, i: usize, r: [f32; 4], tx: &mut Tx) {
    let Some(p) = pane_mut(s, i) else { return };
    let (at, size) = ([r[0] as f64, r[1] as f64], [r[2] as f64, r[3] as f64]);
    let moved = at != p.at;
    p.at = at;
    if !moved && (size[0] - p.view[0]).abs() < 0.5 && (size[1] - p.view[1]).abs() < 0.5 {
        tx.live_only();
        return;
    }
    p.view = size;
    s.refresh();
    tx.instant();
}

fn wheel(s: &mut App, i: usize, e: WheelEvent, tx: &mut Tx) -> bool {
    stop_flings(s);
    s.layer.input();
    // A mouse wheel (and ⌘ or ctrl with a trackpad) zooms about the pointer; a trackpad's two
    // fingers pan, momentum included.
    let zooms = !e.precise || e.notch || e.mods.cmd || e.mods.ctrl;
    if zooms {
        let factor = (e.dy as f64 * 0.005).exp();
        s.zoom(i, factor, [e.x as f64, e.y as f64], e.mods.alt);
        moved(s, tx, true);
    } else {
        s.pan(i, [e.dx as f64, e.dy as f64], e.mods.alt);
        moved(s, tx, false);
    }
    true
}

fn magnify(s: &mut App, i: usize, e: MagnifyEvent, tx: &mut Tx) -> bool {
    stop_flings(s);
    s.layer.input();
    if e.phase == GesturePhase::Ended && e.delta == 0.0 {
        return true;
    }
    s.zoom(i, 1.0 + e.delta as f64, [e.x as f64, e.y as f64], false);
    moved(s, tx, true);
    true
}

fn stop_flings(s: &mut App) {
    if let Some(t) = s.tab_mut() {
        for p in &mut t.panes {
            p.fling = None;
        }
    }
}

fn drag(s: &mut App, i: usize, d: &mut Drag, tx: &mut Tx) {
    let now = tx.clock();
    let button = tx.button();
    let alone = tx.mods().alt;
    let primary = button == PointerButton::Primary;
    let ruler = s.tool == Tool::Ruler && primary;
    let tool = s.tool;
    let boxing = matches!(tool, Tool::Box | Tool::Count) && primary;
    let ink = PALETTE[s.ink.min(PALETTE.len() - 1)].0;
    match d.phase {
        Phase::Down => {
            stop_flings(s);
            s.layer.input();
            let focus_changed = s.tab().is_some_and(|t| t.focus != i);
            if let Some(t) = s.tab_mut() {
                t.focus = i;
            }
            if focus_changed {
                let path = s.tab().map(|t| t.focused().path.clone());
                if let Some(at) = path.and_then(|p| s.locate(&p)) {
                    s.sel = at;
                }
                s.want_associated();
            }
            if d.clicks >= 2 && button == PointerButton::Primary {
                // Double click: twice the magnification about the point (⇧ halves it).
                let factor = if tx.mods().shift { 0.5 } else { 2.0 };
                s.zoom(i, factor, [d.x as f64, d.y as f64], alone);
                moved(s, tx, true);
                return;
            }
            if s.tool == Tool::Mark && primary {
                let Some(p) = s.tab().and_then(|t| t.panes.get(i)) else { return };
                if let Some(c) = p.camera {
                    let at = c.screen_to_slide(p.view, [d.x as f64, d.y as f64]);
                    let path = p.path.clone();
                    match s.annotations.add(&path, crate::annotations::Kind::Point, vec![at], String::new(), ink) {
                        Ok(a) => s.finding_added(&path, &a),
                        Err(e) => s.notify(format!("Couldn't save the finding: {e}")),
                    }
                }
                tx.instant();
                return;
            }
            let Some(p) = pane_mut(s, i) else { return };
            if ruler || boxing {
                if let Some(c) = p.camera {
                    let a = c.screen_to_slide(p.view, [d.x as f64, d.y as f64]);
                    if ruler {
                        p.ruler = Some([a, a]);
                    } else {
                        p.sketch = Some([a, a]);
                    }
                }
            } else {
                let mut track = DragTrack { last: [d.x, d.y], samples: Vec::new() };
                track.sample(now, d.x, d.y);
                p.drag = Some(track);
            }
            tx.instant();
        }
        Phase::Move => {
            let Some(p) = pane_mut(s, i) else { return };
            if (ruler || boxing) && p.drag.is_none() {
                let line = if ruler { &mut p.ruler } else { &mut p.sketch };
                if let (Some(c), Some(r)) = (p.camera, line) {
                    r[1] = c.screen_to_slide(p.view, [d.x as f64, d.y as f64]);
                }
                tx.instant();
                return;
            }
            let Some(track) = &mut p.drag else { return };
            let delta = [(d.x - track.last[0]) as f64, (d.y - track.last[1]) as f64];
            track.last = [d.x, d.y];
            track.sample(now, d.x, d.y);
            s.pan(i, delta, alone);
            moved(s, tx, false);
        }
        Phase::Up => {
            let Some(p) = pane_mut(s, i) else { return };
            if let Some([a, b]) = p.sketch.take() {
                // A box big enough to mean one (a few screen points each way) counts.
                let zoom = p.camera.map_or(1.0, |c| c.zoom);
                let drawn = (a[0] - b[0]).abs() * zoom > 4.0 && (a[1] - b[1]).abs() * zoom > 4.0;
                if drawn && tool == Tool::Count {
                    crate::cells::start(s, i, a, b, None);
                } else if drawn && tool == Tool::Box {
                    let path = p.path.clone();
                    match s.annotations.add(&path, crate::annotations::Kind::Rect, vec![a, b], String::new(), ink) {
                        Ok(a) => s.finding_added(&path, &a),
                        Err(e) => s.notify(format!("Couldn't save the region: {e}")),
                    }
                }
                tx.instant();
                return;
            }
            if let Some(track) = p.drag.take() {
                // A flick keeps going, slowing down.
                if let Some(v) = track.velocity(now).filter(|v| (v[0] * v[0] + v[1] * v[1]).sqrt() > FLING_START) {
                    p.fling = Some(v);
                    s.frames.2 = now;
                    tx.wake_at(now);
                }
            }
            tx.instant();
        }
    }
}
