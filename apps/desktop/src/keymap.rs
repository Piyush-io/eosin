//! The commands keys run, and the keys that run them: each command's own, or what the reader
//! chose for it in the settings (⌘,).
//!
//! Only the changes are kept, in a JSON file of this user's (`~/Library/Application
//! Support/Eosin/keys.json`): a command's id and its keys ("mod+shift+k", several apart by
//! commas, or "none").

use rune::{Chord, ChordKey, ChordMod, Key, KeyEvent, KeyPlatform, Keybind, Tx};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use wsi_control::archive;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    PreviousSlide,
    NextSlide,
    PreviousCase,
    NextCase,
    FirstSlide,
    LastSlide,
    OpenSelected,
    Library,
    PreviousTab,
    NextTab,
    Open,
    CloseTab,
    /// An index into `app::MAG_KEYS`.
    Magnify(usize),
    Fit,
    ZoomIn,
    ZoomOut,
    Minimap,
    List,
    Sides,
    Export,
    Readout,
    Compare,
    RemovePane,
    Link,
    Measure,
    CountCells,
    MarkFinding,
    OutlineRegion,
    NextInk,
    Info,
    Display,
    Findings,
    Ask,
    Settings,
    Shortcuts,
}

/// Where a command works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Anywhere,
    Library,
    Viewer,
}

/// A command's row in the settings.
pub struct Entry {
    pub command: Command,
    /// Its name in the file: never change one.
    pub id: &'static str,
    pub group: &'static str,
    pub what: &'static str,
    /// Its own keys.
    keys: &'static str,
    pub place: Place,
}

const fn entry(command: Command, id: &'static str, group: &'static str, what: &'static str, keys: &'static str, place: Place) -> Entry {
    Entry { command, id, group, what, keys, place }
}

const GO: &str = "Go to";
const VIEW: &str = "View";
const COMPARE: &str = "Compare";
const TOOLS: &str = "Tools";
const PANELS: &str = "Panels";

/// Every command, in the settings' order.
static ENTRIES: [Entry; 39] = {
    use Command::*;
    use Place::*;
    [
        entry(PreviousSlide, "previous-slide", GO, "Previous slide", "up", Anywhere),
        entry(NextSlide, "next-slide", GO, "Next slide", "down", Anywhere),
        entry(PreviousCase, "previous-case", GO, "Previous case", "left, pageup", Anywhere),
        entry(NextCase, "next-case", GO, "Next case", "right, pagedown", Anywhere),
        entry(FirstSlide, "first-slide", GO, "First slide of the case", "home", Anywhere),
        entry(LastSlide, "last-slide", GO, "Last slide of the case", "end", Anywhere),
        entry(OpenSelected, "open-selected", GO, "Open the selected slide", "enter, mod+down", Place::Library),
        entry(Command::Library, "library", GO, "Library", "mod+l, mod+up", Anywhere),
        entry(PreviousTab, "previous-tab", GO, "Previous tab", "mod+shift+[, ctrl+shift+tab", Anywhere),
        entry(NextTab, "next-tab", GO, "Next tab", "mod+shift+], ctrl+tab", Anywhere),
        entry(Open, "open", GO, "Open a folder or slides", "mod+o", Anywhere),
        entry(CloseTab, "close-tab", GO, "Close the tab", "mod+w", Anywhere),
        entry(Compare, "compare", COMPARE, "Add the case's next slide", "c", Viewer),
        entry(RemovePane, "remove-pane", COMPARE, "Remove the slide in focus", "x", Viewer),
        entry(Link, "link", COMPARE, "Link or unlink the slides", "l", Viewer),
        entry(Measure, "measure", TOOLS, "Measure", "r", Viewer),
        entry(CountCells, "count-cells", TOOLS, "Count cells", "t", Viewer),
        entry(MarkFinding, "mark", TOOLS, "Mark a finding", "a", Viewer),
        entry(OutlineRegion, "outline", TOOLS, "Outline a region", "b", Viewer),
        entry(NextInk, "next-colour", TOOLS, "Next marker colour", "k", Viewer),
        entry(Magnify(0), "magnify-2.5", VIEW, "2.5x", "1", Viewer),
        entry(Magnify(1), "magnify-5", VIEW, "5x", "2", Viewer),
        entry(Magnify(2), "magnify-10", VIEW, "10x", "3", Viewer),
        entry(Magnify(3), "magnify-20", VIEW, "20x", "4", Viewer),
        entry(Magnify(4), "magnify-40", VIEW, "40x", "5", Viewer),
        entry(Fit, "fit", VIEW, "Fit the slide", "0", Viewer),
        entry(ZoomIn, "zoom-in", VIEW, "Zoom in", "shift+=, =, plus", Viewer),
        entry(ZoomOut, "zoom-out", VIEW, "Zoom out", "-, shift+-", Viewer),
        entry(Minimap, "minimap", VIEW, "Minimap", "m", Viewer),
        entry(List, "list", VIEW, "The list on the left", "s", Anywhere),
        entry(Sides, "sides", VIEW, "Hide or show both sides", "mod+\\", Viewer),
        entry(Export, "export", VIEW, "Export the view", "e", Viewer),
        entry(Readout, "readout", VIEW, "Speed and memory", "d", Viewer),
        entry(Info, "info", PANELS, "Slide info", "i", Viewer),
        entry(Display, "display", PANELS, "Display", "shift+c", Viewer),
        entry(Findings, "findings", PANELS, "Findings", "n", Viewer),
        entry(Ask, "ask", PANELS, "Ask", "/", Viewer),
        entry(Settings, "settings", PANELS, "Settings", "mod+comma", Anywhere),
        entry(Shortcuts, "shortcuts", PANELS, "Keyboard shortcuts", "shift+/, shift+?", Anywhere),
    ]
};

