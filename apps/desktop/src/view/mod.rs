//! The window: a column to choose from straight on it, and beside that two raised frames: the
//! tabs over the library or a viewer, and the panel.

mod ask;
mod info;
mod library;
mod overlays;
mod panel;
mod rail;
pub(crate) mod settings;
mod toolbar;
mod viewer;

use crate::app::{App, Front};
use crate::icons;
use crate::theme::{self, BAR_H, EDGE, FRAME_RADIUS, INSET, LIGHTS_W, PANE_RADIUS, STRIP, TOPBAR_H};
use rune::{ChromeInsets, Cx, El, Tx, col, el, row, text};
use rune_kit::shell::{TabItem, TabOrientation, TabStrip, WindowTitlebar};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Toast, ToastRegion};

/// What fills the window for the tab in front.
pub(crate) struct Columns {
    pub rail: Option<El>,
    /// The buttons at the start of the top row, for what a column not there would hold.
    pub leading: Vec<El>,
    /// The buttons at the end of the top row.
    pub actions: Vec<El>,
    pub main: El,
    pub panel: Option<El>,
}

/// Messages stand clear of the tool bar.
const MESSAGE_FOOT: f32 = 2.0 * INSET + EDGE + BAR_H + EDGE;

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = s.prefs.get().theme.dark(cx.system_dark());
    let k = theme::kit(dark);
    cx.help_look(rune_kit::TooltipStyle::from_kit(k, rune_kit::TooltipAppearance::Compact).help_look().fade(0.0, 0.08, 0.96));
    let insets = cx.chrome_insets();
    let Columns { rail, leading, actions, main, panel } = match s.front {
        Front::Library => library::columns(s, k),
        Front::Viewer(_) => viewer::columns(s, k, dark, insets, cx.window_size().0),
    };
    let top = topbar(s, k, insets, rail.is_some(), leading, actions, panel.is_some());
    let notice = s.notice.as_ref().map(|(msg, _)| {
        row()
            .key("notice")
            .pin(Some(0.0), None, Some(0.0), Some(MESSAGE_FOOT))
            .justify_center()
            .child(k.elevate(el().radius(8.0).fill(k.c.layer_03).px(12.0).py(7.0).child(text(msg.clone()).font(k.ty.small).color(k.c.text_base)), &k.elevation.floating))
            .inert()
    });
    let under = |e: El| if s.settings.is_some() { e.inert() } else { e };
    let left = if rail.is_some() { 0.0 } else { INSET };
    let frames = row()
        .key("frames")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .pl(left)
        .pr(INSET)
        .py(INSET)
        .gap(INSET)
        .child(frame(k, col().key("main").grow(1.0).min_w(0.0).child(top).child(main)))
        .children(panel.map(|p| frame(k, p)));
    let base = row()
        .key("root")
        .w_full()
        .h_full()
        .fill(k.c.bg_deep)
        // Under the settings nothing is pressed, scrolled or focused.
        .children(rail.map(under))
        .child(under(frames))
        .children(settings::screen(s, k))
        .children(notice)
        .children(capture_consent(s, k))
        .children(s.dropping.then(|| drop_hint(k)))
        .on_drop_files(|s: &mut App, paths, _: &mut Tx| s.open_paths(paths))
        .accepts_files(crate::recent::opens)
        .on_drop_hover(|s: &mut App, over, _: &mut Tx| s.dropping = over);
    rune_kit::root(base, Vec::new())
}

/// A raised surface on the window, rounded, as high as the window lets it be.
fn frame(k: &Kit, content: El) -> El {
    k.elevate(content.h_full().radius(FRAME_RADIUS).clip_rounded(FRAME_RADIUS).fill(k.c.bg_base), &k.elevation.raised)
}

/// An agent asked for an image of the screen: the reader allows it for this session or not.
fn capture_consent(s: &App, k: &Kit) -> Option<El> {
    if !s.captures.asking() {
        return None;
    }
    let ask = Toast::new("capture-consent", "Let an agent capture the screen?")
        .wrap_title(true)
        .description("Slide images leave the viewer, labels included. Your answer holds until you quit.")
        .role("alertdialog")
        .action(k, "Don't allow", false, |s: &mut App, tx: &mut Tx| crate::app::decide_captures(s, false, tx))
        .action(k, "Allow", true, |s: &mut App, tx: &mut Tx| crate::app::decide_captures(s, true, tx))
        .build(k);
    Some(ToastRegion::new().pin(None, None, Some(2.0 * INSET + EDGE), Some(MESSAGE_FOOT)).toast(ask).build(k).key("capture-consent-region"))
}

