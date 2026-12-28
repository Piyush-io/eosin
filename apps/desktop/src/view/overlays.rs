//! What sits over a pane's image: its magnification and scale bar, the minimap, the measuring
//! line, a pyramid build's progress and the debug readout. Small, quiet, out of the image's way.

use super::viewer::Seat;
use crate::annotations::PALETTE;
use crate::app::{App, MAG_KEYS, Thumb, Tool, minimap_size};
use crate::cells::State;
use crate::pane::{Pane, format_mag, format_um, scale_bar_um};
use crate::theme::{self, chip, chip_fill, chip_label, chip_muted, chip_text};
use rune::{Drag, El, Phase, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Kit, Spinner};
use wsi_slide::TileSource;

const EDGE: f32 = 12.0;
/// The longest a scale bar may be, in points.
const SCALE_BAR_MAX: f64 = 120.0;

/// The slide's name when panes are compared (top left); magnification, its presets and the scale
/// bar (bottom left) on every pane; the presets where the pane shows controls.
pub fn pane_chips(s: &App, k: &Kit, i: usize, p: &Pane, seat: Seat) -> Vec<El> {
    let mut out = Vec::new();
    if p.slide.is_none() || p.camera.is_none() {
        return out;
    }
    if seat.many {
        let name = s.locate(&p.path).and_then(|at| s.entry(at)).map_or_else(|| p.path.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), |e| e.name.label());
        let label = text(name).font(k.ty.small_medium).color(if seat.focused { chip_text() } else { chip_muted() });
        out.push(el().key("pane-name").pin(Some(EDGE), Some(EDGE), None, None).child(chip(label)));
    }
    let now = p.magnification(s.scale);
    let mag = now.map_or_else(|| "–".to_string(), format_mag);
    let scanned = match p.slide.as_ref().and_then(|o| o.slide_info().objective_source) {
        Some(src) => format!("Magnification (scanned at {}, from the {})", p.objective().map(format_mag).unwrap_or_default(), src.label()),
        None => "Magnification (objective inferred from the pixel size)".into(),
    };
    let mag_chip = chip(chip_label(mag, k)).help(match p.digital_zoom(s.scale) {
        Some(d) => format!("{scanned}. Digital zoom: each scanned pixel is {d:.1} screen pixels across, so there is no more detail"),
        None => scanned,
    });
    let mut bar_w = UNCALIBRATED_W;
    let bar = match p.um_per_point() {
        Some(upp) => {
            let um = scale_bar_um(upp, SCALE_BAR_MAX);
            let w = (um / upp) as f32;
            bar_w = w + BAR_LABEL_W;
            let src = p.slide.as_ref().and_then(|o| o.slide_info().mpp_source).map_or("", |m| m.label());
            chip(row().items_center().gap(8.0).child(el().w(w).h(3.0).radius(1.5).fill(chip_text())).child(chip_label(format_um(um), k))).help(format!("{:.4} µm per pixel, from the {src}", p.mpp().unwrap_or(0.0)))
        }
        None => chip(chip_label("uncalibrated", k)).help("The file gives no pixel size: lengths can't be measured"),
    };
    let steps = preset_steps(p);
    let room = p.view[0] as f32 - 2.0 * EDGE;
    let readout = row().key("scale-row").items_center().gap(6.0).child(mag_chip);
    let row_w = MAG_CHIP_W + 6.0 + bar_w;
    let presets_w = steps.len() as f32 * PRESET_W + 8.0;
    let layout = if seat.controls() { chip_layout(room, row_w, presets_w) } else { ChipLayout::NoPresets };
    let corner = match layout {
        ChipLayout::OneLine => readout.child(presets(k, i, p, now, steps)).child(bar),
        ChipLayout::PresetsAbove => col().gap(6.0).child(presets(k, i, p, now, steps)).child(readout.child(bar)),
        ChipLayout::NoPresets => readout.child(bar),
    };
    out.push(corner.key("scale").pin(Some(EDGE), None, None, Some(EDGE)));
    out
}