impl Entry {
    /// Whether the command is offered (archived parts' aren't).
    fn available(&self) -> bool {
        match self.command {
            Command::MarkFinding | Command::OutlineRegion | Command::NextInk | Command::Findings => archive::FINDINGS,
            Command::Ask => archive::ASK,
            _ => true,
        }
    }
}

/// The commands offered, in the settings' order.
pub fn entries() -> impl Iterator<Item = &'static Entry> {
    ENTRIES.iter().filter(|e| e.available())
}

impl Command {
    pub fn entry(self) -> &'static Entry {
        ENTRIES.iter().find(|e| e.command == self).expect("every command has an entry")
    }
}

/// Why keys can't be a command's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Another command has them.
    By(Command),
    /// They always do something else, told here.
    Fixed(&'static str),
}

/// What keys no command can take do. ⌘1 to ⌘9 open the tabs.
fn fixed(chord: &Chord) -> Option<&'static str> {
    const SYSTEM: &str = "is a system shortcut";
    let is = |spec: &str| spec.parse::<Keybind>().is_ok_and(|b| b.chords().iter().any(|c| same(c, chord)));
    if is("mod+1, mod+2, mod+3, mod+4, mod+5, mod+6, mod+7, mod+8, mod+9") {
        Some("opens a tab")
    } else if is("tab, shift+tab") {
        Some("moves between controls")
    } else if is("mod+q, mod+h, mod+alt+h, mod+m, mod+x, mod+c, mod+v, mod+a, mod+z, mod+shift+z, ctrl+mod+f") {
        Some(SYSTEM)
    } else if archive::ASK && is("v") || archive::FINDINGS && is("o") {
        Some("is held to talk")
    } else {
        None
    }
}

fn same(a: &Chord, b: &Chord) -> bool {
    a.same_keys(b, KeyPlatform::current())
}

