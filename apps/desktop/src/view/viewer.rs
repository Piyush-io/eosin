//! A viewer tab: the case's slides down the side, one to four panes with the tool bar over them,
//! and the panel. Each pane draws its tiles in a world the live transform moves (`pane.rs`), so
//! pans and flings never rebuild the view; a rebuild happens when the tiles drawn change.

use super::{Columns, overlays, panel, rail, toolbar};
use crate::annotations::PALETTE;
use crate::app::{App, Panel, Thumb, Tool};
use crate::icons;
use crate::keymap::Command;
use crate::pane::{DragTrack, FLING_START, Pane};
use crate::theme::{self, INSET, PANE_GAP, PANE_RADIUS, PANEL_W, RAIL_ROW_H, RAIL_THUMB, RAIL_W};
use rune::{ChromeInsets, Cursor, Drag, El, GesturePhase, MagnifyEvent, Phase, PointerButton, Tx, WheelEvent, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};
use std::path::{Path, PathBuf};
use wsi_control::archive;

pub fn columns(s: &App, k: &Kit, dark: bool, insets: ChromeInsets, window_w: f32) -> Columns {
    let t = s.tab().expect("a viewer tab is in front");
    // In a window too narrow for both side columns the panel, asked for last, has the room.
    let crowded = s.panel.is_some() && window_w < RAIL_W + VIEW_MIN_W + PANEL_W + 2.0 * INSET;
    let listed = s.has_list();
    let railed = listed && s.show_rail && !crowded;
    // Without the column the top row has what it holds.
    let leading = match railed {
        true => Vec::new(),
        false => (listed && !crowded).then(|| rail::toggle(s, k)).into_iter().chain([rail::to_library(s, k)]).collect(),
    };
    let many = t.panes.len() > 1;
    // The panes' span across the window, as last laid out: the bar is centred on it.
    let (first, last) = (&t.panes[0], &t.panes[t.panes.len() - 1]);
    let span = [first.at[0] as f32, (last.at[0] + last.view[0]) as f32];
    let room = span[1] - span[0];
    let bar_w = toolbar::width(s, t, room);
    // The magnifications are on the bar while they act on every pane, and it has room for them.
    let alone = !toolbar::has_steps(s, t, room);
    let steps = |i: usize| alone && (!t.linked || i == t.focus);
    let bar_at = (span[0] + span[1] - bar_w) * 0.5;
    let under = [bar_at, bar_at + bar_w];
    let raised = t.panes.iter().enumerate().any(|(i, p)| overlays::behind_bar(p, steps(i), under));
    let panes = row()
        .key(format!("panes-{}", t.id))
        .w_full()
        .h_full()
        .gap(PANE_GAP)
        .children(t.panes.iter().enumerate().map(|(i, p)| pane(s, k, dark, i, p, Seat { focused: i == t.focus, many, linked: t.linked, steps: steps(i), bar: under, raised })));
    let main = el()
        .key("viewer")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(INSET)
        .pb(INSET)
        .child(el().key("viewer-stage").w_full().h_full().child(panes).children(toolbar::bar(s, k, room)));
    Columns {
        rail: railed.then(|| slides(s, k)),
        leading,
        actions: actions(s, k),
        main,
        panel: s.panel.map(|which| panel::panel(s, k, t.focused(), which, insets.trailing)),
    }
}

/// The least width left to the slide between the two side columns.
const VIEW_MIN_W: f32 = 300.0;

/// Where a pane sits in its tab: what its overlays show depends on it.
#[derive(Clone, Copy)]
pub struct Seat {
    pub focused: bool,
    /// More than one pane.
    pub many: bool,
    pub linked: bool,
    /// The pane has the magnifications itself.
    pub steps: bool,
    /// The tool bar's left and right edges, across the window.
    pub bar: [f32; 2],
    /// The tab's readouts stand over the bar's line, all at one height: one of them has to.
    pub raised: bool,
}

/// The top row's buttons: what to show beside the slide and do with it. An open panel has its
/// own tabs, so the buttons that open one go while it is.
fn actions(s: &App, k: &Kit) -> Vec<El> {
    let t = s.tab().expect("a viewer tab");
    let linked = if t.linked { "Linked: panes move together (⌥-drag nudges one)" } else { "Unlinked: panes move alone" };
    let mut out = vec![action(s, k, "t-split", &icons::COMPARE, "Compare: add the case's next slide (⌥-click a slide in the list for that one)", Command::Compare, false, |s, _| s.add_pane())];
    if t.panes.len() > 1 {
        out.push(action(s, k, "t-link", &icons::LINK, linked, Command::Link, t.linked, |s, _| s.toggle_link()));
    }
    out.push(action(s, k, "t-mini", &icons::MINIMAP, "Minimap", Command::Minimap, s.prefs.get().minimap, |s, _| s.choose(|p| p.minimap = !p.minimap)));
    out.push(action(s, k, "t-export", &icons::EXPORT, "Export view as PNG", Command::Export, false, crate::export::export_dialog));
    if s.panel.is_none() {
        out.extend(Panel::shown().into_iter().map(|which| {
            let (glyph, help) = panel_look(which);
            action(s, k, &format!("t-{}", which.title()), glyph, help, which.command(), false, move |s, _| s.open_panel(which))
        }));
    }
    out
}

