//! The keyboard: one window-wide map, heard before anything focused. While a text field has focus
//! (an observation, a question to the copilot) only ⌘ shortcuts and Esc are taken from it.
//!
//! Anywhere: ? lists the shortcuts ([`sheet`]); ⌘1 the library, ⌘2… a tab, ⌘9 the last;
//! ⌘⇧[ ⌘⇧] the previous or next tab; ⌘↑ back to the library.
//! Library: ↑↓ slides, ←→ (or Page Up/Down) cases, Home/End the first or last slide, Return or
//! ⌘↓ opens (or brings forward the slide's tab). Viewer: ↑↓ the case's slides, ←→ cases,
//! Home/End the first or last slide, 1–5 for
//! 2.5x to 40x, 0 fits, +/- zoom; tools R measure, T count cells, A mark, B box (Esc back to panning), K the
//! next marker colour; panels I info, ⇧C display (brightness, contrast…), N findings, / copilot;
//! C adds a compare pane, X closes one, L links, M minimap, S slide rail, D debug, E export.
//! Voice (Hex): hold V to ask the copilot, hold O to dictate an observation; release to send,
//! Esc to drop it.
//! ⌘O opens a folder, ⌘L shows the library, ⌘W closes the tab, ⌃Tab cycles tabs.

use crate::app::{App, Front, MAG_KEYS, Panel, Tool};
use crate::voice::Purpose;
use rune::{Key, KeyEvent, Tx};
use wsi_control::archive;

/// One shortcut on the sheet: its keys (alternatives side by side) and what it does.
pub type Shortcut = (&'static [&'static str], &'static str);

/// The keyboard shortcuts sheet (`?`): the keys this map handles, in groups. Archived parts'
/// keys are left out.
pub fn sheet() -> Vec<(&'static str, Vec<Shortcut>)> {
    let go: Vec<Shortcut> = vec![
        (&["↑", "↓"], "Previous or next slide of the case"),
        (&["←", "→"], "Previous or next case"),
        (&["Home", "End"], "First or last slide of the case"),
        (&["↩", "⌘↓"], "Open the selected slide"),
        (&["⌘↑"], "Back to the library"),
        (&["⌘1–⌘9"], "The library, then each tab (⌘9 the last)"),
        (&["⌘⇧[", "⌘⇧]"], "Previous or next tab"),
        (&["⌘O"], "Open a folder or slides"),
        (&["⌘W"], "Close the tab"),
    ];
    let view: Vec<Shortcut> = vec![
        (&["1–5"], "2.5x, 5x, 10x, 20x, 40x"),
        (&["0"], "Fit the slide"),
        (&["+", "−"], "Zoom in or out"),
        (&["M"], "Minimap"),
        (&["S"], "Slide list"),
        (&["⌘\\"], "Hide or show both side panels"),
        (&["E"], "Export the view"),
    ];
    let compare: Vec<Shortcut> = vec![(&["C"], "Add the case's next slide"), (&["X"], "Remove the slide in focus"), (&["L"], "Link or unlink the slides")];
    let mut tools: Vec<Shortcut> = vec![(&["R"], "Measure"), (&["T"], "Count cells"), (&["Esc"], "Back to panning")];
    if archive::FINDINGS {
        tools.extend([(&["A"][..], "Mark a finding"), (&["B"], "Outline a region"), (&["K"], "Next marker colour")]);
    }
    let mut panels: Vec<Shortcut> = vec![(&["I"], "Slide info"), (&["⇧C"], "Display")];
    if archive::FINDINGS {
        panels.push((&["N"], "Findings"));
    }
    if archive::ASK {
        panels.push((&["/"], "Ask"));
    }
    panels.push((&["?"], "This list"));
    vec![("Go to", go), ("View", view), ("Compare", compare), ("Tools", tools), ("Panels", panels)]
}