/// The keys of an event, as a shortcut names them. `base` is the character the key types with
/// nothing held. None for a key that can't be one.
pub fn chord_of(e: &KeyEvent, base: Option<char>) -> Option<Chord> {
    use ChordKey::*;
    const NAMED: [ChordKey; 14] = [Enter, Tab, Escape, Backspace, Delete, Insert, Home, End, PageUp, PageDown, Left, Right, Up, Down];
    let m = e.mods;
    let held = [
        (m.cmd, ChordMod::Primary),
        // Off macOS the primary modifier is Ctrl.
        (m.ctrl && (cfg!(target_os = "macos") || !m.cmd), ChordMod::Ctrl),
        (m.alt, ChordMod::Alt),
        (m.shift, ChordMod::Shift),
        (m.logo && !cfg!(target_os = "macos"), ChordMod::Super),
    ];
    let with = |key: ChordKey| held.iter().filter(|(on, _)| *on).fold(Chord::new(key), |c, (_, m)| c.with(*m));
    let typed = match &e.key {
        Key::Function(n) => return Some(with(Function(*n))),
        Key::Command(c) => Some(*c),
        Key::Text(t) => {
            let mut chars = t.chars();
            chars.next().filter(|_| chars.next().is_none())
        }
        _ => return NAMED.into_iter().map(with).find(|c| c.matches(e)),
    };
    base.or(typed).filter(|c| !c.is_control()).map(|c| with(Char(c)))
}

/// How keys read in a tip or on a keycap: what Shift makes of two of them is how they are known.
pub fn chord_label(c: &Chord) -> String {
    match c.label().as_str() {
        "⇧/" | "Shift+/" | "⇧?" | "Shift+?" => "?".into(),
        "⇧=" | "Shift+=" => "+".into(),
        // macOS has signs for these that few know.
        other => [("↖", "Home"), ("↘", "End"), ("⇞", "Page Up"), ("⇟", "Page Down")].iter().fold(other.to_string(), |label, (sign, name)| label.replace(sign, name)),
    }
}

pub struct Keymap {
    file: PathBuf,
    /// What the reader changed, by command id, as the file has it.
    changed: BTreeMap<String, String>,
    /// Each offered command's keys now, the changed ones first.
    keys: Vec<(Command, Vec<Chord>)>,
}

/// Where the changes live.
pub fn default_file() -> PathBuf {
    wsi_places::data_root().join("keys.json")
}

fn parse(spec: &str) -> Option<Vec<Chord>> {
    spec.parse::<Keybind>().ok().map(|b| b.chords().to_vec())
}

fn own_keys(e: &Entry) -> Vec<Chord> {
    parse(e.keys).expect("a command's own keys parse")
}

impl Keymap {
    /// The keys with the changes in `file`: none when there is no file or it can't be read.
    pub fn open(file: PathBuf) -> Keymap {
        let changed = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut map = Keymap { file, changed, keys: Vec::new() };
        map.settle();
        map
    }

    /// Works out every command's keys. A chord runs one command: the changed ones have first
    /// call, and a command's own keys give way to them.
    fn settle(&mut self) {
        let chosen = |e: &Entry| self.changed.get(e.id).and_then(|spec| parse(spec));
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for e in entries() {
            match chosen(e) {
                Some(keys) => first.push((e.command, keys)),
                None => rest.push((e.command, own_keys(e))),
            }
        }
        let mut keys: Vec<(Command, Vec<Chord>)> = Vec::new();
        for (command, mut chords) in first.into_iter().chain(rest) {
            chords.retain(|c| !keys.iter().any(|(_, held)| held.iter().any(|h| same(h, c))));
            keys.push((command, chords));
        }
        self.keys = keys;
    }

    /// The command's keys: any of them runs it.
    pub fn keys(&self, command: Command) -> &[Chord] {
        self.keys.iter().find(|(c, _)| *c == command).map_or(&[], |(_, keys)| keys)
    }

    /// The command's first keys, for a tip; empty with none.
    pub fn label(&self, command: Command) -> String {
        self.keys(command).first().map(chord_label).unwrap_or_default()
    }

    /// The command's keys for the settings. One key with and without Shift is told once.
    pub fn labels(&self, command: Command) -> Vec<String> {
        let keys = self.keys(command);
        let twin = |a: &Chord, b: &Chord| chord_label(a) == chord_label(b) || a.with(ChordMod::Shift) == b.with(ChordMod::Shift);
        keys.iter().enumerate().filter(|(i, c)| !keys[..*i].iter().any(|before| twin(before, c))).map(|(_, c)| chord_label(c)).collect()
    }

