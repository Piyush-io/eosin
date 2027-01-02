//! The panel to the right of a viewer, about the focused slide: its facts (Info), how it's shown
//! (Display: brightness, contrast, gamma, saturation), its findings (marked points, regions and
//! measurements) with the observations (Findings), and questions about the case (Ask).

use super::toolbar::swatches;
use super::{ask, info};
use crate::annotations::{Annotation, Kind};
use crate::app::{App, Panel};
use crate::icons;
use crate::observations::Observation;
use crate::pane::{Pane, format_mag, format_um, format_um2};
use crate::theme::{self, INSET, PANEL_W, TOPBAR_H};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Slider, TextInput};
use rune_theme_opencode::icons as ic;
use wsi_render::Adjust;

/// The panel's side padding: its tabs' fill and its words each keep to one line down the side.
const PAD: f32 = 16.0;
/// What the panel's content may be wide.
pub(super) const CONTENT_W: f32 = PANEL_W - 2.0 * PAD;

/// The panel; its top row keeps `trailing` points at its end for the window's own buttons (on
/// Windows).
pub fn panel(s: &App, k: &Kit, p: &Pane, which: Panel, trailing: f32) -> El {
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .help(s.keymap.tip("Close", which.command()))
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.panel = None;
            tx.instant();
        })
        .build(k)
        .key("panel-close");
    let tabs = row().key("panel-tabs").role("tablist").label("Panel").gap(2.0).children(Panel::shown().into_iter().map(|x| tab(s, k, x, x == which)));
    let content = match which {
        Panel::Info => info::body(s, k, p),
        Panel::Display => display(s, k, p),
        Panel::Annotations => annotations(s, k, p),
        Panel::Ask => ask::body(s, k),
    };
    // What stays put under the scrolling content.
    let footer = (which == Panel::Ask).then(|| ask::footer(s, k));
    col()
        .key("side-panel")
        .w(PANEL_W)
        .h_full()
        .child(row().key("panel-top").w_full().h(TOPBAR_H).pl(PAD - TAB_PAD).pr(INSET + trailing).items_center().window_drag().child(tabs).child(el().grow(1.0)).child(close))
        .child(col().key(format!("panel-{}", which.title())).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(col().w_full().px(PAD).pt(4.0).pb(PAD).child(content)))
        .children(footer)
}

const TAB_PAD: f32 = 10.0;

fn tab(s: &App, k: &Kit, which: Panel, on: bool) -> El {
    row()
        .key(format!("panel-tab-{}", which.title()))
        .role("tab")
        .label(which.title())
        .h(28.0)
        .px(TAB_PAD)
        .items_center()
        .radius(7.0)
        .fill(if on { k.c.layer_02 } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .help(s.keymap.tip(which.title(), which.command()))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.open_panel(which);
            tx.instant();
        })
        .child(text(which.title()).font(k.ty.ui).color(if on { k.c.text_base } else { k.c.text_muted }))
}

pub(super) fn heading(k: &Kit, s: impl Into<String>) -> El {
    text(s.into()).font(k.ty.small_medium).color(k.c.text_faint)
}

// ---- Display -----------------------------------------------------------------------------------

/// One control: its name and value above, the slider under them.
struct Control {
    key: &'static str,
    name: &'static str,
    range: (f32, f32),
    get: fn(&Adjust) -> f32,
    set: fn(&mut Adjust, f32),
    show: fn(f32) -> String,
}

const CONTROLS: [Control; 4] = [
    Control { key: "brightness", name: "Brightness", range: Adjust::BRIGHTNESS, get: |a| a.brightness, set: |a, v| a.brightness = v, show: |v| format!("{:+.0}", v * 100.0) },
    Control { key: "contrast", name: "Contrast", range: Adjust::CONTRAST, get: |a| a.contrast, set: |a, v| a.contrast = v, show: |v| format!("{:.0}%", v * 100.0) },
    Control { key: "gamma", name: "Gamma", range: Adjust::GAMMA, get: |a| a.gamma, set: |a, v| a.gamma = v, show: |v| format!("{v:.2}") },
    Control { key: "saturation", name: "Saturation", range: Adjust::SATURATION, get: |a| a.saturation, set: |a, v| a.saturation = v, show: |v| format!("{:.0}%", v * 100.0) },
];