pub fn dispatch(s: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    let m = e.mods;
    let text = match &e.key {
        Key::Text(t) => Some(t.to_lowercase()),
        _ => None,
    };
    let ch = text.as_deref();
    // The shortcuts sheet takes Esc and ? to close; other keys go to it, not the view under it.
    if s.show_keys {
        let close = e.key == Key::Escape || ch == Some("?");
        if close {
            s.show_keys = false;
            tx.instant();
        }
        return close;
    }
    // Window-wide, with ⌘ (ctrl off macOS).
    if let Key::Command(c) = e.key {
        let handled = match c.to_ascii_lowercase() {
            'o' => {
                crate::view::open_dialog(tx);
                true
            }
            'l' => {
                s.show(Front::Library);
                true
            }
            'w' => {
                if let Front::Viewer(i) = s.front {
                    s.close_tab(i);
                }
                true
            }
            // As browsers number their tabs: ⌘1 the library, ⌘2… the viewers, ⌘9 the last.
            d @ '1'..='8' => {
                s.show_place(Some(d as usize - '1' as usize));
                true
            }
            '9' => {
                s.show_place(None);
                true
            }
            // As Figma's ⌘\ hides its panels: the slide alone.
            '\\' if s.tab().is_some() => {
                s.toggle_sides();
                true
            }
            // ⌘⇧[ and ⌘⇧], as Safari and Chrome step through tabs.
            '[' | '{' if m.shift => {
                s.cycle_tab(true);
                true
            }
            ']' | '}' if m.shift => {
                s.cycle_tab(false);
                true
            }
            _ => false,
        };
        if handled {
            tx.instant();
        }
        return handled;
    }
    if m.ctrl && e.key == Key::Tab {
        s.cycle_tab(m.shift);
        tx.instant();
        return true;
    }
    // ⌘↑ goes up to the library, as Finder goes to the enclosing folder (the slide stays
    // selected there); ⌘↓ opens the selected slide, as Finder opens.
    if m.cmd && !m.shift && !m.alt {
        let handled = match (e.key.clone(), s.front) {
            (Key::Up, Front::Viewer(_)) => {
                s.show(Front::Library);
                true
            }
            (Key::Down, Front::Library) => open_selected(s),
            _ => false,
        };
        if handled {
            tx.instant();
        }
        return handled;
    }
    if m.cmd || m.ctrl || m.logo {
        return false;
    }
    // Esc drops a dictation in progress first, wherever focus is.
    if e.key == Key::Escape && s.voice.cancel() {
        tx.instant();
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    if ch == Some("?") {
        s.show_keys = true;
        tx.instant();
        return true;
    }
    let handled = match s.front {
        Front::Library => library_key(s, e, ch),
        Front::Viewer(_) => viewer_key(s, e, ch, tx),
    };
    if handled {
        s.layer.input();
        tx.instant();
    }
    handled
}

fn library_key(s: &mut App, e: &KeyEvent, _ch: Option<&str>) -> bool {
    match e.key {
        Key::Up => s.move_selection(0, -1),
        Key::Down => s.move_selection(0, 1),
        Key::Left | Key::PageUp => s.move_selection(-1, 0),
        Key::Right | Key::PageDown => s.move_selection(1, 0),
        Key::Home => s.select_end(false),
        Key::End => s.select_end(true),
        Key::Enter => return open_selected(s),
        Key::Escape => s.picked.clear(),
        _ => return false,
    }
    true
}

/// Opens the library's selected slide (or brings forward its tab). Always handled.
fn open_selected(s: &mut App) -> bool {
    if let Some(path) = s.entry(s.sel).map(|e| e.path.clone()) {
        s.open_slide(&path);
    }
    true
}

fn viewer_key(s: &mut App, e: &KeyEvent, ch: Option<&str>, tx: &mut Tx) -> bool {
    match e.key {
        Key::Up => s.step_slide(0, -1),
        Key::Down => s.step_slide(0, 1),
        Key::Left | Key::PageUp => s.step_slide(-1, 0),
        Key::Right | Key::PageDown => s.step_slide(1, 0),
        Key::Home => s.step_to_end(false),
        Key::End => s.step_to_end(true),
        Key::Escape => {
            if !s.clear_figures() && s.tool != Tool::Pan {
                s.tool = Tool::Pan;
            }
        }
        Key::Text(_) => match ch {
            Some(d @ ("1" | "2" | "3" | "4" | "5")) => {
                let i: usize = d.parse::<usize>().expect("a digit") - 1;
                s.magnify_to(MAG_KEYS[i]);
            }
            Some("0") => s.fit(),
            Some("=" | "+") => zoom_centre(s, 2f64.sqrt()),
            Some("-" | "_") => zoom_centre(s, 1.0 / 2f64.sqrt()),
            Some("r") => s.toggle_tool(Tool::Ruler),
            Some("t") => s.toggle_tool(Tool::Count),
            Some("a") if Tool::Mark.available() => s.toggle_tool(Tool::Mark),
            Some("b") if Tool::Box.available() => s.toggle_tool(Tool::Box),
            Some("k") if archive::FINDINGS => s.ink = (s.ink + 1) % crate::annotations::PALETTE.len(),
            Some("c") if e.mods.shift => s.toggle_panel(Panel::Display),
            Some("c") => s.add_pane(),
            Some("n") if Panel::Annotations.available() => s.toggle_panel(Panel::Annotations),
            Some("x") => {
                if let Some(t) = s.tab() {
                    let f = t.focus;
                    s.close_pane(f);
                }
            }
            Some("l") => s.toggle_link(),
            Some("m") => s.show_minimap = !s.show_minimap,
            Some("i") => s.toggle_panel(Panel::Info),
            Some("s") => s.show_rail = !s.show_rail,
            Some("d") => s.show_debug = !s.show_debug,
            Some("e") => crate::export::export_dialog(s, tx),
            Some("o") if archive::FINDINGS => hold(s, Purpose::Observe),
            Some("v") if archive::ASK => hold(s, Purpose::Ask),
            Some("/") if Panel::Ask.available() => s.open_panel(Panel::Ask),
            _ => return false,
        },
        _ => return false,
    }
    s.refresh();
    true
}

/// Holding V or O records through Hex until the key comes up.
fn hold(s: &mut App, purpose: Purpose) {
    match purpose {
        Purpose::Ask => s.open_panel(Panel::Ask),
        // The note belongs to the view it was begun at.
        Purpose::Observe if s.voice.state == crate::voice::State::Idle => s.dictated_at = s.view_now(),
        Purpose::Observe => {}
    }
    if let Err(e) = s.voice.hold(purpose) {
        s.notify(e);
    }
}

/// A key came up: releasing V or O ends the dictation it started.
pub fn release(s: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    let Key::Text(t) = &e.key else { return false };
    let purpose = match t.to_lowercase().as_str() {
        "v" => Purpose::Ask,
        "o" => Purpose::Observe,
        _ => return false,
    };
    if s.voice.state != crate::voice::State::Recording(purpose) {
        return false;
    }
    s.voice.release();
    tx.instant();
    true
}

fn zoom_centre(s: &mut App, factor: f64) {
    let Some(t) = s.tab() else { return };
    let (i, view) = (t.focus, t.focused().view);
    s.zoom(i, factor, [view[0] * 0.5, view[1] * 0.5], false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_names_each_key_once() {
        let mut seen = std::collections::HashSet::new();
        for (group, items) in sheet() {
            assert!(!items.is_empty(), "{group}");
            for (keys, what) in items {
                for k in keys {
                    assert!(seen.insert(*k), "{k} twice (again for {what:?})");
                }
            }
        }
        // Archived parts' keys stay off it.
        assert_eq!(seen.contains("A"), archive::FINDINGS);
        assert_eq!(seen.contains("/"), archive::ASK);
    }
}
