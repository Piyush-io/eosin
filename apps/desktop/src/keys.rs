//! The keyboard: one window-wide map, heard before anything focused. What the keys run, and how a
//! reader changes them, is `keymap`; the settings (⌘,) list them and take the new ones. While a
//! text field has focus (an observation, a question to the copilot) only shortcuts with ⌘ or ⌃
//! are taken from it.
//!
//! A few keys are always the same: ⌘1 the library, ⌘2… a tab, ⌘9 the last; Esc lets go of what
//! is measured, counted or picked, then goes back to panning. Voice (Hex): hold V to ask the
//! copilot, hold O to dictate an observation; release to send, Esc to drop it.

use crate::app::{App, Front, MAG_KEYS, Panel, SettingsPage, Tool};
use crate::keymap::{Command, Place, Taken, chord_of};
use crate::voice::Purpose;
use rune::{Chord, Key, KeyEvent, Mods, Tx};
use wsi_control::archive;

/// A command in the settings waiting for its new keys.
pub struct Rebinding {
    pub command: Command,
    /// The last keys pressed, and why they weren't taken.
    pub refused: Option<(Chord, Taken)>,
}

impl App {
    /// Opens the settings at `page`, the cursor in the search.
    pub fn open_settings(&mut self, page: SettingsPage, tx: &mut Tx) {
        self.show_page(page);
        tx.focus_when_shown(crate::view::settings::SEARCH, false);
    }

    /// Goes to a page of the settings; what was searched for is done with.
    pub fn show_page(&mut self, page: SettingsPage) {
        self.close_settings();
        self.settings = Some(page);
    }

    pub fn close_settings(&mut self) {
        self.settings = None;
        self.settings_search.clear();
        self.rebinding = None;
    }

    /// Waits for the command's new keys.
    pub fn rebind(&mut self, command: Command) {
        self.rebinding = Some(Rebinding { command, refused: None });
    }

    /// Takes the keys last pressed from the command that has them.
    pub fn replace_keys(&mut self) {
        if let Some(Rebinding { command, refused: Some((chord, Taken::By(_))) }) = self.rebinding {
            self.change_keys(|map| map.set(command, &[chord]));
        }
    }

    /// Changes the keys; they hold until Eosin quits if they can't be saved.
    pub fn change_keys(&mut self, change: impl FnOnce(&mut crate::keymap::Keymap) -> std::io::Result<()>) {
        self.rebinding = None;
        if let Err(e) = change(&mut self.keymap) {
            self.notify(format!("Couldn't save the shortcuts: {e}"));
        }
    }
}

pub fn dispatch(s: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.rebinding.is_some() {
        take_keys(s, e, tx);
        tx.instant();
        return true;
    }
    let command = s.keymap.command(e, tx);
    // The settings close on Esc, their own keys and ⌘W; other keys go to them, not to the view
    // underneath.
    if s.settings.is_some() {
        let typed = tx.text_focused() && !(e.mods.cmd || e.mods.ctrl || e.mods.logo);
        let close = e.key == Key::Escape || !typed && matches!(command, Some(Command::Settings | Command::Shortcuts | Command::CloseTab));
        if close {
            s.close_settings();
            tx.instant();
        }
        return close;
    }
    // As browsers number their tabs: ⌘1 the library, ⌘2… the viewers, ⌘9 the last.
    if let Key::Command(d @ '1'..='9') = e.key {
        s.show_place((d != '9').then(|| d as usize - '1' as usize));
        tx.instant();
        return true;
    }
    // Esc drops a dictation in progress first, wherever focus is.
    if e.key == Key::Escape && s.voice.cancel() {
        tx.instant();
        return true;
    }
    let m = e.mods;
    if tx.text_focused() && !(m.cmd || m.ctrl || m.logo) {
        return false;
    }
    let handled = match command {
        Some(c) => run(s, c, tx),
        None => m == Mods::NONE && fixed_key(s, e),
    };
    if handled {
        s.layer.input();
        if s.tab().is_some() {
            s.refresh();
        }
        tx.instant();
    }
    handled
}

/// A key pressed while a command waits for one: Esc leaves it as it was, Backspace leaves it
/// without keys, and Return takes the ones another command has, once asked.
fn take_keys(s: &mut App, e: &KeyEvent, tx: &Tx) {
    // A held key isn't pressed again.
    if tx.key_repeat() {
        return;
    }
    let Some(r) = &s.rebinding else { return };
    let command = r.command;
    if e.mods == Mods::NONE {
        match e.key {
            Key::Escape => return s.rebinding = None,
            Key::Backspace | Key::Delete => return s.change_keys(|map| map.set(command, &[])),
            Key::Enter if matches!(r.refused, Some((_, Taken::By(_)))) => return s.replace_keys(),
            _ => {}
        }
    }
    let Some(chord) = chord_of(e, tx.key_base()) else { return };
    match s.keymap.taken(command, &chord) {
        Some(why) => s.rebinding = Some(Rebinding { command, refused: Some((chord, why)) }),
        // Its own keys, pressed again: all of them stay.
        _ if s.keymap.keys(command).contains(&chord) => s.rebinding = None,
        _ => s.change_keys(|map| map.set(command, &[chord])),
    }
}