/// Widths the bottom-left readouts are planned with, generous for the small type they use.
const MAG_CHIP_W: f32 = 52.0;
const PRESET_W: f32 = 30.0;
const BAR_LABEL_W: f32 = 76.0;
const UNCALIBRATED_W: f32 = 104.0;

/// How the magnification, presets and scale bar share a pane's foot.
#[derive(Debug, PartialEq)]
enum ChipLayout {
    OneLine,
    PresetsAbove,
    NoPresets,
}

/// One line when everything fits `room`, else the presets on a line of their own above, else
/// (a very narrow pane) no presets: keys 0–5 still reach them.
fn chip_layout(room: f32, readout_w: f32, presets_w: f32) -> ChipLayout {
    if readout_w + 6.0 + presets_w + 6.0 <= room {
        ChipLayout::OneLine
    } else if presets_w <= room {
        ChipLayout::PresetsAbove
    } else {
        ChipLayout::NoPresets
    }
}

/// Fit and the objective steps a pathologist moves between, the one shown lit; on keys 0 and
/// 1–5. Steps beyond the scan's objective are left out; with no objective, only Fit.
fn presets(k: &Kit, i: usize, p: &Pane, now: Option<f64>, steps: Vec<Preset>) -> El {
    let fitted = p.whole_slide_visible();
    let items = steps.into_iter().map(|(label, mag, key)| {
        let on = match mag {
            None => fitted,
            Some(m) => !fitted && now.is_some_and(|n| (n - m).abs() / m < 0.03),
        };
        let help = match mag {
            None => format!("Fit the whole slide  {key}"),
            Some(m) => format!("{}  {key}", format_mag(m)),
        };
        el().key(format!("preset-{label}"))
            .role("button")
            .label(help.clone())
            .px(7.0)
            .py(3.0)
            .radius(4.0)
            .fill(if on { chip_text().alpha(0.18) } else { rune::Color::TRANSPARENT })
            .hover(chip_text().alpha(0.1))
            .help(help)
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
            .child(theme::tnum(text(label).font(if on { k.ty.small_medium } else { k.ty.small }).color(if on { chip_text() } else { chip_muted() })))
    });
    el().radius(6.0).fill(chip_fill()).px(3.0).py(1.0).child(row().items_center().gap(1.0).children(items))
}

/// A preset: its label, magnification (none for Fit) and key.
type Preset = (String, Option<f64>, String);

fn preset_steps(p: &Pane) -> Vec<Preset> {
    let objective = p.objective();
    std::iter::once(("Fit".to_string(), None, "0".to_string()))
        .chain(MAG_KEYS.iter().enumerate().filter(|(_, m)| objective.is_some_and(|o| **m <= o * 1.001)).map(|(n, m)| (format_mag(*m).trim_end_matches('x').to_string(), Some(*m), (n + 1).to_string())))
        .collect()
}


/// The minimap (top right): the whole slide, the view's rectangle on it; press or drag to move.
/// Not shown while the whole slide is in view: it would only repeat it.
pub fn minimap(s: &App, k: &Kit, i: usize, p: &Pane) -> Option<El> {
    let size = p.size()?;
    if p.whole_slide_visible() {
        return None;
    }
    let Some(Thumb::Ready(px)) = s.thumbs.get(&p.path) else { return None };
    let [w, h] = minimap_size(size, p.view);
    let (w, h) = (w as f32, h as f32);
    let rect = el().key("mini-view").absolute(0.0, 0.0).live_rect(&p.mini).border(1.5, theme::accent(k)).radius(2.0).inert();
    Some(
        el().key("minimap")
            .pin(None, Some(EDGE), Some(EDGE), None)
            .size(w + 8.0, h + 8.0)
            .padding(4.0)
            .radius(8.0)
            .fill(theme::chip_fill())
            .help("Minimap: press or drag to move")
            .child(
                el().size(w, h)
                    .radius(3.0)
                    .clip_rounded(3.0)
                    .pixels_fit(px, SurfaceFit::Fit)
                    .child(rect)
                    .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
                        if matches!(d.phase, Phase::Down | Phase::Move) && d.w > 0.0 && d.h > 0.0 {
                            let at = [(d.x / d.w).clamp(0.0, 1.0) as f64, (d.y / d.h).clamp(0.0, 1.0) as f64];
                            s.center_on(i, at);
                            s.refresh();
                        }
                        tx.instant();
                    }),
            ),
    )
}

