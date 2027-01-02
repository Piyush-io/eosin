//! Settings (⌘,): a screen of its own over the window, its pages down the left and the open one
//! beside them as cards of rows. The search finds rows on every page. The library or the slides
//! stay built underneath, as they were.

mod shortcuts;

use super::{library, rail};
use crate::app::{App, SettingsPage as Page};
use crate::icons;
use crate::prefs::Theme;
use crate::theme::TITLEBAR_H;
use crate::update::Status;
use rune::{El, Icon, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Kit, SegmentedControl, Switch, TextInput};
use wsi_slide::cache;

/// The search field: the settings open with the cursor in it.
pub const SEARCH: &str = "settings-search";

const NAV_W: f32 = 200.0;
const GAP: f32 = 36.0;
const PAGE_W: f32 = 620.0;
const MARGIN: f32 = 24.0;
const ROW_MIN_H: f32 = 64.0;
pub(super) const CARD_PAD: f32 = 16.0;

/// Rows under one name, on one card.
pub(super) struct Group {
    pub name: &'static str,
    pub rows: Vec<Row>,
}

pub(super) struct Row {
    /// What the search finds it by, besides the group's name.
    pub words: String,
    pub el: El,
}

impl Page {
    const ALL: [Page; 4] = [Page::General, Page::Appearance, Page::Shortcuts, Page::About];

    fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::Shortcuts => "Shortcuts",
            Page::About => "About",
        }
    }

    fn icon(self) -> &'static Icon {
        match self {
            Page::General => &icons::DISPLAY,
            Page::Appearance => &icons::APPEARANCE,
            Page::Shortcuts => &icons::KEYBOARD,
            Page::About => &icons::INFO,
        }
    }

    fn groups(self, s: &App, k: &Kit) -> Vec<Group> {
        match self {
            Page::General => general(s, k),
            Page::Appearance => appearance(s, k),
            Page::Shortcuts => shortcuts::groups(s, k),
            Page::About => Vec::new(),
        }
    }
}

/// The screen, over everything but messages.
pub fn screen(s: &App, k: &Kit) -> Option<El> {
    let page = s.settings?;
    let body = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        // The pages and the open one are centred together; the scroll reaches the window's edge.
        .child(el().grow(1.0).min_w(MARGIN))
        .child(nav(s, k, page))
        .child(el().w(GAP))
        .child(content(s, k, page).grow(1.0).flex_basis(PAGE_W).min_w(0.0));
    let screen = col().key("settings").role("region").label("Settings").absolute(0.0, 0.0).w_full().h_full().fill(k.c.bg_base);
    Some(screen.child(row().w_full().h(TITLEBAR_H).window_drag()).child(body))
}

fn nav(s: &App, k: &Kit, open: Page) -> El {
    let searching = !wanted(s).is_empty();
    let search = TextInput::new(&s.settings_search).label("Search settings").placeholder("Search").leading_icon(&icons::SEARCH).width(None).on_edit(|s: &mut App| &mut s.settings_search);
    let search = if searching { search.clear_button() } else { search };
    let go = |page: Page| -> fn(&mut App, &mut Tx) {
        match page {
            Page::General => |s, _| s.show_page(Page::General),
            Page::Appearance => |s, _| s.show_page(Page::Appearance),
            Page::Shortcuts => |s, _| s.show_page(Page::Shortcuts),
            Page::About => |s, _| s.show_page(Page::About),
        }
    };
    let key = |page: Page| match page {
        Page::General => "settings-general",
        Page::Appearance => "settings-appearance",
        Page::Shortcuts => "settings-shortcuts",
        Page::About => "settings-about",
    };
    col()
        .key("settings-pages")
        .w(NAV_W)
        
        .h_full()
        .pt(MARGIN)
        .gap(2.0)
        .child(rail::nav_row(k, "settings-back", &icons::BACK, "Back", "Esc", false, |s, _| s.close_settings()))
        .child(el().h(14.0))
        .child(search.build(k).key(SEARCH).w_full())
        .child(el().h(14.0))
        .children(Page::ALL.map(|p| rail::nav_row(k, key(p), p.icon(), p.title(), "", p == open && !searching, go(p))))
}

fn wanted(s: &App) -> String {
    s.settings_search.text.trim().to_lowercase()
}