    /// What the command does and its keys, for a tip.
    pub fn tip(&self, what: &str, command: Command) -> String {
        match self.keys(command).first() {
            Some(c) => format!("{what}  {}", chord_label(c)),
            None => what.into(),
        }
    }

    /// The command an event runs.
    pub fn command(&self, e: &KeyEvent, tx: &Tx) -> Option<Command> {
        self.keys.iter().find(|(_, keys)| keys.iter().any(|c| c.matches_tx(e, tx))).map(|(c, _)| *c)
    }

    /// Whether the command's keys aren't its own.
    pub fn is_changed(&self, command: Command) -> bool {
        self.keys(command) != own_keys(command.entry())
    }

    pub fn any_changed(&self) -> bool {
        entries().any(|e| self.is_changed(e.command))
    }

    /// What keeps `chord` from being `command`'s, if anything does.
    pub fn taken(&self, command: Command, chord: &Chord) -> Option<Taken> {
        if let Some(what) = fixed(chord) {
            return Some(Taken::Fixed(what));
        }
        self.keys.iter().find(|(c, keys)| *c != command && keys.iter().any(|k| same(k, chord))).map(|(c, _)| Taken::By(*c))
    }

    /// Makes `chords` the command's keys, taken from any other that has them.
    pub fn set(&mut self, command: Command, chords: &[Chord]) -> io::Result<()> {
        // A command still on its own keys gives way by itself, and has them back later.
        let changed: Vec<Command> = entries().filter(|e| e.command != command && self.changed.contains_key(e.id)).map(|e| e.command).collect();
        for other in changed {
            let left: Vec<Chord> = self.keys(other).iter().filter(|k| !chords.iter().any(|c| same(c, k))).copied().collect();
            if left.len() < self.keys(other).len() {
                self.put(other, &left);
            }
        }
        self.put(command, chords);
        self.settle();
        self.save()
    }

    fn put(&mut self, command: Command, chords: &[Chord]) {
        let e = command.entry();
        if chords == own_keys(e) {
            self.changed.remove(e.id);
        } else {
            self.changed.insert(e.id.into(), Keybind::from(chords).to_string());
        }
    }

    /// Gives the command its own keys back.
    pub fn reset(&mut self, command: Command) -> io::Result<()> {
        self.set(command, &own_keys(command.entry()))
    }