fn display(s: &App, k: &Kit, p: &Pane) -> El {
    let c = &k.c;
    let now = s.adjustment(&p.path);
    let rows = CONTROLS.iter().map(|ctl| {
        let value = (ctl.get)(&now);
        let path = p.path.clone();
        let set = ctl.set;
        col()
            .w_full()
            .gap(4.0)
            .child(row().w_full().items_center().child(text(ctl.name).font(k.ty.ui).color(c.text_muted)).child(el().grow(1.0)).child(theme::tnum(text((ctl.show)(value)).font(k.ty.ui).color(c.text_base))))
            .child(
                Slider::new(format!("adjust-{}", ctl.key), value)
                    .range(ctl.range.0..=ctl.range.1)
                    .label(ctl.name)
                    // The name and value are drawn in the row above, with the value at its end.
                    .hide_label()
                    .value_text((ctl.show)(value))
                    .control_size(ControlSize::Small)
                    .fill()
                    .on_change_tx(move |s: &mut App, v: f32, _done: bool, tx: &mut Tx| {
                        let mut a = s.adjustment(&path);
                        set(&mut a, v);
                        s.set_adjustment(&path, a);
                        s.refresh();
                        tx.instant();
                    })
                    .build(k),
            )
    });
    let path = p.path.clone();
    let reset = Button::new("Reset")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .disabled(now.is_none())
        .help("Show the slide as scanned")
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.set_adjustment(&path, Adjust::NONE);
            s.refresh();
            tx.instant();
        })
        .build(k)
        .key("adjust-reset");
    let path = p.path.clone();
    let to_case = Button::new("Apply to case")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.case_of(&p.path).len() < 2)
        .help("Use these settings on every slide of the case")
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.set_case_adjustment(&path, now);
            s.refresh();
            tx.instant();
        })
        .build(k)
        .key("adjust-case");
    col()
        .w_full()
        .gap(16.0)
        .children(rows)
        .child(row().w_full().gap(8.0).child(reset).child(to_case))
}

// ---- Findings ----------------------------------------------------------------------------------

fn annotations(s: &App, k: &Kit, p: &Pane) -> El {
    let c = &k.c;
    let list = s.annotations.cached(&p.path);
    let colour = col().w_full().gap(8.0).child(heading(k, "Marker colour")).child(swatches(s, k));
    let body: El = if list.is_empty() {
        text("No findings on this slide yet. Press A to mark a finding, B to outline a region or R to measure. Findings are kept with the slide on this Mac.").font(k.ty.small).color(c.text_faint).wrap()
    } else {
        col().w_full().gap(2.0).children(list.iter().map(|a| annotation_row(k, p, a)))
    };
    col()
        .w_full()
        .gap(18.0)
        .child(colour)
        .child(col().w_full().gap(8.0).child(heading(k, format!("Findings · {}", list.len()))).child(body))
        .child(observations(s, k, p))
}

// ---- Observations ------------------------------------------------------------------------------

/// What the pathologist noted while reading, each at the view it was noted at.
fn observations(s: &App, k: &Kit, p: &Pane) -> El {
    let c = &k.c;
    let list = s.observations.cached(&p.path);
    let recording = s.voice.state == crate::voice::State::Recording(crate::voice::Purpose::Observe);
    let input = TextInput::new(&s.note_draft)
        .label("Observation at this view")
        .placeholder(if recording { "Listening…" } else { "Note what you see here" })
        .width(None)
        .invalid(recording)
        .on_edit(|s: &mut App| &mut s.note_draft)
        .on_submit(|s: &mut App, tx: &mut Tx| {
            let words = s.note_draft.text.clone();
            match s.observe(&words, crate::observations::Said::Typed) {
                Ok(_) => s.note_draft.clear(),
                Err(e) => s.notify(e),
            }
            tx.instant();
        })
        .build(k)
        .key("note-input");
    let hint = match (recording, s.voice.available()) {
        (true, _) => text("Release O to save · Esc to cancel").font(k.ty.small).color(c.danger.fg),
        (false, true) => text("↩ saves it with the view · hold O to dictate").font(k.ty.small).color(c.text_faint),
        (false, false) => text("↩ saves it with the view").font(k.ty.small).color(c.text_faint),
    };
    col()
        .w_full()
        .gap(8.0)
        .child(heading(k, format!("Observations · {}", list.len())))
        .child(col().w_full().gap(4.0).child(input).child(hint))
        .children((!list.is_empty()).then(|| col().w_full().gap(2.0).children(list.iter().rev().map(|o| observation_row(k, p, o)))))
}