/// Runs a command where it works; false where it doesn't.
fn run(s: &mut App, command: Command, tx: &mut Tx) -> bool {
    let viewer = matches!(s.front, Front::Viewer(_));
    if match command.entry().place {
        Place::Anywhere => false,
        Place::Library => viewer,
        Place::Viewer => !viewer,
    } {
        return false;
    }
    match command {
        Command::PreviousSlide => step(s, viewer, 0, -1),
        Command::NextSlide => step(s, viewer, 0, 1),
        Command::PreviousCase => step(s, viewer, -1, 0),
        Command::NextCase => step(s, viewer, 1, 0),
        Command::FirstSlide if viewer => s.step_to_end(false),
        Command::FirstSlide => s.select_end(false),
        Command::LastSlide if viewer => s.step_to_end(true),
        Command::LastSlide => s.select_end(true),
        Command::OpenSelected => open_selected(s),
        Command::Library => s.show(Front::Library),
        Command::PreviousTab => s.cycle_tab(true),
        Command::NextTab => s.cycle_tab(false),
        Command::Open => crate::view::open_dialog(tx),
        // Taken in the library too, where there is no tab: the window stays open.
        Command::CloseTab => {
            if let Front::Viewer(i) = s.front {
                s.close_tab(i);
            }
        }
        Command::Magnify(i) => s.magnify_to(MAG_KEYS[i]),
        Command::Fit => s.fit(),
        Command::ZoomIn => zoom_centre(s, 2f64.sqrt()),
        Command::ZoomOut => zoom_centre(s, 1.0 / 2f64.sqrt()),
        Command::Minimap => s.choose(|p| p.minimap = !p.minimap),
        Command::List => s.toggle_list(),
        // As Figma's ⌘\ hides its panels: the slide alone.
        Command::Sides => s.toggle_sides(),
        Command::Export => crate::export::export_dialog(s, tx),
        Command::Readout => s.show_debug = !s.show_debug,
        Command::Compare => s.add_pane(),
        Command::RemovePane => {
            if let Some(f) = s.tab().map(|t| t.focus) {
                s.close_pane(f);
            }
        }
        Command::Link => s.toggle_link(),
        Command::Measure => s.toggle_tool(Tool::Ruler),
        Command::CountCells => s.toggle_tool(Tool::Count),
        Command::MarkFinding => s.toggle_tool(Tool::Mark),
        Command::OutlineRegion => s.toggle_tool(Tool::Box),
        Command::NextInk => s.ink = (s.ink + 1) % crate::annotations::PALETTE.len(),
        Command::Info => s.toggle_panel(Panel::Info),
        Command::Display => s.toggle_panel(Panel::Display),
        Command::Findings => s.toggle_panel(Panel::Annotations),
        Command::Ask => s.open_panel(Panel::Ask),
        Command::Settings => s.open_settings(SettingsPage::General, tx),
        Command::Shortcuts => s.open_settings(SettingsPage::Shortcuts, tx),
    }
    true
}

/// The keys no command has: Esc, and the two held to talk.
fn fixed_key(s: &mut App, e: &KeyEvent) -> bool {
    let viewer = matches!(s.front, Front::Viewer(_));
    match &e.key {
        Key::Escape if !viewer => s.picked.clear(),
        Key::Escape => {
            if !s.clear_figures() && s.tool != Tool::Pan {
                s.tool = Tool::Pan;
            }
        }
        Key::Text(t) if viewer => match t.to_lowercase().as_str() {
            "o" if archive::FINDINGS => hold(s, Purpose::Observe),
            "v" if archive::ASK => hold(s, Purpose::Ask),
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// Moves by cases or slides: the slide shown in a viewer, the selection in the library.
fn step(s: &mut App, viewer: bool, cases: isize, slides: isize) {
    if viewer {
        s.step_slide(cases, slides);
    } else {
        s.move_selection(cases, slides);
    }
}

/// Opens the library's selected slide (or brings forward its tab).
fn open_selected(s: &mut App) {
    if let Some(path) = s.entry(s.sel).map(|e| e.path.clone()) {
        s.open_slide(&path);
    }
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