fn panel_look(which: Panel) -> (&'static rune::Icon, &'static str) {
    match which {
        Panel::Info => (&icons::INFO, "Slide info, label and macro"),
        Panel::Display => (&icons::DISPLAY, "Display: brightness, contrast, gamma, saturation"),
        Panel::Annotations => (&icons::FINDINGS, "Findings: marked points, regions and measurements"),
        Panel::Ask => (&icons::ASK, "Ask about this case"),
    }
}

#[allow(clippy::too_many_arguments)]
fn action(s: &App, k: &Kit, key: &str, glyph: &'static rune::Icon, help: &str, command: Command, on: bool, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .help(s.keymap.tip(help, command))
        .pressed(on)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            f(s, tx);
            s.refresh();
            tx.instant();
        })
        .build(k)
        .key(key.to_string())
}

/// The focused slide's case in the library; a slide opened by itself has none.
fn case_shown(s: &App) -> Option<&wsi_library::Case> {
    let (case, _) = s.locate(&s.tab()?.focused().path)?;
    s.library.as_ref()?.cases.get(case)
}

/// The case's slides, H&E first (or the tab's own, outside a library): a press shows one in the
/// focused pane, ⌥-press adds it as a compare pane.
fn slides(s: &App, k: &Kit) -> El {
    let t = s.tab().expect("a viewer tab");
    let case = case_shown(s);
    let several = s.library.as_ref().is_some_and(|l| l.cases.len() > 1);
    let head = rail::Head {
        title: case.map_or_else(|| "Slides".into(), |c| c.name.clone()),
        menu: (case.is_some() && several && rune::popup_menu_supported()).then_some(rail::Menu { key: CASE_MENU, help: "Show another case", open: case_menu }),
    };
    let rows: Vec<El> = match case {
        Some(c) => c.slides.iter().map(|e| slide_row(s, k, &e.path, e.name.label(), e.name.block.clone())).collect(),
        None => t.panes.iter().map(|p| slide_row(s, k, &p.path, p.path.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), None)).collect(),
    };
    rail::column(s, k, head, rows)
}

const CASE_MENU: &str = "case-menu";

/// The library's cases; picking one shows its first slide.
fn case_menu(s: &mut App, tx: &mut Tx) {
    let Some(lib) = &s.library else { return };
    let now = case_shown(s).and_then(|c| lib.cases.iter().position(|x| std::ptr::eq(x, c))).unwrap_or_default();
    let names: Vec<(String, String)> = lib.cases.iter().enumerate().map(|(i, c)| (i.to_string(), c.name.clone())).collect();
    tx.popup_menu(rune::PopupMenu::picker(names, &now.to_string()), CASE_MENU, |s: &mut App, picked, tx| {
        let first: Option<PathBuf> = picked.and_then(|i| s.entry((i.parse().ok()?, 0))).map(|e| e.path.clone());
        if let Some(path) = first {
            s.swap_slide(&path);
            tx.instant();
        }
    });
}

fn slide_row(s: &App, k: &Kit, path: &Path, name: String, block: Option<String>) -> El {
    let c = &k.c;
    let t = s.tab().expect("a viewer tab");
    let on = t.focused().path == path;
    let compared = !on && t.panes.iter().any(|p| p.path == path);
    let go = path.to_path_buf();
    let row = rail::entry(k, on)
        .key(format!("rail-{}", path.display()))
        .label(block.iter().fold(name.clone(), |n, b| format!("{n}, block {b}")))
        .h(RAIL_ROW_H)
        .padding((RAIL_ROW_H - RAIL_THUMB) * 0.5)
        .pr(10.0)
        .gap(10.0)
        .help(if compared { "In compare · press to show here" } else { "Show here · ⌥ to compare beside" })
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if tx.mods().alt {
                s.add_pane_with(&go);
            } else {
                s.swap_slide(&go);
            }
            tx.instant();
        })
        .child(slide_thumb(s, k, path))
        .child(text(name).font(k.ty.ui).color(if on { c.text_base } else { c.text_muted }).truncate().grow(1.0).min_w(0.0))
        .children(block.map(|b| text(b).font(k.ty.small).color(c.text_faint)));
    if compared { row.fill(c.layer_01) } else { row }
}

fn slide_thumb(s: &App, k: &Kit, path: &Path) -> El {
    let thumb = el().size(RAIL_THUMB, RAIL_THUMB).radius(6.0).clip_rounded(6.0).fill(theme::canvas(k.dark));
    match s.thumbs.get(path) {
        Some(Thumb::Ready { tile, .. }) => thumb.pixels(tile),
        Some(Thumb::Unbuilt) => {
            let f = s.build_fraction(path);
            let line = f.map_or("…".into(), |f| format!("{:.0}%", f * 100.0));
            thumb.help(super::library::preparing_help()).child(
                col()
                    .w_full()
                    .h_full()
                    .center()
                    .justify_center()
                    .gap(3.0)
                    .child(theme::tnum(text(line).font(k.ty.small).color(k.c.text_faint)))
                    .children(f.map(|f| super::library::progress_bar(k, f, RAIL_THUMB - 12.0))),
            )
        }
        Some(Thumb::Failed(why)) => thumb.help(why.clone()),
        _ => thumb,
    }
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
    if s.prefs.get().minimap {
        body = body.children(overlays::minimap(s, k, i, p));
    }
    body = body.children(overlays::building(s, k, p));
    if s.show_debug && (seat.focused || !seat.linked) {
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