fn content(s: &App, k: &Kit, page: Page) -> El {
    let wanted = wanted(s);
    let body = if !wanted.is_empty() {
        let mut groups: Vec<Group> = Page::ALL.into_iter().flat_map(|p| p.groups(s, k)).collect();
        for g in &mut groups {
            let all = g.name.to_lowercase().contains(&wanted);
            g.rows.retain(|r| all || r.words.to_lowercase().contains(&wanted));
        }
        groups.retain(|g| !g.rows.is_empty());
        let nothing = groups.is_empty().then(|| text("Nothing found").font(k.ty.ui).color(k.c.text_muted));
        head(k, "Search", None).children(nothing).children(groups.into_iter().map(|g| card(k, g)))
    } else if page == Page::About {
        about(k)
    } else {
        let action = if page == Page::Shortcuts { shortcuts::reset_all(s, k) } else { None };
        head(k, page.title(), action).children(page.groups(s, k).into_iter().map(|g| card(k, g)))
    };
    // A page of its own each: one's scroll isn't another's.
    let key = if wanted.is_empty() { page.title() } else { "Search" };
    col().key(format!("settings-page-{key}")).h_full().scroll(ScrollSpec::default()).child(body.w_full().max_w(PAGE_W + MARGIN).pr(MARGIN).pt(MARGIN).pb(48.0))
}

/// A page's title, what acts on all of it, and room for its cards.
fn head(k: &Kit, title: &str, action: Option<El>) -> El {
    let font = TextStyle { size: 18.0, ..k.ty.ui_medium }.lh(32.0);
    let title = text(title.to_string()).font(font).color(k.c.text_base).grow(1.0);
    col().gap(28.0).child(row().w_full().h(32.0).items_center().child(title).children(action))
}

fn card(k: &Kit, g: Group) -> El {
    let rows = col().w_full().py(6.0).radius(10.0).fill(k.c.layer_01).children(g.rows.into_iter().map(|r| r.el));
    col().key(format!("settings-{}", g.name)).w_full().gap(10.0).child(text(g.name).font(k.ty.ui_medium).color(k.c.text_base)).child(rows)
}

/// A setting: its name, what it does, and its control at the end.
fn setting(k: &Kit, title: &str, about: impl Into<String>, control: El) -> Row {
    let about = about.into();
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(title.to_string()).font(k.ty.ui_medium).color(k.c.text_base))
        .child(text(about.clone()).font(k.ty.ui).color(k.c.text_muted).wrap());
    Row { words: format!("{title} {about}"), el: row().w_full().min_h(ROW_MIN_H).px(CARD_PAD).py(10.0).gap(24.0).items_center().child(words).child(control) }
}

fn switch(k: &Kit, key: &str, label: &str, on: bool, flip: fn(&mut crate::prefs::Prefs)) -> El {
    Switch::new(on)
        .web()
        .flat()
        .track_on_color(k.c.bg_accent)
        .label(label)
        .hide_label()
        .key(key)
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            s.choose(flip);
            tx.instant();
        })
        .build(k)
}

fn button(k: &Kit, key: &str, label: &str, disabled: bool, f: fn(&mut App, &mut Tx)) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .disabled(disabled)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            f(s, tx);
            tx.instant();
        })
        .build(k)
        .key(key.to_string())
}

