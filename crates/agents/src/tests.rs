use super::*;
use serde_json::Value;

/// A machine in a temporary folder with an installed Eosin.app and one shared command folder.
fn machine(name: &str) -> Machine {
    let base = std::env::temp_dir().join(format!("wsi-agents-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let exe = base.join("Applications/Eosin.app/Contents/MacOS/eosin");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "").unwrap();
    let m = Machine { home: base.join("home"), config: base.join("config"), bins: vec![base.join("bin")], exe };
    for d in [&m.home, &m.config, &m.bins[0]] {
        std::fs::create_dir_all(d).unwrap();
    }
    m
}

fn json(file: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

#[test]
fn the_skill_names_only_commands_the_viewer_offers() {
    let named: Vec<&str> = SKILL.split("eosin ctl ").skip(1).map(|r| r.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap()).collect();
    assert!(named.len() > 5);
    for cmd in named.into_iter().filter(|c| *c != "help") {
        assert!(wsi_control::COMMANDS.iter().any(|(n, _)| *n == cmd) && wsi_control::offered(cmd), "{cmd}");
    }
}

#[cfg(unix)]
#[test]
fn setup_does_everything_once_and_remove_undoes_it() {
    let m = machine("all");
    std::fs::create_dir_all(m.home.join(".claude")).unwrap();
    std::fs::create_dir_all(m.config.join("Claude")).unwrap();
    let steps = setup(&m);
    assert!(steps.iter().all(|s| s.outcome == Outcome::Done), "{steps:?}");
    let link = m.bins[0].join("eosin");
    assert_eq!(std::fs::read_link(&link).unwrap(), m.exe);
    for d in [".agents", ".claude"] {
        assert_eq!(std::fs::read_to_string(m.home.join(d).join("skills/eosin/SKILL.md")).unwrap(), SKILL);
    }
    let config = m.config.join("Claude/claude_desktop_config.json");
    assert_eq!(json(&config)["mcpServers"]["eosin"], serde_json::json!({ "command": link, "args": ["mcp"] }));
    assert!(!m.home.join(".cursor").exists(), "an app that isn't here gets nothing");

    assert!(setup(&m).iter().all(|s| s.outcome == Outcome::Already));

    assert!(remove(&m).iter().all(|s| s.outcome == Outcome::Done));
    assert!(!link.exists() && !m.home.join(".claude/skills/eosin").exists());
    assert_eq!(json(&config), serde_json::json!({ "mcpServers": {} }));
}

#[test]
fn an_apps_other_settings_keep_their_place() {
    let m = machine("merge");
    let file = m.home.join(".cursor/mcp.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"z": 1, "mcpServers": {"other": {"command": "x"}}, "a": 2}"#).unwrap();
    assert!(mcp::add(&file, Path::new("/x/eosin")).unwrap());
    let v = json(&file);
    assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["z", "mcpServers", "a"]);
    assert_eq!(v["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["other", "eosin"]);
}

#[test]
fn a_config_that_isnt_json_is_left_alone() {
    let m = machine("broken");
    let file = m.home.join("mcp.json");
    let text = "{ // a comment\n}";
    std::fs::write(&file, text).unwrap();
    assert!(mcp::add(&file, Path::new("/x/eosin")).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

#[cfg(unix)]
#[test]
fn a_config_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let m = machine("mode");
    let file = m.home.join("mcp.json");
    std::fs::write(&file, "{}").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    mcp::add(&file, Path::new("/x/eosin")).unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
}

#[cfg(unix)]
#[test]
fn the_link_replaces_only_a_broken_one_of_ours() {
    let m = machine("link");
    let at = m.bins[0].join("eosin");
    std::fs::write(&at, "someone else's").unwrap();
    assert!(matches!(link_command(&m).outcome, Outcome::Skipped(_)));
    assert_eq!(std::fs::read_to_string(&at).unwrap(), "someone else's");

    std::fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink("/gone/Eosin.app/Contents/MacOS/eosin", &at).unwrap();
    assert_eq!(link_command(&m).outcome, Outcome::Done);
    assert_eq!(std::fs::read_link(&at).unwrap(), m.exe);
}

#[cfg(unix)]
#[test]
fn without_a_shared_folder_the_link_goes_in_the_persons_own() {
    let mut m = machine("own");
    m.bins = vec![m.home.join("missing")];
    assert_eq!(link_command(&m).at, Some(m.home.join(".local/bin/eosin")));
    assert!(m.home.join(".local/bin/eosin").exists());
}

#[test]
fn an_app_still_in_its_disk_image_sets_nothing_up() {
    let mut m = machine("dmg");
    m.exe = "/Volumes/Eosin 1.0/Eosin.app/Contents/MacOS/eosin".into();
    assert!(setup(&m)[0].failed());
    assert!(!m.home.join(".agents").exists());
}