/// A single-level slide's pyramid building: how far, while the full resolution stays readable.
pub fn building(s: &App, k: &Kit, p: &Pane) -> Option<El> {
    let o = p.slide.as_ref()?;
    let progress = o.slide.build_progress()?;
    let f = s.build_fraction(&p.path).unwrap_or(progress.fraction());
    let line = format!("Building overview · {:.0}%", f * 100.0);
    Some(
        row()
            .key("building")
            .pin(Some(0.0), Some(EDGE), Some(0.0), None)
            .justify_center()
            .child(chip(col().gap(5.0).items_center().child(chip_label(line, k)).child(el().w(160.0).h(3.0).radius(1.5).fill(chip_muted().alpha(0.25)).child(el().w(160.0 * f).h(3.0).radius(1.5).fill(theme::accent(k))))).help("Zoomed-out levels fill in as they're built; zoom in for full resolution now"))
            .inert(),
    )
}

/// The measuring line, and its length.
pub fn ruler(k: &Kit, p: &Pane) -> Option<El> {
    let [a, b] = p.ruler?;
    let c = p.camera?;
    let (sa, sb) = (c.slide_to_screen(p.view, a), c.slide_to_screen(p.view, b));
    let (dx, dy) = (sb[0] - sa[0], sb[1] - sa[1]);
    let len = (dx * dx + dy * dy).sqrt() as f32;
    let angle = dy.atan2(dx) as f32;
    let (um, px) = p.ruler_length()?;
    let label = match um {
        Some(um) => format_um(um),
        None => format!("{px:.0} px (uncalibrated)"),
    };
    let accent = theme::accent(k);
    let dot = |x: f64, y: f64| el().absolute(x as f32 - 4.0, y as f32 - 4.0).size(8.0, 8.0).radius(4.0).fill(accent).border(1.5, rune::Color::WHITE);
    let line = el().absolute(sa[0] as f32, sa[1] as f32 - 1.0).size(len.max(0.5), 2.0).origin(0.0, 0.5).rotate(angle).fill(accent).shadow(0.0, 2.0, rune::Color::BLACK.alpha(0.6));
    let mid = [(sa[0] + sb[0]) * 0.5, (sa[1] + sb[1]) * 0.5];
    let tag = el().absolute(mid[0] as f32 + 10.0, mid[1] as f32 + 10.0).child(chip(chip_label(label, k)));
    Some(el().key("ruler").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert().child(line).child(dot(sa[0], sa[1])).child(dot(sb[0], sb[1])).child(tag))
}

/// The tile cache and loader, for the curious and for measuring.
pub fn debug(s: &App, k: &Kit, p: &Pane) -> El {
    let st = s.loader.stats();
    let mb = |b: usize| b as f64 / (1 << 20) as f64;
    let level = p.plan.level;
    let lines = [
        format!("cache   {:.0} / {:.0} MB · {} tiles", mb(st.cache.bytes), mb(st.cache.budget), st.cache.entries),
        format!("loader  {} queued · {} decoding · {} threads", st.queued, st.in_flight, st.threads),
        format!("decoded {} tiles · {:.1} MP/s a worker", st.decoded, st.megapixels_per_worker_second()),
        format!("evicted {} · failed {}", st.cache.evicted, st.failed),
        format!("view    level {level} ({}x) · {} drawn · {}", 1u64 << level, p.plan.draw.len(), if p.plan.sharp { "sharp" } else { "refining" }),
        format!("gpu     {}", if s.cfg.gpu { "on" } else { "off (WSI_GPU=0)" }),
    ];
    let mono = k.ty.mono;
    el().key("debug")
        .pin(Some(EDGE), Some(EDGE + 30.0), None, None)
        .child(chip(col().gap(2.0).children(lines.into_iter().map(|l| text(l).font(mono).color(chip_text())))))
        .inert()
}

