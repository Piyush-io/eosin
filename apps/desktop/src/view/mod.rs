//! The window: the tabs in the titlebar band, and under it the library or a viewer in the raised
//! frame, as OpenCode (Rune) and darkline draw theirs.

mod info;
mod library;
mod overlays;
mod panel;
mod ask;
mod shortcuts;
mod viewer;

use crate::app::{App, Front};
use crate::theme::{self, FRAME_RADIUS, INSET, LIGHTS_W, STRIP, TITLEBAR_H, TITLEBAR_TOP_PAD};
use rune::{Cx, El, Tx, col, el, row, text};
use rune_kit::shell::{TabItem, TabOrientation, TabStrip, WindowTitlebar};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Toast, ToastRegion};
use rune_theme_opencode::icons as ic;

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    let k = theme::kit(dark);
    cx.help_look(rune_kit::TooltipStyle::from_kit(k, rune_kit::TooltipAppearance::Compact).help_look().fade(0.0, 0.08, 0.96));
    let insets = cx.chrome_insets();
    let body = match s.front {
        Front::Library => library::body(s, k),
        Front::Viewer(_) => viewer::body(s, k, dark),
    };
    let notice = s.notice.as_ref().map(|(msg, _)| {
        row()
            .key("notice")
            .pin(Some(0.0), None, Some(0.0), Some(INSET + 18.0))
            .justify_center()
            .child(k.elevate(el().radius(8.0).fill(k.c.layer_03).px(12.0).py(7.0).child(text(msg.clone()).font(k.ty.small).color(k.c.text_base)), &k.elevation.floating))
            .inert()
    });
    let base = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(k.c.bg_deep)
        .child(titlebar(s, k, insets))
        .child(body)
        .children(notice)
        .children(capture_consent(s, k))
        .children(s.dropping.then(|| drop_hint(k)))
        .on_drop_files(|s: &mut App, paths, _: &mut Tx| s.open_paths(paths))
        .accepts_files(crate::recent::opens)
        .on_drop_hover(|s: &mut App, over, _: &mut Tx| s.dropping = over);
    // Dialogs float above everything, in Rune Kit's overlay layer.
    let mut layer = Vec::new();
    shortcuts::sheet(s, k, &mut layer);
    rune_kit::root(base, layer)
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
    Some(ToastRegion::new().pin(None, None, Some(INSET + 18.0), Some(INSET + 18.0)).toast(ask).build(k).key("capture-consent-region"))
}

