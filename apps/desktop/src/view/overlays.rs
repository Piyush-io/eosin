//! What sits over a pane's image: its magnification and scale bar, the minimap, the measuring
//! line, a pyramid build's progress and the debug readout. Small, quiet, out of the image's way.

use super::toolbar;
use super::viewer::Seat;
use crate::annotations::PALETTE;
use crate::app::{App, Thumb, Tool, minimap_size};
use crate::cells::State;
use crate::pane::{Pane, format_mag, format_um, scale_bar_um};
use crate::theme::{self, BAR_H, EDGE, chip, chip_label};
use rune::{Drag, El, Phase, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Kit, Spinner};
use wsi_slide::TileSource;

/// The longest a scale bar may be, in points.
const SCALE_BAR_MAX: f64 = 80.0;

/// On every pane: the slide's name when panes are compared (top left), and the magnification
/// with the scale bar (at the foot, clear of the tool bar), under the magnifications to go to where
/// the pane has them itself.
pub fn pane_chips(s: &App, k: &Kit, i: usize, p: &Pane, seat: Seat) -> Vec<El> {
    let mut out = Vec::new();
    if p.slide.is_none() || p.camera.is_none() {
        return out;
    }
    if seat.many {
        let name = s.locate(&p.path).and_then(|at| s.entry(at)).map_or_else(
            || p.path.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            super::stain_and_block,
        );
        let label = text(name).font(k.ty.small_medium).color(if seat.focused { k.c.text_base } else { k.c.text_muted });
        out.push(el().key("pane-name").pin(Some(EDGE), Some(EDGE), None, None).child(chip(k, label)));
    }
    let scanned = match p.slide.as_ref().and_then(|o| o.slide_info().objective_source) {
        Some(src) => format!("Magnification (scanned at {}, from the {})", p.objective().map(format_mag).unwrap_or_default(), src.label()),
        None => "Magnification (objective inferred from the pixel size)".into(),
    };
    let mag = chip_label(k, p.magnification(s.scale).map_or_else(|| "–".to_string(), format_mag)).help(match p.digital_zoom(s.scale) {
        Some(d) => format!("{scanned}. Digital zoom: each scanned pixel is {d:.1} screen pixels across, so there is no more detail"),
        None => scanned,
    });
    let scale = match p.um_per_point() {
        Some(upp) => {
            let um = scale_bar_um(upp, SCALE_BAR_MAX);
            let w = (um / upp) as f32;
            let src = p.slide.as_ref().and_then(|o| o.slide_info().mpp_source).map_or("", |m| m.label());
            let bar = row().items_center().gap(8.0).child(el().w(w).h(2.0).radius(1.0).fill(k.c.text_base)).child(chip_label(k, format_um(um)));
            bar.help(format!("{:.4} µm per pixel, from the {src}", p.mpp().unwrap_or(0.0)))
        }
        None => chip_label(k, "uncalibrated").help("The file gives no pixel size: lengths can't be measured"),
    };
    let readout = chip(k, row().items_center().gap(8.0).child(mag).child(scale)).key("scale");
    let steps = seat.steps.then(|| toolbar::strip(s, k, i, p)).flatten();
    let corner = col().key("pane-foot").gap(8.0).items_start().children(steps).child(readout);
    let place = if seat.raised { Foot::Above } else { foot(span(p), foot_width(p, seat.steps), seat.bar) };
    out.push(match place {
        Foot::Left => corner.pin(Some(EDGE), None, None, Some(EDGE)),
        Foot::Right => corner.items_end().pin(None, None, Some(EDGE), Some(EDGE)),
        Foot::Above => corner.pin(Some(EDGE), None, None, Some(EDGE + BAR_H + EDGE)),
    });
    out
}

/// The readout at its widest: its place is planned for that, so a zoom never moves it.
const READOUT_W: f32 = SCALE_BAR_MAX as f32 + 124.0;

/// The pane's left and right edges, across the window.
fn span(p: &Pane) -> [f32; 2] {
    [p.at[0] as f32, (p.at[0] + p.view[0]) as f32]
}

/// Whether the tool bar leaves neither of the pane's corners free for its readout.
pub fn behind_bar(p: &Pane, steps: bool, bar: [f32; 2]) -> bool {
    foot(span(p), foot_width(p, steps), bar) == Foot::Above
}

/// What stands at the pane's foot, at its widest.
fn foot_width(p: &Pane, steps: bool) -> f32 {
    if steps { READOUT_W.max(toolbar::strip_width(p).unwrap_or(0.0)) } else { READOUT_W }
}

/// Where a pane's magnification and scale bar sit.
#[derive(Debug, PartialEq)]
enum Foot {
    Left,
    Right,
    /// On the left, over the tool bar's line.
    Above,
}

