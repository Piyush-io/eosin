//! The settings' shortcuts, pressed as a reader presses it: real keys and clicks through a headless
//! window. One test, in a process of its own: it has a home folder of its own, so the user's
//! files are never read or written.

use rune::{Env, Key, KeyEvent, Mods, Runtime};
use wsi_desktop::app::{self, App, Front, SettingsPage};
use wsi_desktop::pane::Start;
use wsi_desktop::prefs::Theme;
use wsi_desktop::keymap::{Command, Taken};
use wsi_desktop::{keys, view};

fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

fn letter(rt: &mut Runtime<App>, t: &str) {
    press(rt, Key::Text(t.into()), Mods::NONE);
}

#[test]
fn shortcuts_change_in_the_settings() {
    let home = std::env::temp_dir().join(format!("eosin-keyboard-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the process's only test, before any thread starts.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("WSI_LIBRARY");
        std::env::set_var("WSI_CACHE_DIR", home.join("cache"));
    }
    let spec = rune::AppSpec::new("test", (1440.0, 900.0), app::init, view::view);
    let hooks = rune::App::new(spec).on_key_capture(keys::dispatch).runtime;
    let mut rt = Runtime::new(app::init(), view::view, (1440.0, 900.0), Env::new(true, 1.0));
    rt.configure(hooks);
    rt.frame(0.0);

    // S hides the list; ? opens the settings, where typing searches.
    letter(&mut rt, "s");
    assert!(!rt.state.show_rail);
    press(&mut rt, Key::Text("?".into()), Mods::SHIFT);
    assert_eq!(rt.state.settings, Some(SettingsPage::Shortcuts));
    for l in ["l", "i", "s", "t"] {
        letter(&mut rt, l);
    }
    assert_eq!(rt.state.settings_search.text, "list");
    assert!(!rt.state.show_rail);
    assert!(rt.find("keys-row-list").is_some() && rt.find("keys-row-measure").is_none());

    // J becomes the list's key.
    rt.click("keys-list");
    rt.frame(0.0);
    assert!(rt.state.rebinding.is_some());
    letter(&mut rt, "j");
    assert!(rt.state.rebinding.is_none());
    assert_eq!(rt.state.keymap.label(Command::List), "J");

    // Esc leaves a command as it was, and the settings open.
    rt.click("keys-list");
    rt.frame(0.0);
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.rebinding.is_none() && rt.state.settings.is_some());
    assert_eq!(rt.state.keymap.label(Command::List), "J");

    // Keys in use are taken only when confirmed; fixed ones never.
    rt.click("keys-list");
    rt.frame(0.0);
    letter(&mut rt, "m");
    assert_eq!(rt.state.rebinding.as_ref().unwrap().refused.as_ref().unwrap().1, Taken::By(Command::Minimap));
    for _ in 0..2 {
        press(&mut rt, Key::Command('1'), Mods { cmd: true, ..Mods::NONE });
        assert!(matches!(rt.state.rebinding.as_ref().unwrap().refused, Some((_, Taken::Fixed(_)))));
    }
    letter(&mut rt, "m");
    assert!(rt.state.rebinding.is_some());
    rt.click("keys-replace");
    rt.frame(0.0);
    assert!(rt.state.rebinding.is_none());
    assert_eq!(rt.state.keymap.label(Command::List), "M");
    assert_eq!(rt.state.keymap.label(Command::Minimap), "");

    // The row's reset gives both their own keys back.
    rt.click("undo-list");
    rt.frame(0.0);
    assert!(!rt.state.keymap.any_changed());

    // Backspace leaves a command without keys, and Reset all undoes it.
    rt.click("keys-list");
    rt.frame(0.0);
    press(&mut rt, Key::Backspace, Mods::NONE);
    assert_eq!(rt.state.keymap.label(Command::List), "");
    rt.click("settings-shortcuts");
    rt.frame(0.0);
    rt.click("keys-reset");
    rt.frame(0.0);
    assert_eq!(rt.state.keymap.label(Command::List), "S");
    press(&mut rt, Key::Escape, Mods::NONE);
    press(&mut rt, Key::Text("?".into()), Mods::SHIFT);
    for l in ["l", "i", "s", "t"] {
        letter(&mut rt, l);
    }

    // The new key works once the settings are closed, and the old one doesn't.
    rt.click("keys-list");
    rt.frame(0.0);
    letter(&mut rt, "j");
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.settings.is_none());
    letter(&mut rt, "s");
    assert!(!rt.state.show_rail);
    letter(&mut rt, "j");
    assert!(rt.state.show_rail);

    // ⌘, opens the settings and closes them.
    for open in [Some(SettingsPage::General), None] {
        press(&mut rt, Key::Command(','), Mods { cmd: true, ..Mods::NONE });
        assert_eq!(rt.state.settings, open);
    }

    // Back leaves too, and the search starts empty the next time.
    press(&mut rt, Key::Command(','), Mods { cmd: true, ..Mods::NONE });
    letter(&mut rt, "z");
    rt.click("settings-back");
    rt.frame(0.0);
    assert!(rt.state.settings.is_none() && rt.state.settings_search.text.is_empty());

    // The search finds rows of every page, and a page lets go of it.
    press(&mut rt, Key::Command(','), Mods { cmd: true, ..Mods::NONE });
    for l in ["m", "i", "n", "i", "m"] {
        letter(&mut rt, l);
    }
    assert!(rt.find("prefer-minimap").is_some() && rt.find("keys-row-minimap").is_some() && rt.find("prefer-theme").is_none());
    rt.click("settings-appearance");
    rt.frame(0.0);
    assert!(rt.state.settings_search.text.is_empty() && rt.find("prefer-theme").is_some());

    // A switch and the theme change what they say.
    rt.click("prefer-minimap");
    rt.frame(0.0);
    assert!(!rt.state.prefs.get().minimap);
    rt.click("segment1");
    rt.frame(0.0);
    assert_eq!(rt.state.prefs.get().theme, Theme::Light);
    rt.click("settings-general");
    rt.frame(0.0);
    rt.click("prefer-prepare");
    rt.frame(0.0);
    assert!(!rt.state.prefs.get().prepare);

    // A slide on its own has no list: the top row has the library and Open, and the list's key
    // changes nothing. Two slides have one.
    press(&mut rt, Key::Escape, Mods::NONE);
    let [one, two] = ["one.svs", "two.svs"].map(|n| home.join(n));
    rt.state.open_tab(std::slice::from_ref(&one), Start::Fit);
    rt.invalidate();
    rt.frame(0.0);
    assert!(rt.find("rail").is_none() && rt.find("top-library").is_some() && rt.find("top-open").is_some());
    letter(&mut rt, "j");
    assert!(rt.state.show_rail);
    rt.click("top-library");
    rt.frame(0.0);
    assert_eq!(rt.state.front, Front::Library);
    rt.state.open_tab(&[one, two], Start::Fit);
    rt.invalidate();
    rt.frame(0.0);
    assert!(rt.find("rail").is_some() && rt.find("top-library").is_none());

    // The changes are there at the next launch.
    let next = app::init();
    assert_eq!(next.keymap.label(Command::List), "J");
    assert_eq!(next.prefs.get(), rt.state.prefs.get());
    let _ = std::fs::remove_dir_all(&home);
}
