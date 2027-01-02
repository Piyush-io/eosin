//! The keyboard shortcuts' page: every command and its keys, from the key map's own table
//! ([`crate::keymap`]). A press on a command's keys waits for new ones, which `keys` hears.

use super::{Group, Row};
use crate::app::App;
use crate::icons;
use crate::keymap::{self, Entry, Taken, chord_label};
use crate::keys::Rebinding;
use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

const ROW_H: f32 = 40.0;
const KEYS_H: f32 = 28.0;
const KEYS_MIN_W: f32 = 88.0;

/// Keys that always do the same, at the end of a group.
const FIXED: [(&str, &str, &str); 2] = [("Go to", "Library, then each tab", "⌘1 to ⌘9"), ("Tools", "Back to panning", "Esc")];

/// The commands by group, each found by its name, its group's or its keys.
pub fn groups(s: &App, k: &Kit) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for e in keymap::entries() {
        if groups.last().is_none_or(|g| g.name != e.group) {
            groups.push(Group { name: e.group, rows: Vec::new() });
        }
        let labels = s.keymap.labels(e.command);
        let words = format!("{} {}", e.what, labels.join(" "));
        groups.last_mut().expect("a group").rows.push(Row { words, el: command_row(s, k, e, &labels) });
    }
    for (group, what, keys) in FIXED {
        if let Some(g) = groups.iter_mut().find(|g| g.name == group) {
            let el = line(k, what).child(text(keys).font(k.ty.small).color(k.c.text_faint));
            g.rows.push(Row { words: format!("{what} {keys}"), el });
        }
    }
    groups
}

/// Gives every command its own keys back; there once one was changed.
pub fn reset_all(s: &App, k: &Kit) -> Option<El> {
    s.keymap.any_changed().then(|| {
        Button::new("Reset all")
            .variant(ButtonVariant::Neutral)
            .on_press(|s: &mut App, tx: &mut Tx| {
                s.change_keys(|map| map.reset_all());
                tx.instant();
            })
            .build(k)
            .key("keys-reset")
    })
}

fn line(k: &Kit, what: &str) -> El {
    row().w_full().h(ROW_H).items_center().px(super::CARD_PAD).gap(8.0).child(text(what.to_string()).font(k.ty.ui).color(k.c.text_base).truncate().grow(1.0).min_w(0.0))
}

/// A command, its keys (a press waits for new ones), and the way back to its own; under it, what
/// it waits for.
fn command_row(s: &App, k: &Kit, e: &'static Entry, labels: &[String]) -> El {
    let c = &k.c;
    let command = e.command;
    let waiting = s.rebinding.as_ref().filter(|r| r.command == command);
    let (words, color) = match (waiting, labels) {
        (Some(_), _) => ("Press keys".to_string(), c.text_accent),
        (None, []) => ("Not set".to_string(), c.text_faint),
        (None, labels) => (labels.join("  or  "), c.text_base),
    };
    let keys = row()
        .key(format!("keys-{}", e.id))
        .role("button")
        .label(format!("{}: {words}", e.what))
        .h(KEYS_H)
        .min_w(KEYS_MIN_W)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(if waiting.is_some() { c.layer_03 } else { c.layer_02 })
        .hover(c.layer_03)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.rebind(command);
            tx.instant();
        })
        .child(text(words).font(k.ty.small).color(color));
    let reset = s.keymap.is_changed(command).then(|| {
        IconButton::new(&icons::UNDO)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .help("Reset")
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.change_keys(|map| map.reset(command));
                tx.instant();
            })
            .build(k)
            .key(format!("undo-{}", e.id))
    });
    col()
        .key(format!("keys-row-{}", e.id))
        .w_full()
        .child(line(k, e.what).children(reset).child(keys))
        .children(waiting.map(|r| note(k, r)))
}

/// What a command waits for: new keys, or whether to take the ones another has.
fn note(k: &Kit, r: &Rebinding) -> El {
    let words = match &r.refused {
        None => "Esc to cancel, ⌫ to leave it without keys".to_string(),
        Some((chord, Taken::By(other))) => format!("{} is used by “{}”", chord_label(chord), other.entry().what),
        Some((chord, Taken::Fixed(what))) => format!("{} {what}. Press other keys", chord_label(chord)),
    };
    let button = |key: &str, label: &str, variant, f: fn(&mut App)| {
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                f(s);
                tx.instant();
            })
            .build(k)
            .key(key.to_string())
    };
    let choice = matches!(r.refused, Some((_, Taken::By(_)))).then(|| {
        [button("keys-cancel", "Cancel", ButtonVariant::GhostMuted, |s| s.rebinding = None), button("keys-replace", "Replace", ButtonVariant::Neutral, App::replace_keys)]
    });
    row()
        .key("keys-note")
        .role("status")
        .w_full()
        .h(32.0)
        .px(super::CARD_PAD)
        .pb(8.0)
        .items_center()
        .gap(6.0)
        .child(text(words).font(k.ty.small).color(k.c.text_muted).truncate().grow(1.0).min_w(0.0))
        .children(choice.into_iter().flatten())
}