/// The box being drawn: an annotation's in the colour it will take, a count's in the accent.
pub fn sketch(s: &App, k: &Kit, p: &Pane) -> Option<El> {
    let [a, b] = p.sketch?;
    let ink = if s.tool == Tool::Count { theme::accent(k) } else { rune::Color::srgb(PALETTE[s.ink.min(PALETTE.len() - 1)].1) };
    let [x, y, w, h] = on_screen(p, a, b)?;
    Some(el().key("sketch").absolute(x, y).size(w, h).border(2.0, ink).fill(ink.alpha(0.08)).radius(2.0).inert())
}

/// The box between slide points `a` and `b`, `[x, y, w, h]` in the pane's points.
fn on_screen(p: &Pane, a: [f64; 2], b: [f64; 2]) -> Option<[f32; 4]> {
    let c = p.camera?;
    let (q0, q1) = (c.slide_to_screen(p.view, a), c.slide_to_screen(p.view, b));
    let (x, y) = (q0[0].min(q1[0]), q0[1].min(q1[1]));
    let (w, h) = ((q0[0] - q1[0]).abs().max(1.0), (q0[1] - q1[1]).abs().max(1.0));
    Some([x as f32, y as f32, w as f32, h as f32])
}

/// The counted nuclei's outlines, in the world (they move with the tiles).
pub fn cell_outlines(p: &Pane) -> Vec<El> {
    let Some(State::Done(d)) = p.cells.as_ref().map(|c| &c.state) else { return Vec::new() };
    let at = |v: f64| (v * p.ws) as f32;
    d.outlines.iter().enumerate().map(|(i, s)| el().key(format!("cells-{i}")).absolute(at(s.rect[0]), at(s.rect[1])).size(at(s.rect[2]), at(s.rect[3])).pixels(&s.image)).collect()
}

/// The counted box and what it holds: under the box, or as near as the pane allows.
pub fn cells(k: &Kit, p: &Pane) -> Option<El> {
    let cells = p.cells.as_ref()?;
    let [x0, y0, x1, y1] = cells.region;
    let [x, y, w, h] = on_screen(p, [x0, y0], [x1, y1])?;
    let (vw, vh) = (p.view[0] as f32, p.view[1] as f32);
    if x > vw || y > vh || x + w < 0.0 || y + h < 0.0 {
        return None;
    }
    let line = match &cells.state {
        State::Counting => row().items_center().gap(8.0).child(Spinner::new().size(12.0).color(chip_muted()).essential(true).build(k)).child(chip_label("Counting cells", k)),
        State::Done(d) => row().items_center().gap(8.0).child(chip_label(d.tally.line(), k)).child(text("Research use only").font(k.ty.small).color(chip_muted())),
        State::Failed(e) => row().child(chip_label(e.clone(), k)),
    };
    let detail = match &cells.state {
        State::Done(d) => d.tally.detail(),
        _ => String::new(),
    };
    let (cx, cy) = chip_place([x, y, w, h], [vw, vh]);
    let tag = chip(line).key("cells-chip").absolute(cx, cy);
    let tag = if detail.is_empty() { tag } else { tag.help(detail) };
    let frame = el().key("cells-box").absolute(x, y).size(w, h).border(1.5, theme::accent(k)).radius(2.0).inert();
    Some(el().key("cells").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(frame).child(tag))
}

/// Where a box's chip goes: below its left corner, kept in the view and off the readouts at the
/// view's foot.
fn chip_place([x, y, _, h]: [f32; 4], [vw, vh]: [f32; 2]) -> (f32, f32) {
    let right = (vw - CELLS_CHIP_W - EDGE).max(EDGE);
    let foot = (vh - CELLS_CHIP_FOOT).max(EDGE);
    (x.clamp(EDGE, right), (y + h + 8.0).clamp(EDGE, foot))
}

/// The chip's width at most, and the room it leaves below: a line of readouts, or two.
const CELLS_CHIP_W: f32 = 330.0;
const CELLS_CHIP_FOOT: f32 = 84.0;

