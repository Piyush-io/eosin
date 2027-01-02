//! The column down the left, the same in the library and a viewer: what is chosen from (the
//! library's cases, or the case's slides), and at its foot the library and opening something.

use super::open_menu;
use crate::app::{App, Front};
use crate::icons;
use crate::keymap::Command;
use crate::theme::{INSET, RAIL_W, ROW_H, ROW_RADIUS, TOPBAR_H};
use rune::{Color, El, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

/// The list's heading: its name, and the menu a press opens to choose another.
pub struct Head {
    pub title: String,
    pub menu: Option<Menu>,
}

pub struct Menu {
    /// The heading's key: the menu opens at it.
    pub key: &'static str,
    pub help: &'static str,
    pub open: fn(&mut App, &mut Tx),
}

pub fn column(s: &App, k: &Kit, head: Head, list: impl IntoIterator<Item = El>) -> El {
    let top = row().key("rail-top").w_full().h(TOPBAR_H).items_center().justify_end().window_drag().child(toggle(s, k));
    col()
        .key("rail")
        .w(RAIL_W)
        .h_full()
        .px(INSET)
        .py(INSET)
        .child(top)
        .child(heading(k, head))
        .child(col().key("rail-list").w_full().grow(1.0).min_h(0.0).pt(8.0).gap(2.0).scroll(ScrollSpec::default()).children(list))
        .child(nav_row(k, "foot-library", &icons::LIBRARY, "Library", &s.keymap.label(Command::Library), s.front == Front::Library, |s, _| s.show(Front::Library)))
        .child(nav_row(k, "foot-open", &icons::OPEN, "Open", &s.keymap.label(Command::Open), false, |s, tx| open_menu(s, tx, "foot-open")))
}

/// Hides the column or brings it back; it sits over the column, and in the top row while that is hidden.
pub fn toggle(s: &App, k: &Kit) -> El {
    IconButton::new(&icons::SIDEBAR)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .help(s.keymap.tip("Hide or show the list", Command::List))
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.toggle_list();
            tx.instant();
        })
        .build(k)
        .key("rail-toggle")
}

/// The way back to the library, where there is no column with it: at the start of the top row.
pub fn to_library(s: &App, k: &Kit) -> El {
    top_button(k, "top-library", &icons::GRID, s.keymap.tip("Library", Command::Library), |s, _| s.show(Front::Library))
}

/// Opens something else, or again, where there is no column with Open: after the last tab.
pub fn add_tab(s: &App, k: &Kit) -> El {
    top_button(k, "top-open", &icons::PLUS, s.keymap.tip("Open", Command::Open), |s, tx| open_menu(s, tx, "top-open"))
}

fn top_button(k: &Kit, key: &'static str, glyph: &'static rune::Icon, help: String, go: fn(&mut App, &mut Tx)) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .help(help)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            go(s, tx);
            tx.instant();
        })
        .build(k)
        .key(key)
}

fn heading(k: &Kit, head: Head) -> El {
    let title = text(head.title).font(k.ty.ui_medium).color(k.c.text_base).truncate().grow(1.0).min_w(0.0);
    let r = row().w_full().h(ROW_H).px(8.0).gap(8.0).items_center().radius(ROW_RADIUS).child(title);
    match head.menu {
        Some(m) => r.key(m.key).role("button").help(m.help).hover(k.c.hover).on_press(m.open).child(icon(&icons::CHEVRON_DOWN, 16.0).color(k.c.icon_muted)),
        None => r.key("rail-head"),
    }
}

/// An entry of the list: `selected` is told by its fill alone.
pub fn entry(k: &Kit, selected: bool) -> El {
    row().role("button").w_full().items_center().radius(ROW_RADIUS).fill(if selected { k.c.layer_02 } else { Color::TRANSPARENT }).hover(k.c.hover)
}

/// A row of the column that goes somewhere, with its keys.
pub fn nav_row(k: &Kit, key: &'static str, glyph: &'static rune::Icon, label: &str, shortcut: &str, selected: bool, f: fn(&mut App, &mut Tx)) -> El {
    entry(k, selected)
        .key(key)
        .h(ROW_H)
        .px(8.0)
        .gap(10.0)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            f(s, tx);
            tx.instant();
        })
        .child(icon(glyph, 16.0).color(k.c.icon_muted))
        .child(text(label.to_string()).font(k.ty.ui).color(if selected { k.c.text_base } else { k.c.text_muted }).grow(1.0))
        .child(text(shortcut.to_string()).font(k.ty.small).color(k.c.text_faint))
}