/// The main frame's top row: the open slides' tabs, and what can be done with the one in front.
/// It starts after the traffic lights where the left column isn't there to hold them.
fn topbar(s: &App, k: &Kit, insets: ChromeInsets, railed: bool, leading: Vec<El>, actions: Vec<El>, panelled: bool) -> El {
    let items = s.tabs.iter().map(|t| TabItem::new(t.id.to_string(), tab_title(s, t)).icon(&icons::SLIDE));
    let active = match s.front {
        Front::Library => None,
        Front::Viewer(i) => Some(s.tabs[i].id.to_string()),
    };
    let at = |s: &App, id: &str| s.tabs.iter().position(|t| t.id.to_string() == id);
    let mut strip = TabStrip::new(STRIP, TabOrientation::Horizontal)
        .tabs(items)
        .active(active.as_deref())
        .fill(k.c.bg_base)
        .row_height(28.0)
        .tab_radius(7.0)
        .intrinsic_widths(true)
        .label("Tabs")
        .on_select(move |s: &mut App, id: &str, _: &mut Tx| {
            if let Some(i) = at(s, id) {
                s.show(Front::Viewer(i));
            }
        })
        .on_close(move |s: &mut App, id: &str, _: &mut Tx| {
            if let Some(i) = at(s, id) {
                s.close_tab(i);
            }
        })
        .on_reorder(|s: &mut App, r: rune_kit::shell::TabReorder, _: &mut Tx| s.move_tab(r.from, r.to));
    if !railed && !s.at_start() {
        strip = strip.trailing_action(rail::add_tab(s, k));
    }
    let lights = if insets.leading > 0.0 { LIGHTS_W.max(insets.leading) - INSET } else { INSET };
    // The side columns hold the window's controls where they are there.
    let mut clear = insets;
    clear.leading = 0.0;
    if panelled {
        clear.trailing = 0.0;
    }
    let mut bar = WindowTitlebar::from_insets(clear)
        .key("topbar")
        .height(TOPBAR_H)
        .leading_padding(if railed { INSET } else { lights })
        .trailing_padding(INSET)
        .gap(2.0)
        .fill(k.c.bg_base)
        .tabs(strip.build(k));
    for b in leading {
        bar = bar.leading(b);
    }
    for b in update_button(s, k).into_iter().chain(actions) {
        bar = bar.trailing(b);
    }
    bar.build(k).role("navigation").label("Tabs")
}

/// A newer release staged: one quiet button at the titlebar's end. Nothing shows while it
/// checks or downloads.
fn update_button(s: &App, k: &Kit) -> Option<El> {
    use crate::update::Status;
    let (label, help) = match s.updater.status() {
        Status::Ready(v) => ("Restart to update", format!("Eosin {v} is ready. Eosin restarts to use it.")),
        Status::Download(v) => ("Download update", format!("Eosin {v} is out. This copy can't replace itself: its download page opens.")),
        Status::Installing(v) => ("Restarting…", format!("Installing Eosin {v}")),
        _ => return None,
    };
    let busy = matches!(s.updater.status(), Status::Installing(_));
    let b = Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help(help)
        .disabled(busy)
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.updater.install();
            tx.instant();
        })
        .build(k)
        .key("update");
    Some(b)
}

/// A slide's name within its case: two slides of one stain differ by their block.
fn stain_and_block(e: &wsi_library::SlideEntry) -> String {
    [Some(e.name.label()), e.name.block.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// A viewer tab's title: its slide, or its slides compared.
fn tab_title(s: &App, t: &crate::app::ViewerTab) -> String {
    let name = |p: &std::path::Path| match s.locate(p).and_then(|at| s.entry(at)) {
        Some(e) => (e.name.case.clone(), stain_and_block(e)),
        None => (None, p.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()),
    };
    let (case, first) = name(&t.panes[0].path);
    let stains = match t.panes.len() {
        1 => first,
        2 => format!("{first} | {}", name(&t.panes[1].path).1),
        // A tab can't hold four stain names: the first and how many more (the panes name each).
        n => format!("{first} +{}", n - 1),
    };
    match case {
        Some(c) => format!("{c} · {stains}"),
        None => stains,
    }
}

/// Asks for something to open: a folder, or slides, in one dialog on macOS. Other systems' file
/// dialogs can't take both, so theirs asks for a folder.
pub fn open_dialog(tx: &mut Tx) {
    let answer = |s: &mut App, r: rune::FileDialogFilesResult, _: &mut Tx| match r {
        Ok(Some(paths)) => s.open_paths(&paths),
        Ok(None) => {}
        Err(e) => s.notify(format!("Couldn't show the open dialog: {e:?}")),
    };
    let opts = rune::FileDialogOptions { title: "Open a folder or slides".into(), ..Default::default() };
    if cfg!(target_os = "macos") {
        let slides = wsi_library::SLIDE_EXTENSIONS.iter().map(|e| e.to_string()).collect();
        tx.open_files(rune::FileDialogOptions { filters: vec![("Slides".into(), slides)], allow_directories: true, ..opts }, answer);
    } else {
        tx.open_folders(opts, answer);
    }
}

/// What was opened lately, over the dialog, at the element keyed `anchor`. With nothing to list,
/// or no native menus here, it goes straight to the dialog.
fn open_menu(s: &App, tx: &mut Tx, anchor: &'static str) {
    let recent = s.recent.items().to_vec();
    if recent.is_empty() || !rune::popup_menu_supported() {
        return open_dialog(tx);
    }
    let items = recent.iter().enumerate().map(|(i, r)| {
        let item = rune::PopupItem::new(i.to_string(), r.title());
        item.symbol(if r.is_folder() { "folder" } else { "photo" })
    });
    let menu = rune::PopupMenu::new().item(rune::PopupItem::new("open", "Open…")).separator().items(items);
    tx.popup_menu(menu, anchor, move |s: &mut App, id, tx| match id {
        Some("open") => open_dialog(tx),
        Some(i) => {
            if let Some(r) = i.parse().ok().and_then(|i: usize| recent.get(i)) {
                s.open_recent(r);
            }
        }
        None => {}
    });
}

/// Over the whole window while folders or slides are held above it.
fn drop_hint(k: &Kit) -> El {
    let label = el().radius(8.0).fill(k.c.layer_03).px(14.0).py(8.0).child(text("Drop to open").font(k.ty.ui_medium).color(k.c.text_base));
    el().key("drop-hint")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(INSET)
        .child(col().w_full().h_full().center().justify_center().radius(PANE_RADIUS).border(2.0, theme::accent(k)).child(k.elevate(label, &k.elevation.floating)))
        .inert()
}

/// An empty state: one line, centred.
pub(crate) fn empty(k: &Kit, line: &str, action: Option<El>) -> El {
    col().w_full().h_full().center().justify_center().gap(14.0).child(text(line.to_string()).font(k.ty.body).color(k.c.text_muted)).children(action)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
