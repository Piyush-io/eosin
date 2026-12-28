//! The library: the folder's cases down the side, the selected case's slides as cards. One
//! press selects, a double press opens; ⌘-press picks slides to compare.

use super::{open_dialog, shell};
use crate::app::{App, Thumb};
use crate::pane::Start;
use crate::recent::Recent;
use crate::theme::{self, CARD_THUMB_H, CARD_W, CASES_W, INSET, TOOLBAR_H};
use rune::{El, ScrollSpec, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use rune_theme_opencode::icons as ic;
use std::path::PathBuf;

pub fn body(s: &App, k: &Kit) -> El {
    if s.at_start() {
        return shell(k, None, start(s, k), None);
    }
    shell(k, Some(cases(s, k)), case_view(s, k), None)
}

/// The app's name in marker lettering, 1365 × 750. The outlines are from the font Covered By Your
/// Grace (Kimberly Geswein, SIL Open Font License 1.1), slanted and set close.
static WORDMARK: rune::Icon = rune::Icon { name: "eosin-wordmark", view: 1365.0, body: include_str!("../../assets/wordmark.svg.in") };
const WORDMARK_W: f32 = 180.0;
const WORDMARK_H: f32 = 99.0;

/// An icon is drawn on a square; the lettering fills the top of it, so the box is only that high.
fn wordmark(k: &Kit) -> El {
    el().size(WORDMARK_W, WORDMARK_H).role("img").label(crate::NAME).child(icon(&WORDMARK, WORDMARK_W).color(k.c.text_faint).absolute(0.0, 0.0))
}

/// Nothing open yet, or a folder with no slides: the app's name, and what was open lately as
/// cards, the last one for opening something else.
fn start(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let first = s.recent.items().is_empty();
    let line = s.library_error.clone().or_else(|| first.then(|| "Open a folder of slides, or a slide. Each subfolder is a case.".into()));
    let cards = s.recent.items().iter().enumerate().map(|(i, r)| recent_card(s, k, i, r)).chain([open_card(k)]);
    let grid = row().key("recent-cards").flex_wrap().gap(START_GAP).children(cards);
    let columns = (s.recent.items().len() + 1).min(START_COLUMNS) as f32;
    let recent = col().key("recent").max_w(columns * (START_W + START_GAP) - START_GAP).gap(8.0).children((!first).then(|| recent_head(k))).child(grid);
    let content = col()
        .items_center()
        .gap(28.0)
        .child(wordmark(k))
        .children(line.map(|l| text(l).font(k.ty.body).color(c.text_muted)))
        .child(recent);
    // Scrolls when the window is too low for it, and is centred when it isn't.
    col().key("start").w_full().h_full().scroll(ScrollSpec::default()).child(col().w_full().min_h_frac(1.0).px(24.0).py(24.0).center().justify_center().child(content))
}

const START_W: f32 = 168.0;
const START_THUMB_H: f32 = 124.0;
const START_GAP: f32 = 20.0;
const START_COLUMNS: usize = 5;

fn recent_head(k: &Kit) -> El {
    let clear = Button::new("Clear")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .help("Empty this list. The files stay")
        .on_press(|s: &mut App, _: &mut Tx| s.recent.clear())
        .build(k)
        .key("recent-clear");
    row().items_center().gap(8.0).child(text("Recent").font(k.ty.small_medium).color(k.c.text_faint)).child(clear)
}

/// One thing opened lately: its picture (each slide's, side by side), name and folder. A press
/// opens it again.
fn recent_card(s: &App, k: &Kit, i: usize, r: &Recent) -> El {
    let c = &k.c;
    let item = r.clone();
    let blank = |ic: &'static rune::Icon| el().grow(1.0).h_full().center().justify_center().child(icon(ic, 22.0).color(c.icon_faint));
    let picture = row().w_full().h(START_THUMB_H).radius(8.0).clip_rounded(8.0).gap(2.0).fill(theme::canvas(k.dark));
    let picture = if r.is_folder() {
        picture.child(blank(&ic::FOLDER))
    } else {
        picture.children(r.paths().iter().map(|p| match s.thumbs.get(p) {
            Some(Thumb::Ready(px)) => el().grow(1.0).min_w(0.0).h_full().pixels_fit(px, SurfaceFit::Fit),
            _ => blank(&ic::PHOTO),
        }))
    };
    start_card(k, format!("recent-{i}"), picture, r.title(), r.folder_name())
        .label(format!("Open {}", r.title()))
        .help(format!("{} in {}", r.title(), r.place()))
        .on_press(move |s: &mut App| s.open_recent(&item))
}

/// Opens something else, beside the recent ones: a press asks what, or it's dropped here.
fn open_card(k: &Kit) -> El {
    let c = &k.c;
    let target = col()
        .w_full()
        .h(START_THUMB_H)
        .radius(8.0)
        .border(1.0, c.border_base)
        .border_dash(4.0, 4.0)
        .center()
        .justify_center()
        .gap(8.0)
        .child(icon(&ic::DOWNLOAD, 18.0).color(c.icon_muted))
        .child(text("Drop slides here").font(k.ty.small_medium).color(c.text_muted));
    start_card(k, "open-card".into(), target, "Open…".into(), "⌘O".into())
        .label("Open a folder or slides")
        .on_press(|_: &mut App, tx: &mut Tx| open_dialog(tx))
}

fn start_card(k: &Kit, key: String, picture: El, title: String, sub: String) -> El {
    let c = &k.c;
    col()
        .key(key)
        .role("button")
        .w(START_W)
        .gap(8.0)
        .radius(8.0)
        .hover(c.hover)
        .child(picture)
        .child(col().w_full().px(2.0).pb(4.0).gap(1.0).child(text(title).font(k.ty.ui_medium).color(c.text_base).truncate()).child(text(sub).font(k.ty.small).color(c.text_faint).truncate()))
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