/// The pane's left corner, or its right one where the tool bar (`bar`, its edges) covers the
/// left, or over the bar when it covers both. All across the window, in points.
fn foot(pane: [f32; 2], width: f32, bar: [f32; 2]) -> Foot {
    let clear = |x: f32| x + width + INSET_TO_BAR <= bar[0] || x - INSET_TO_BAR >= bar[1];
    if clear(pane[0] + EDGE) {
        Foot::Left
    } else if clear(pane[1] - EDGE - width) {
        Foot::Right
    } else {
        Foot::Above
    }
}

const INSET_TO_BAR: f32 = 8.0;

/// The minimap (top right): the whole slide, the view's rectangle on it; press or drag to move.
/// Not shown while the whole slide is in view: it would only repeat it.
pub fn minimap(s: &App, k: &Kit, i: usize, p: &Pane) -> Option<El> {
    let size = p.size()?;
    if p.whole_slide_visible() {
        return None;
    }
    let Some(Thumb::Ready { whole: px, .. }) = s.thumbs.get(&p.path) else { return None };
    let [w, h] = minimap_size(size, p.view);
    let (w, h) = (w as f32, h as f32);
    let rect = el().key("mini-view").absolute(0.0, 0.0).live_rect(&p.mini).border(1.5, theme::accent(k)).radius(2.0).inert();
    Some(
        theme::float(k, 8.0, el()).fill(k.c.layer_03).key("minimap")
            .pin(None, Some(EDGE), Some(EDGE), None)
            .size(w + 4.0, h + 4.0)
            .padding(2.0)
            .help("Minimap: press or drag to move")
            .child(
                el().size(w, h)
                    .radius(6.0)
                    .clip_rounded(6.0)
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
            .child(chip(k, col().gap(5.0).items_center().child(chip_label(k, line)).child(super::library::progress_bar(k, f, 160.0))).help("Zoomed-out levels fill in as they're built; zoom in for full resolution now"))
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
    let tag = el().absolute(mid[0] as f32 + 10.0, mid[1] as f32 + 10.0).child(chip(k, chip_label(k, label)));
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
        .child(chip(k, col().gap(2.0).children(lines.into_iter().map(|l| text(l).font(mono).color(k.c.text_base)))))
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
        State::Counting => row().items_center().gap(8.0).child(Spinner::new().size(12.0).color(k.c.text_muted).essential(true).build(k)).child(chip_label(k, "Counting cells")),
        State::Done(d) => row().items_center().gap(8.0).child(chip_label(k, d.tally.line())).child(text("Research use only").font(k.ty.small).color(k.c.text_muted)),
        State::Failed(e) => row().child(chip_label(k, e.clone())),
    };
    let detail = match &cells.state {
        State::Done(d) => d.tally.detail(),
        _ => String::new(),
    };
    let (cx, cy) = chip_place([x, y, w, h], [vw, vh]);
    let tag = chip(k, line).key("cells-chip").absolute(cx, cy);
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

/// The chip's width at most, and its height with the room it leaves below for the tool bar.
const CELLS_CHIP_W: f32 = 330.0;
const CELLS_CHIP_FOOT: f32 = EDGE + BAR_H + EDGE + 28.0;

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
        let tag = |x: f64, y: f64| el().absolute(x as f32, y as f32).child(chip(k, row().items_center().gap(6.0).child(el().size(8.0, 8.0).radius(4.0).fill(accent)).child(chip_label(k, name.clone()))));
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
                    .child(tag((q0[0] + q1[0]) * 0.5 + 8.0, (q0[1] + q1[1]) * 0.5 + 8.0).child(chip(k, chip_label(k, length))));
            }
        }
    }
    Some(layer)
}

#[cfg(test)]
mod tests {
    use super::{Foot, READOUT_W, chip_place, foot};

    #[test]
    fn a_counts_chip_stays_in_view() {
        assert_eq!(chip_place([200.0, 100.0, 300.0, 200.0], [1000.0, 800.0]), (200.0, 308.0));
        // A box past the view's foot and right edge.
        assert_eq!(chip_place([900.0, 100.0, 300.0, 2000.0], [1000.0, 800.0]), (658.0, 708.0));
        assert_eq!(chip_place([-500.0, -500.0, 100.0, 100.0], [200.0, 80.0]), (12.0, 12.0));
    }

    #[test]
    fn the_readout_keeps_clear_of_the_tool_bar() {
        // One pane, the bar at its middle.
        assert_eq!(foot([200.0, 1400.0], READOUT_W, [620.0, 980.0]), Foot::Left);
        // Two panes: the bar covers the right one's left corner.
        assert_eq!(foot([200.0, 796.0], READOUT_W, [620.0, 980.0]), Foot::Left);
        assert_eq!(foot([804.0, 1400.0], READOUT_W, [620.0, 980.0]), Foot::Right);
        // What is wider than the room beside the bar stands over it.
        assert_eq!(foot([200.0, 620.0], READOUT_W, [540.0, 700.0]), Foot::Left);
        assert_eq!(foot([200.0, 620.0], 340.0, [540.0, 700.0]), Foot::Above);
        // A pane wholly behind the bar.
        assert_eq!(foot([620.0, 920.0], READOUT_W, [600.0, 960.0]), Foot::Above);
    }
}