fn titlebar(s: &App, k: &Kit, insets: rune::ChromeInsets) -> El {
    let c = &k.c;
    let mut ids: Vec<String> = vec!["library".into()];
    let mut titles: Vec<String> = vec!["Library".into()];
    for t in &s.tabs {
        ids.push(t.id.to_string());
        titles.push(tab_title(s, t));
    }
    let active = match s.front {
        Front::Library => "library".to_string(),
        Front::Viewer(i) => s.tabs[i].id.to_string(),
    };
    let items = ids.iter().zip(&titles).enumerate().map(|(i, (id, title))| {
        let item = TabItem::new(id.as_str(), title.as_str());
        if i == 0 { item.icon(&ic::FOLDER).pinned(true).closable(false).help("Library  ⌘L") } else { item.icon(&ic::PHOTO) }
    });
    let open = IconButton::new(&ic::FOLDER_ADD_LEFT)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .help("Open a folder or slides")
        .shortcut("⌘O")
        .on_press(|s: &mut App, tx: &mut Tx| open_menu(s, tx))
        .build(k)
        .key(OPEN_BUTTON);
    let strip = TabStrip::new(STRIP, TabOrientation::Horizontal)
        .tabs(items)
        .active(Some(active.as_str()))
        .fill(c.bg_deep)
        .label("Tabs")
        .trailing_action(open)
        .on_select(|s: &mut App, id: &str, _: &mut Tx| {
            let front = if id == "library" { Front::Library } else { s.tabs.iter().position(|t| t.id.to_string() == id).map_or(Front::Library, Front::Viewer) };
            s.show(front);
        })
        .on_close(|s: &mut App, id: &str, _: &mut Tx| {
            if let Some(i) = s.tabs.iter().position(|t| t.id.to_string() == id) {
                s.close_tab(i);
            }
        })
        .on_reorder(|s: &mut App, r: rune_kit::shell::TabReorder, _: &mut Tx| {
            // The library stays first.
            let (from, to) = (r.from.max(1) - 1, r.to.max(1) - 1);
            if from < s.tabs.len() && to < s.tabs.len() && from != to {
                let front = s.front;
                let t = s.tabs.remove(from);
                s.tabs.insert(to, t);
                if let Front::Viewer(_) = front {
                    s.front = Front::Viewer(to);
                }
            }
        })
        .build(k);
    let leading_pad = if insets.leading > 0.0 { (LIGHTS_W - insets.leading).max(0.0) + 6.0 } else { 8.0 };
    let bar = WindowTitlebar::from_insets(insets)
        .key("titlebar")
        .height(TITLEBAR_H)
        .top_padding(if cfg!(target_os = "macos") { TITLEBAR_TOP_PAD } else { 0.0 })
        .leading_padding(leading_pad)
        .fill(c.bg_deep)
        .tabs(strip);
    let bar = match update_button(s, k) {
        Some(b) => bar.trailing(b),
        None => bar,
    };
    bar.build(k)
        .role("navigation")
        .label("Tabs")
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

/// A viewer tab's title: its slide, or its slides compared.
fn tab_title(s: &App, t: &crate::app::ViewerTab) -> String {
    let name = |p: &std::path::Path| match s.locate(p).and_then(|at| s.entry(at)) {
        Some(e) => (e.name.case.clone(), e.name.label()),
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

/// The titlebar's open button: what was opened lately, over the dialog. With nothing to list,
/// or no native menus here, it goes straight to the dialog.
fn open_menu(s: &App, tx: &mut Tx) {
    let recent = s.recent.items().to_vec();
    if recent.is_empty() || !rune::popup_menu_supported() {
        return open_dialog(tx);
    }
    let items = recent.iter().enumerate().map(|(i, r)| {
        let item = rune::PopupItem::new(i.to_string(), r.title());
        item.symbol(if r.is_folder() { "folder" } else { "photo" })
    });
    let menu = rune::PopupMenu::new().item(rune::PopupItem::new("open", "Open…")).separator().items(items);
    tx.popup_menu(menu, OPEN_BUTTON, move |s: &mut App, id, tx| match id {
        Some("open") => open_dialog(tx),
        Some(i) => {
            if let Some(r) = i.parse().ok().and_then(|i: usize| recent.get(i)) {
                s.open_recent(r);
            }
        }
        None => {}
    });
}

const OPEN_BUTTON: &str = "open-button";

/// Over the whole window while folders or slides are held above it.
fn drop_hint(k: &Kit) -> El {
    let label = el().radius(8.0).fill(k.c.layer_03).px(14.0).py(8.0).child(text("Drop to open").font(k.ty.ui_medium).color(k.c.text_base));
    el().key("drop-hint")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(INSET)
        .fill(k.c.bg_deep.alpha(0.6))
        .child(col().w_full().h_full().center().justify_center().radius(FRAME_RADIUS).border(2.0, theme::accent(k)).child(k.elevate(label, &k.elevation.floating)))
        .inert()
}

/// The space under the titlebar: one raised frame, inset alike from the tab band, the sides and
/// the foot, holding the optional side columns and the main content (as OpenCode's window holds
/// its sidebar). Each column starts with a `TOOLBAR_H` row, so their tops line up.
pub(crate) fn shell(k: &Kit, left: Option<El>, main: El, right: Option<El>) -> El {
    let inside = row()
        .key("frame-clip")
        .w_full()
        .h_full()
        .min_h(0.0)
        .clip_rounded(FRAME_RADIUS)
        .children(left)
        .child(col().key("frame-main").grow(1.0).h_full().min_w(0.0).child(main))
        .children(right);
    let frame = col().key("frame").w_full().h_full().min_h(0.0).radius(FRAME_RADIUS).fill(k.c.bg_base).child(inside);
    row().key("body").w_full().grow(1.0).min_h(0.0).pt(INSET).px(INSET).pb(INSET).child(k.elevate(frame, &k.elevation.raised))
}

/// An empty state: one line, centred.
pub(crate) fn empty(k: &Kit, line: &str, action: Option<El>) -> El {
    col().w_full().h_full().center().justify_center().gap(14.0).child(text(line.to_string()).font(k.ty.body).color(k.c.text_muted)).children(action)
}
