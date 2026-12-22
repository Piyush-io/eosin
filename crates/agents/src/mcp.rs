//! The MCP entry in other apps' settings. Everything else in those files stays as it was, and a
//! file that doesn't read as JSON is left alone.

use crate::{Machine, NAME, write_if_changed};
use serde_json::{Map, Value, json};
use std::io;
use std::path::{Path, PathBuf};

const SERVERS: &str = "mcpServers";

pub(crate) struct Client {
    pub name: &'static str,
    pub file: PathBuf,
}

/// The apps on this machine that take an `mcpServers` entry.
pub(crate) fn clients(m: &Machine) -> Vec<Client> {
    [("Claude Desktop", m.config.join("Claude"), "claude_desktop_config.json"), ("Cursor", m.home.join(".cursor"), "mcp.json")]
        .into_iter()
        .filter(|(_, dir, _)| dir.is_dir())
        .map(|(name, dir, file)| Client { name, file: dir.join(file) })
        .collect()
}

/// Adds the server, run as `command`; whether the file changed.
pub(crate) fn add(file: &Path, command: &Path) -> io::Result<bool> {
    edit(file, |root| {
        let servers = root.entry(SERVERS).or_insert_with(|| json!({}));
        let servers = servers.as_object_mut().ok_or_else(|| unreadable("its mcpServers isn't an object"))?;
        servers.insert(NAME.into(), json!({ "command": command, "args": ["mcp"] }));
        Ok(())
    })
}

/// Takes the server out; whether it was there.
pub(crate) fn remove(file: &Path) -> io::Result<bool> {
    edit(file, |root| {
        if let Some(servers) = root.get_mut(SERVERS).and_then(Value::as_object_mut) {
            servers.shift_remove(NAME);
        }
        Ok(())
    })
}

fn unreadable(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("left as it is: {why}"))
}

/// Changes a settings file's object; nothing is written when the change leaves it the same.
fn edit(file: &Path, change: impl FnOnce(&mut Map<String, Value>) -> io::Result<()>) -> io::Result<bool> {
    let mut root = match std::fs::read(file) {
        Ok(b) if b.trim_ascii().is_empty() => json!({}),
        Ok(b) => serde_json::from_slice(&b).map_err(|e| unreadable(&format!("it isn't plain JSON ({e})")))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    let before = root.clone();
    change(root.as_object_mut().ok_or_else(|| unreadable("it isn't an object"))?)?;
    if root == before {
        return Ok(false);
    }
    let mut text = serde_json::to_string_pretty(&root)?;
    text.push('\n');
    write_if_changed(file, text.as_bytes())
}