fn observation_row(k: &Kit, p: &Pane, o: &Observation) -> El {
    let c = &k.c;
    let (path, id, viewport) = (p.path.clone(), o.id, o.viewport);
    let mut facts = vec![format!("{id}")];
    facts.extend(o.magnification.map(format_mag));
    if o.said == crate::observations::Said::Dictated {
        facts.push("dictated".into());
    }
    let delete = IconButton::new(&ic::OUTLINE_TRASH)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .help(format!("Delete observation {id}"))
        .on_press({
            let path = path.clone();
            move |s: &mut App, tx: &mut Tx| {
                if let Err(e) = s.observations.remove(&path, Some(id)) {
                    s.notify(format!("Couldn't delete: {e}"));
                }
                tx.instant();
            }
        })
        .build(k)
        .key(format!("obs-del-{id}"));
    row()
        .key(format!("obs-{id}"))
        .role("button")
        .label(format!("Go to observation {id}"))
        .w_full()
        .min_h(32.0)
        .px(6.0)
        .py(4.0)
        .radius(6.0)
        .gap(10.0)
        .hover(c.hover)
        .help("Show the view it was noted at")
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.show_region(&path, viewport);
            tx.instant();
        })
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(o.text.clone()).font(k.ty.small).color(c.text_base).wrap()).child(theme::tnum(text(facts.join(" · ")).font(k.ty.small).color(c.text_faint))))
        .child(delete)
}

fn annotation_row(k: &Kit, p: &Pane, a: &Annotation) -> El {
    let c = &k.c;
    let kind = match a.kind {
        Kind::Point => "Finding",
        Kind::Rect => "Region",
        Kind::Line => "Measurement",
    };
    let title = if a.label.is_empty() { format!("{} {}", kind, a.id) } else { format!("{} · {}", a.id, a.label) };
    let size = measure(p, a);
    let (path, id) = (p.path.clone(), a.id);
    let centre = centre(&a.points);
    let delete = IconButton::new(&ic::OUTLINE_TRASH)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .help(format!("Delete {}", title))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Err(e) = s.annotations.remove(&path, Some(id)) {
                s.notify(format!("Couldn't delete: {e}"));
            }
            tx.instant();
        })
        .build(k)
        .key(format!("del-{id}"));
    let size_of = p.size();
    row()
        .key(format!("note-{id}"))
        .role("button")
        .label(format!("Go to {title}"))
        .w_full()
        .min_h(32.0)
        .px(6.0)
        .radius(6.0)
        .items_center()
        .gap(10.0)
        .hover(c.hover)
        .help("Show it on the slide")
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let Some(size) = size_of else { return };
            let Some(i) = s.tab().map(|t| t.focus) else { return };
            s.center_on(i, [centre[0] / size.0 as f64, centre[1] / size.1 as f64]);
            s.refresh();
            tx.instant();
        })
        .child(el().size(10.0, 10.0).radius(5.0).fill(rune::Color::srgb(a.rgb())))
        .child(col().grow(1.0).min_w(0.0).child(text(title).font(k.ty.small).color(c.text_base).truncate()).children(size.map(|m| theme::tnum(text(m).font(k.ty.small).color(c.text_faint)))))
        .child(delete)
}

fn centre(points: &[[f64; 2]]) -> [f64; 2] {
    let n = points.len().max(1) as f64;
    let sum = points.iter().fold([0.0, 0.0], |acc, q| [acc[0] + q[0], acc[1] + q[1]]);
    [sum[0] / n, sum[1] / n]
}

/// A box's size and area, or a line's length, in microns where the slide is calibrated.
fn measure(p: &Pane, a: &Annotation) -> Option<String> {
    let mpp = p.mpp();
    let len = |px: f64| mpp.map_or_else(|| format!("{px:.0} px"), |m| format_um(px * m));
    match a.kind {
        Kind::Point => None,
        Kind::Line => {
            let [q0, q1] = [a.points[0], a.points[1]];
            Some(len(((q1[0] - q0[0]).powi(2) + (q1[1] - q0[1]).powi(2)).sqrt()))
        }
        Kind::Rect => {
            let (w, h) = ((a.points[1][0] - a.points[0][0]).abs(), (a.points[1][1] - a.points[0][1]).abs());
            let area = mpp.map(|m| format!(" · {}", format_um2(w * h * m * m)));
            Some(format!("{} × {}{}", len(w), len(h), area.unwrap_or_default()))
        }
    }
}
