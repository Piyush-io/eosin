//! The keyboard shortcuts sheet (`?`): every key the viewer answers, grouped, from the key map's
//! own table ([`crate::keys::sheet`]) so the sheet and the keys can't drift apart.

use crate::app::App;
use crate::keys::Shortcut;
use rune::{El, col, el, row, text};
use rune_kit::{Dialog, Kit};

const WIDTH: f32 = 620.0;
const COLUMN_GAP: f32 = 28.0;

/// Adds the sheet to the window's overlay `layer` while it is open.
pub fn sheet(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let groups = crate::keys::sheet();
    // Two columns, the groups split where the rows are about even.
    let rows = |g: &[(&str, Vec<Shortcut>)]| g.iter().map(|(_, items)| items.len() + 2).sum::<usize>();
    let split = (1..groups.len()).min_by_key(|&i| rows(&groups[..i]).abs_diff(rows(&groups[i..]))).unwrap_or(groups.len());
    let column = |part: &[(&'static str, Vec<Shortcut>)], key: &str| col().key(key.to_string()).grow(1.0).min_w(0.0).gap(18.0).children(part.iter().map(|(name, items)| group(k, name, items)));
    let body = row().w_full().gap(COLUMN_GAP).px(20.0).pt(4.0).pb(20.0).child(column(&groups[..split], "keys-left")).child(column(&groups[split..], "keys-right"));
    Dialog::new("keys", "Keyboard shortcuts")
        .open(s.show_keys)
        .width(WIDTH)
        .fit()
        .click_outside(true)
        .on_close(|s: &mut App| s.show_keys = false)
        .child(body)
        .build(k, layer);
}

fn group(k: &Kit, name: &str, items: &[Shortcut]) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(name.to_string()).font(k.ty.small_medium).color(k.c.text_faint))
        .children(items.iter().map(|(keys, what)| {
            row()
                .w_full()
                .h(24.0)
                .items_center()
                .gap(12.0)
                .child(text(what.to_string()).font(k.ty.small).color(k.c.text_base).truncate().grow(1.0).min_w(0.0))
                .child(row().gap(4.0).children(keys.iter().map(|key| keycap(k, key))))
        }))
}

fn keycap(k: &Kit, key: &str) -> El {
    el().h(20.0).min_w(20.0).px(6.0).radius(4.0).fill(k.c.layer_03).center().child(text(key.to_string()).font(k.ty.small).color(k.c.text_muted))
}