/// Marks and annotations, each in its colour: numbered points, boxes and lines with their labels.
pub fn annotations(k: &Kit, p: &Pane, list: &[crate::annotations::Annotation]) -> Option<El> {
    use crate::annotations::Kind;
    let c = p.camera?;
    if list.is_empty() {
        return None;
    }
    let at = |pt: [f64; 2]| c.slide_to_screen(p.view, pt);
    let (vw, vh) = (p.view[0], p.view[1]);
    let on_screen = |q: [f64; 2]| q[0] > -200.0 && q[1] > -200.0 && q[0] < vw + 200.0 && q[1] < vh + 200.0;
    let mut layer = el().key("annotations").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert();
    for a in list {
        let accent = rune::Color::srgb(a.rgb());
        let name = if a.label.is_empty() { a.id.to_string() } else { format!("{} · {}", a.id, a.label) };
        let tag = |x: f64, y: f64| el().absolute(x as f32, y as f32).child(chip(row().items_center().gap(6.0).child(el().size(8.0, 8.0).radius(4.0).fill(accent)).child(chip_label(name.clone(), k))));
        match a.kind {
            Kind::Point => {
                let q = at(a.points[0]);
                if !on_screen(q) {
                    continue;
                }
                layer = layer
                    .child(el().absolute(q[0] as f32 - 6.0, q[1] as f32 - 6.0).size(12.0, 12.0).radius(6.0).border(2.0, rune::Color::WHITE).fill(accent).shadow(0.0, 3.0, rune::Color::BLACK.alpha(0.5)))
                    .child(tag(q[0] + 10.0, q[1] - 10.0));
            }
            Kind::Rect => {
                let (q0, q1) = (at(a.points[0]), at(a.points[1]));
                let (x0, y0, x1, y1) = (q0[0].min(q1[0]), q0[1].min(q1[1]), q0[0].max(q1[0]), q0[1].max(q1[1]));
                if x1 < -200.0 || y1 < -200.0 || x0 > vw + 200.0 || y0 > vh + 200.0 {
                    continue;
                }
                layer = layer
                    .child(el().absolute(x0 as f32, y0 as f32).size((x1 - x0).max(1.0) as f32, (y1 - y0).max(1.0) as f32).border(2.0, accent).radius(2.0))
                    .child(tag(x0, y0 - 26.0));
            }
            Kind::Line => {
                let (q0, q1) = (at(a.points[0]), at(a.points[1]));
                let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
                let len = (dx * dx + dy * dy).sqrt() as f32;
                let px = ((a.points[1][0] - a.points[0][0]).powi(2) + (a.points[1][1] - a.points[0][1]).powi(2)).sqrt();
                let length = p.mpp().map_or_else(|| format!("{px:.0} px"), |m| format_um(px * m));
                layer = layer
                    .child(el().absolute(q0[0] as f32, q0[1] as f32 - 1.0).size(len.max(0.5), 2.0).origin(0.0, 0.5).rotate(dy.atan2(dx) as f32).fill(accent))
                    .child(tag((q0[0] + q1[0]) * 0.5 + 8.0, (q0[1] + q1[1]) * 0.5 + 8.0).child(chip(chip_label(length, k))));
            }
        }
    }
    Some(layer)
}

#[cfg(test)]
mod tests {
    use super::{ChipLayout, chip_layout, chip_place};

    #[test]
    fn a_counts_chip_stays_in_view() {
        assert_eq!(chip_place([200.0, 100.0, 300.0, 200.0], [1000.0, 800.0]), (200.0, 308.0));
        // A box past the view's foot and right edge.
        assert_eq!(chip_place([900.0, 100.0, 300.0, 2000.0], [1000.0, 800.0]), (658.0, 716.0));
        assert_eq!(chip_place([-500.0, -500.0, 100.0, 100.0], [200.0, 80.0]), (12.0, 12.0));
    }

    #[test]
    fn readouts_stack_then_drop_presets_as_a_pane_narrows() {
        assert_eq!(chip_layout(900.0, 250.0, 190.0), ChipLayout::OneLine);
        assert_eq!(chip_layout(300.0, 250.0, 190.0), ChipLayout::PresetsAbove);
        assert_eq!(chip_layout(150.0, 140.0, 190.0), ChipLayout::NoPresets);
    }
}