    /// Gives every command its own keys back.
    pub fn reset_all(&mut self) -> io::Result<()> {
        self.changed.clear();
        self.settle();
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        crate::prefs::write_json(&self.file, &self.changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eosin-keys-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("keys.json")
    }

    fn chord(s: &str) -> Chord {
        s.parse().unwrap()
    }

    #[test]
    fn every_command_has_its_own_keys_and_name() {
        let mut ids = std::collections::HashSet::new();
        let mut held: Vec<Chord> = Vec::new();
        for e in &ENTRIES {
            assert!(ids.insert(e.id), "{} twice", e.id);
            for c in own_keys(e) {
                assert!(!held.iter().any(|h| same(h, &c)), "{c} twice (again for {})", e.id);
                assert_eq!(fixed(&c), None, "{c}");
                held.push(c);
            }
        }
        assert_eq!(ENTRIES.iter().filter(|e| matches!(e.command, Command::Magnify(_))).count(), crate::app::MAG_KEYS.len());
        // Archived parts' commands aren't offered.
        assert_eq!(entries().any(|e| e.command == Command::Ask), archive::ASK);
    }

    #[test]
    fn a_change_is_kept_and_undone() {
        let f = file("kept");
        let mut map = Keymap::open(f.clone());
        assert!(!map.any_changed());
        map.set(Command::Measure, &[chord("mod+shift+k")]).unwrap();
        let map2 = Keymap::open(f.clone());
        assert_eq!(map2.keys(Command::Measure), [chord("mod+shift+k")]);
        assert!(map2.is_changed(Command::Measure) && !map2.is_changed(Command::Link));
        // A comma is a key as well as what keeps keys apart in the file.
        map.set(Command::Measure, &[chord("mod+shift+comma"), chord("comma")]).unwrap();
        assert_eq!(Keymap::open(f.clone()).keys(Command::Measure), [chord("mod+shift+comma"), chord("comma")]);
        // No keys at all is a choice too.
        map.set(Command::Measure, &[]).unwrap();
        assert_eq!(Keymap::open(f.clone()).label(Command::Measure), "");
        map.reset(Command::Measure).unwrap();
        assert!(!Keymap::open(f.clone()).any_changed());
        assert_eq!(std::fs::read_to_string(f).unwrap(), "{}");
    }

    #[test]
    fn a_chord_runs_one_command() {
        let mut map = Keymap::open(file("one"));
        assert_eq!(map.taken(Command::Measure, &chord("c")), Some(Taken::By(Command::Compare)));
        map.set(Command::Measure, &[chord("c")]).unwrap();
        assert!(map.keys(Command::Compare).is_empty());
        // From one changed command to another.
        map.set(Command::Link, &[chord("c")]).unwrap();
        assert!(map.keys(Command::Measure).is_empty());
        // Compare takes its own back, and Link is left without.
        map.reset(Command::Compare).unwrap();
        assert_eq!(map.label(Command::Compare), "C");
        assert!(map.keys(Command::Link).is_empty());
        map.reset_all().unwrap();
        assert!(!map.any_changed());
    }

    #[test]
    fn the_settings_tell_a_key_once() {
        let map = Keymap::open(file("labels"));
        assert_eq!(map.labels(Command::ZoomIn), ["+"]);
        assert_eq!(map.labels(Command::ZoomOut), ["-"]);
        assert_eq!(map.labels(Command::Shortcuts), ["?"]);
        assert_eq!(map.labels(Command::Library).len(), 2);
        assert_eq!(map.labels(Command::FirstSlide), ["Home"]);
    }

    #[test]
    fn some_keys_stay_as_they_are() {
        let map = Keymap::open(file("fixed"));
        for c in ["mod+1", "mod+q", "tab"] {
            assert!(matches!(map.taken(Command::Measure, &chord(c)), Some(Taken::Fixed(_))), "{c}");
        }
        assert_eq!(map.taken(Command::Measure, &chord("mod+j")), None);
    }

    #[test]
    fn a_file_with_mistakes_still_opens() {
        let f = file("mistakes");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, r#"{"measure": "not+a+key", "from-a-later-eosin": "j", "link": "y"}"#).unwrap();
        let mut map = Keymap::open(f.clone());
        assert_eq!(map.label(Command::Measure), "R");
        assert_eq!(map.label(Command::Link), "Y");
        // What this version doesn't know is left in the file.
        map.set(Command::Fit, &[chord("f")]).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("from-a-later-eosin"));
        std::fs::write(&f, "not json").unwrap();
        assert!(!Keymap::open(f).any_changed());
    }

    #[test]
    fn events_read_as_shortcuts() {
        let of = |key: Key, mods: Mods, base: Option<char>| chord_of(&KeyEvent { key, mods }, base).map(|c| c.to_string());
        let text = |s: &str| Key::Text(s.into());
        assert_eq!(of(text("j"), Mods::NONE, Some('j')), Some("j".into()));
        assert_eq!(of(text("?"), Mods::SHIFT, Some('/')), Some("shift+/".into()));
        // Option types another character: the key's own names it.
        assert_eq!(of(text("∫"), Mods::ALT, Some('b')), Some("alt+b".into()));
        assert_eq!(of(Key::Function(5), Mods::NONE, None), Some("f5".into()));
        assert_eq!(of(Key::Up, Mods::SHIFT, None), Some("shift+up".into()));
        assert_eq!(of(Key::CapsLock, Mods::NONE, None), None);
    }
}
