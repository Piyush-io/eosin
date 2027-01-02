//! The one bar over the slide's foot: what a drag does, and the magnifications. It acts on the
//! focused pane (and the panes linked with it).

use crate::annotations::PALETTE;
use crate::app::{App, MAG_KEYS, Tool, ViewerTab};
use crate::icons;
use crate::keymap::Command;
use crate::pane::{Pane, format_mag};
use crate::theme::{self, BAR_H, EDGE, ROW_RADIUS};
use rune::{Color, El, Tx, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

const PAD: f32 = 4.0;
const GAP: f32 = 2.0;
/// Between the bar's groups.
const GROUP_GAP: f32 = 12.0;
const BUTTON: f32 = BAR_H - 2.0 * PAD;
const STEP_W: f32 = 38.0;
const INK: f32 = 20.0;

/// The bar, centred over a view `room` points wide.
pub fn bar(s: &App, k: &Kit, room: f32) -> Option<El> {
    let t = s.tab()?;
    let p = t.focused();
    let steps = if has_steps(s, t, room) { steps(p) } else { Vec::new() };
    let bar = row()
        .key("tool-bar")
        .role("toolbar")
        .label("Tools")
        .h(BAR_H)
        .px(PAD)
        .gap(GROUP_GAP)
        .items_center()
        // A press between the buttons stays on the bar, not on the slide under it.
        .no_window_drag()
        .cursor(rune::Cursor::Default)
        .child(row().key("tools").gap(GAP).children(Tool::shown().into_iter().map(|t| tool(s, k, t))))
        .children(s.tool.annotates().then(|| swatches(s, k)))
        .children((!steps.is_empty()).then(|| row().key("steps").gap(GAP).children(steps.into_iter().map(|step| step_button(s, k, t.focus, p, step)))));
    Some(row().key("tool-bar-row").pin(Some(0.0), None, Some(0.0), Some(EDGE)).justify_center().child(theme::float(k, BAR_H * 0.3, bar)))
}

/// The bar's width over a view `room` points wide.
pub fn width(s: &App, t: &ViewerTab, room: f32) -> f32 {
    bar_width(s, if has_steps(s, t, room) { steps(t.focused()).len() } else { 0 })
}

/// Whether the bar has the magnifications: not for panes that zoom each on its own, nor where
/// the view is too narrow. The panes have them then ([`strip`]).
pub fn has_steps(s: &App, t: &ViewerTab, room: f32) -> bool {
    (t.linked || t.panes.len() == 1) && bar_width(s, steps(t.focused()).len()) + 2.0 * EDGE <= room
}

/// A pane's own magnifications, or none where it is too narrow for them: their keys still reach
/// them.
pub fn strip(s: &App, k: &Kit, i: usize, p: &Pane) -> Option<El> {
    strip_width(p)?;
    let steps = row().key("steps").gap(GAP).children(steps(p).into_iter().map(|step| step_button(s, k, i, p, step)));
    Some(theme::float(k, BAR_H * 0.3, el().padding(PAD).no_window_drag().cursor(rune::Cursor::Default).child(steps)))
}

pub fn strip_width(p: &Pane) -> Option<f32> {
    let w = 2.0 * PAD + run(steps(p).len(), STEP_W);
    (w + 2.0 * EDGE <= p.view[0] as f32).then_some(w)
}

/// The width of `n` buttons of width `w`, side by side.
fn run(n: usize, w: f32) -> f32 {
    n as f32 * w + n.saturating_sub(1) as f32 * GAP
}

fn bar_width(s: &App, steps: usize) -> f32 {
    let mut w = 2.0 * PAD + run(Tool::shown().len(), BUTTON);
    if s.tool.annotates() {
        w += GROUP_GAP + run(PALETTE.len(), INK);
    }
    if steps > 0 {
        w += GROUP_GAP + run(steps, STEP_W);
    }
    w
}

/// A tool's name, icon and command; panning has Esc.
fn tool_look(t: Tool) -> (&'static str, &'static rune::Icon, Option<Command>) {
    match t {
        Tool::Pan => ("Pan", &icons::PAN, None),
        Tool::Ruler => ("Measure", &icons::MEASURE, Some(Command::Measure)),
        Tool::Count => ("Count cells", &icons::CELLS, Some(Command::CountCells)),
        Tool::Mark => ("Mark a finding", &icons::MARK, Some(Command::MarkFinding)),
        Tool::Box => ("Outline a region", &icons::OUTLINE, Some(Command::OutlineRegion)),
    }
}

fn tool(s: &App, k: &Kit, t: Tool) -> El {
    let (name, glyph, command) = tool_look(t);
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .help(command.map_or_else(|| format!("{name}  Esc"), |c| s.keymap.tip(name, c)))
        .pressed(s.tool == t)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.tool = t;
            tx.instant();
        })
        .build(k)
        .key(format!("tool-{name}"))
}

/// The marker colours new findings take; the picked one ringed.
pub fn swatches(s: &App, k: &Kit) -> El {
    row().key("swatches").role("radiogroup").label("Marker colour").items_center().gap(GAP).children(PALETTE.iter().enumerate().map(|(i, (name, rgb))| {
        let on = s.ink == i;
        el().key(format!("ink-{name}"))
            .role("radio")
            .label(name.to_string())
            .size(INK, INK)
            .radius(INK * 0.5)
            .center()
            .border(1.5, if on { k.c.text_base } else { Color::TRANSPARENT })
            .help(s.keymap.tip(&format!("{} marker", super::capitalise(name)), Command::NextInk))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.ink = i;
                tx.instant();
            })
            .child(el().size(12.0, 12.0).radius(6.0).fill(Color::srgb(*rgb)))
    }))
}

/// A magnification to go to (`None` fits the slide) and its command.
struct Step {
    label: String,
    mag: Option<f64>,
    command: Command,
}

/// Fit and the objective steps a pathologist moves between, on keys of their own. Steps beyond the
/// scan's objective are left out; with no objective, only Fit.
fn steps(p: &Pane) -> Vec<Step> {
    let objective = p.objective();
    let reached = |m: f64| objective.is_some_and(|o| m <= o * 1.001);
    std::iter::once(Step { label: "Fit".into(), mag: None, command: Command::Fit })
        .chain(MAG_KEYS.iter().enumerate().filter(|(_, m)| reached(**m)).map(|(n, m)| Step { label: format_mag(*m).trim_end_matches('x').into(), mag: Some(*m), command: Command::Magnify(n) }))
        .collect()
}

fn step_button(s: &App, k: &Kit, i: usize, p: &Pane, step: Step) -> El {
    let Step { label, mag, command } = step;
    let fitted = p.whole_slide_visible();
    let on = match mag {
        None => fitted,
        Some(m) => !fitted && p.magnification(s.scale).is_some_and(|n| (n - m).abs() / m < 0.03),
    };
    let help = mag.map_or_else(|| "Fit the whole slide".to_string(), format_mag);
    el().key(format!("step-{label}"))
        .role("button")
        .label(help.clone())
        .size(STEP_W, BUTTON)
        .radius(ROW_RADIUS)
        .center()
        .fill(if on { k.c.pressed } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .help(s.keymap.tip(&help, command))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(t) = s.tab_mut() {
                t.focus = i;
            }
            match mag {
                Some(m) => s.magnify_to(m),
                None => s.fit(),
            }
            s.refresh();
            tx.instant();
        })
        .child(theme::tnum(text(label).font(k.ty.ui).color(if on { k.c.text_base } else { k.c.text_muted })))
}