fn general(s: &App, k: &Kit) -> Vec<Group> {
    let p = s.prefs.get();
    let (size, none) = match &s.disk_cache {
        Some((sum, _)) if sum.entries == 0 => ("None kept".into(), true),
        Some((sum, _)) => (format!("{} of {}", cache::show_size(sum.bytes), cache::show_size(sum.budget)), false),
        None => ("Counting…".into(), true),
    };
    let days = cache::max_age().as_secs() / 86_400;
    let version = env!("CARGO_PKG_VERSION");
    let (said, act, busy): (String, &str, bool) = match s.updater.status() {
        Status::Off => (format!("Eosin {version}. Updates are off in this copy"), "Check now", true),
        Status::Idle => (format!("Eosin {version}"), "Check now", false),
        Status::Checking => (format!("Eosin {version}"), "Checking…", true),
        Status::Downloading { version, .. } => (format!("Eosin {version} is downloading"), "Downloading…", true),
        Status::Ready(v) => (format!("Eosin {v} is ready"), "Restart to update", false),
        Status::Download(v) => (format!("Eosin {v} is out"), "Download", false),
        Status::Installing(v) => (format!("Installing Eosin {v}"), "Restarting…", true),
    };
    let ready = matches!(s.updater.status(), Status::Ready(_) | Status::Download(_));
    let update = button(k, "settings-check", act, busy, if ready { |s, _| s.updater.install() } else { crate::app::check_for_updates });
    vec![
        Group {
            name: "Slides",
            rows: vec![
                setting(k, "Prepare slides ahead", "Get every slide in a folder ready, not only the ones you open", switch(k, "prefer-prepare", "Prepare slides ahead", p.prepare, |p| p.prepare = !p.prepare)),
                setting(
                    k,
                    "Prepared slides",
                    format!("{size}. Removed after {days} days without use"),
                    button(k, "settings-clear", "Clear", none, |s, _| s.services.clear_cache()),
                ),
            ],
        },
        Group {
            name: "Updates",
            rows: vec![
                setting(k, "Check for updates automatically", "When Eosin starts and every 5 minutes", switch(k, "prefer-check", "Check for updates automatically", p.check_updates, |p| p.check_updates = !p.check_updates)),
                setting(k, "Install updates on quit", "The next start is the new version", switch(k, "prefer-quit", "Install updates on quit", p.install_on_quit, |p| p.install_on_quit = !p.install_on_quit)),
                setting(k, "Check for updates", said, update),
            ],
        },
        Group { name: "Agents", rows: vec![setting(k, "Set up agents", "Let coding agents on this Mac open and move through slides", button(k, "settings-agents", "Set up", false, crate::app::set_up_agents))] },
    ]
}

fn appearance(s: &App, k: &Kit) -> Vec<Group> {
    let p = s.prefs.get();
    let at = Theme::ALL.iter().position(|t| *t == p.theme).expect("a theme");
    let themes = SegmentedControl::new(&Theme::ALL.map(Theme::title), Some(at))
        .segment_active_fill(at, k.c.layer_03)
        .label("Theme")
        .key("prefer-theme")
        .fit()
        .flat()
        .on_pick(|s: &mut App, i, tx: &mut Tx| {
            s.choose(|p| p.theme = Theme::ALL[i]);
            tx.set_color_scheme(Theme::ALL[i].scheme());
            tx.instant();
        })
        .build(k);
    vec![
        Group { name: "Window", rows: vec![setting(k, "Theme", "Light, dark, or as your Mac is", themes)] },
        Group { name: "Slide", rows: vec![setting(k, "Minimap", "The whole slide in a corner, and where you are on it", switch(k, "prefer-minimap", "Minimap", p.minimap, |p| p.minimap = !p.minimap))] },
    ]
}

const SITE: &str = "https://geteosin.vercel.app";
const SOURCE: &str = "https://github.com/Piyush-io/eosin";

const CREDITS: [&str; 4] = [
    "Released under the MIT License",
    "Reads slides with OpenSlide (LGPL 2.1)",
    "Icons by OpenCode and Keyline Icons (MIT)",
    "Name drawn from Covered By Your Grace by Kimberly Geswein (OFL 1.1)",
];

fn about(k: &Kit) -> El {
    let c = &k.c;
    let line = |t: String, color| text(t).font(k.ty.ui).color(color);
    let link = |key: &str, label: &str, url: &'static str| {
        text(label.to_string()).font(k.ty.ui).color(c.text_accent).key(key.to_string()).role("link").cursor(rune::Cursor::Pointer).on_press(move |s: &mut App, tx: &mut Tx| {
            if let Err(e) = tx.open_url(url) {
                s.notify(format!("Couldn't open {url}: {e}"));
            }
        })
    };
    col()
        .items_center()
        .gap(20.0)
        .child(el().h(40.0))
        .child(library::wordmark(k))
        .child(line(format!("Version {}", env!("CARGO_PKG_VERSION")), c.text_base))
        .child(line("A research build. Not a medical device, and not for diagnosis.".into(), c.text_muted))
        .child(row().gap(20.0).child(link("about-site", "Website", SITE)).child(link("about-source", "Source code", SOURCE)))
        .child(col().pt(12.0).items_center().gap(6.0).children(CREDITS.map(|t| line(t.into(), c.text_faint))))
}
