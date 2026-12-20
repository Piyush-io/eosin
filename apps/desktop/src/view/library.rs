//! The library: the folder's cases down the side, the selected case's slides as cards. One
//! press selects, a double press opens; ⌘-press picks slides to compare.

use super::{empty, open_folder_dialog, shell};
use crate::app::{App, Thumb};
use crate::pane::Start;
use crate::theme::{self, CARD_THUMB_H, CARD_W, CASES_W, INSET, TOOLBAR_H};
use rune::{El, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use std::path::PathBuf;

pub fn body(s: &App, k: &Kit) -> El {
    let Some(lib) = &s.library else {
        let open = Button::new("Open folder…").variant(ButtonVariant::Neutral).on_press(|_: &mut App, tx: &mut Tx| open_folder_dialog(tx)).build(k).key("open-first");
        let line = s.library_error.clone().unwrap_or_else(|| "Open a folder of slides. Each subfolder is a case.".into());
        return shell(k, None, empty(k, &line, Some(open)), None);
    };
    if lib.cases.is_empty() {
        return shell(k, None, empty(k, s.library_error.as_deref().unwrap_or("No slides here."), None), None);
    }
    shell(k, Some(cases(s, k)), case_view(s, k), None)
}

/// The case list, down the frame's side.
fn cases(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let lib = s.library.as_ref().expect("a library");
    let rows = lib.cases.iter().enumerate().map(|(i, case)| {
        let on = i == s.sel.0;
        let building = case.slides.iter().any(|e| s.build_fraction(&e.path).is_some());
        row()
            .key(format!("case-{i}"))
            .role("button")
            .w_full()
            .h(32.0)
            .px(10.0)
            .radius(6.0)
            .items_center()
            .gap(8.0)
            .fill(if on { c.layer_02 } else { rune::Color::TRANSPARENT })
            .hover(c.hover)
            .on_press(move |s: &mut App| s.sel = (i, 0))
            .child(text(case.name.clone()).font(if on { k.ty.ui_medium } else { k.ty.ui }).color(if on { c.text_base } else { c.text_muted }).truncate().grow(1.0).min_w(0.0))
            .children(building.then(|| el().size(6.0, 6.0).radius(3.0).fill(theme::accent(k)).help("Building pyramids")))
            .child(theme::tnum(text(case.slides.len().to_string()).font(k.ty.small).color(c.text_faint)))
    });
    let root = lib.root.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    col()
        .key("cases")
        .w(CASES_W)
        .h_full()
        .px(INSET)
        .gap(2.0)
        .child(row().h(TOOLBAR_H).px(10.0).items_center().child(text(root).font(k.ty.small_medium).color(c.text_faint).truncate()))
        .child(col().key("cases-list").w_full().grow(1.0).min_h(0.0).gap(2.0).scroll(ScrollSpec::default()).children(rows))
        .children(cache_line(s, k))
}

/// The pyramid cache's size against its budget, at the foot of the case list; once housekeeping
/// has looked, and only when there is a cache.
fn cache_line(s: &App, k: &Kit) -> Option<El> {
    let (sum, _) = s.disk_cache.as_ref()?;
    if sum.entries == 0 {
        return None;
    }
    let line = format!("Cache {} of {}", wsi_slide::cache::show_size(sum.bytes), wsi_slide::cache::show_size(sum.budget));
    let help = format!(
        "Zoomed-out views built for {} single-resolution scans. Views of slides that are gone, unused for {} days, or past the budget are removed. `eosin cache` shows and tidies them.",
        sum.entries,
        wsi_slide::cache::max_age().as_secs() / 86_400
    );
    Some(row().key("cache-line").h(TOOLBAR_H).px(10.0).items_center().child(theme::tnum(text(line).font(k.ty.small).color(k.c.text_faint)).truncate()).help(help))
}

fn case_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let lib = s.library.as_ref().expect("a library");
    let ci = s.sel.0.min(lib.cases.len() - 1);
    let case = &lib.cases[ci];
    let picked: Vec<PathBuf> = s.picked.clone();
    let compare = (picked.len() >= 2).then(|| {
        Button::new(format!("Compare {}", picked.len()))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .help("Open the picked slides side by side, linked")
            .on_press(|s: &mut App| {
                let paths = std::mem::take(&mut s.picked);
                s.open_tab(&paths, Start::Fit);
            })
            .build(k)
            .key("compare-picked")
    });
    let header = row()
        .key("case-head")
        .w_full()
        .h(TOOLBAR_H)
        .px(16.0)
        .items_center()
        .gap(10.0)
        .child(text(case.name.clone()).font(k.ty.ui_medium).color(c.text_base))
        .child(text(format!("{} slides", case.slides.len())).font(k.ty.small).color(c.text_faint))
        .child(el().grow(1.0))
        .children(compare);
    let cards = case.slides.iter().enumerate().map(|(i, e)| card(s, k, ci, i, e));
    let grid = row().key(format!("cards-{ci}")).w_full().flex_wrap().gap(14.0).px(16.0).pt(4.0).pb(20.0).children(cards);
    col().w_full().h_full().child(header).child(col().key("cards-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid))
}

fn card(s: &App, k: &Kit, ci: usize, i: usize, e: &wsi_library::SlideEntry) -> El {
    let c = &k.c;
    let selected = s.sel == (ci, i);
    let picked = s.picked.contains(&e.path);
    let thumb = el().key("thumb").w_full().h(CARD_THUMB_H).radius(6.0).fill(theme::canvas(k.dark));
    let thumb = match s.thumbs.get(&e.path) {
        Some(Thumb::Ready(px)) => thumb.pixels_fit(px, SurfaceFit::Fit),
        Some(Thumb::Unbuilt) => thumb.child(preparing(k, s.build_fraction(&e.path), 120.0)),
        Some(Thumb::Failed(why)) => thumb.child(col().w_full().h_full().center().justify_center().px(12.0).child(text("Can't open").font(k.ty.small).color(c.text_faint)).help(why.clone())),
        _ => thumb,
    };
    let path = e.path.clone();
    let open = e.path.clone();
    let meta = [e.name.block.as_ref().map(|b| format!("Block {b}")), Some(human_bytes(e.bytes))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let ring = if selected || picked { theme::accent(k) } else { rune::Color::TRANSPARENT };
    col()
        .key(format!("card-{}", e.stem))
        .role("button")
        .label(format!("{} {}", e.name.label(), meta))
        .w(CARD_W)
        .padding(6.0)
        .gap(6.0)
        .radius(10.0)
        .fill(if selected { c.layer_02 } else { c.layer_01 })
        .hover(c.hover)
        .border(if picked { 2.0 } else { 1.5 }, ring)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if tx.mods().cmd {
                if let Some(at) = s.picked.iter().position(|p| *p == path) {
                    s.picked.remove(at);
                } else if s.picked.len() < crate::app::MAX_PANES {
                    s.picked.push(path.clone());
                }
            }
            s.sel = (ci, i);
        })
        .on_double_press(move |s: &mut App| s.open_slide(&open))
        .help(e.stem.clone())
        .child(thumb)
        .child(
            col()
                .px(4.0)
                .pb(2.0)
                .gap(1.0)
                .child(text(e.name.label()).font(k.ty.ui_medium).color(c.text_base).truncate())
                .child(theme::tnum(text(meta).font(k.ty.small).color(c.text_faint)).truncate()),
        )
}

/// A single-resolution scan whose zoomed-out views aren't built yet: how far, or that it waits.
pub(crate) fn preparing(k: &Kit, f: Option<f32>, bar_w: f32) -> El {
    let line = match f {
        Some(f) => format!("Preparing · {:.0}%", f * 100.0),
        None => "Waiting to prepare".into(),
    };
    col()
        .w_full()
        .h_full()
        .center()
        .justify_center()
        .gap(6.0)
        .child(theme::tnum(text(line).font(k.ty.small).color(k.c.text_faint)))
        .children(f.map(|f| progress_bar(k, f, bar_w)))
        .help(preparing_help())
}

pub(crate) fn preparing_help() -> &'static str {
    "A single-resolution scan: its zoomed-out views are built once and kept. It opens now at full resolution."
}

pub(crate) fn progress_bar(k: &Kit, f: f32, w: f32) -> El {
    el().w(w).h(3.0).radius(1.5).fill(k.c.layer_03).child(el().w(w * f.clamp(0.0, 1.0)).h(3.0).radius(1.5).fill(theme::accent(k)))
}

fn human_bytes(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{:.0} MB", b as f64 / 1e6) }
}
