//! Setting Eosin up for AI agents, in one step (`eosin setup`, or the app's "Set Up Agents…"):
//!
//! - the `eosin` command, linked from the app's bundle into a folder on the PATH;
//! - the skill, for agents with a shell (Claude Code, Codex, OpenCode...), in the two folders
//!   they read skills from;
//! - an MCP entry, for the apps that have no shell or prefer tools (Claude Desktop, Cursor).
//!
//! Only what's missing or out of date is written, and [`remove`] takes the same things away.

mod link;
mod mcp;

use std::io;
use std::path::{Path, PathBuf};

/// The skill's text: what an agent reads to use Eosin from a shell.
pub const SKILL: &str = include_str!("../SKILL.md");
/// The name the skill's folder and the MCP entry take.
const NAME: &str = "eosin";

/// Where things go on this machine.
pub struct Machine {
    pub home: PathBuf,
    /// Where apps keep their settings (`~/Library/Application Support` on macOS).
    pub config: PathBuf,
    /// Shared command folders, tried in order before `~/.local/bin`.
    pub bins: Vec<PathBuf>,
    /// The `eosin` command itself.
    pub exe: PathBuf,
}

impl Machine {
    /// This machine, with the `eosin` command at `exe`; none without a home folder.
    pub fn here(exe: PathBuf) -> Option<Machine> {
        let bins = if cfg!(target_os = "macos") { vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()] } else { Vec::new() };
        // The bundle's own path, not the link the command was run through.
        let exe = exe.canonicalize().unwrap_or(exe);
        Some(Machine { home: dirs::home_dir()?, config: dirs::config_dir()?, bins, exe })
    }

    /// Whether the app runs from a place that goes away: a mounted disk image, or the
    /// temporary copy macOS makes of a downloaded app that was never moved.
    fn passing(&self) -> bool {
        self.exe.starts_with("/Volumes") || self.exe.components().any(|c| c.as_os_str() == "AppTranslocation")
    }

    /// Where the skill goes: the folder agents share, and Claude Code's when it's here.
    fn skills(&self) -> Vec<PathBuf> {
        let claude = self.home.join(".claude");
        let mut dirs = vec![self.home.join(".agents/skills")];
        if claude.is_dir() {
            dirs.push(claude.join("skills"));
        }
        dirs.into_iter().map(|d| d.join(NAME)).collect()
    }
}

/// What came of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// It was so already.
    Already,
    Skipped(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// What the step is about: "Command", "Skill", "Claude Desktop"...
    pub what: &'static str,
    /// The file or link it concerns.
    pub at: Option<PathBuf>,
    pub outcome: Outcome,
}

impl Step {
    fn new(what: &'static str, at: PathBuf, r: io::Result<bool>) -> Step {
        let outcome = match r {
            Ok(true) => Outcome::Done,
            Ok(false) => Outcome::Already,
            Err(e) => Outcome::Failed(e.to_string()),
        };
        Step { what, at: Some(at), outcome }
    }

    pub fn failed(&self) -> bool {
        matches!(self.outcome, Outcome::Failed(_))
    }
}

impl std::fmt::Display for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (word, why) = match &self.outcome {
            Outcome::Done => ("done", None),
            Outcome::Already => ("up to date", None),
            Outcome::Skipped(why) => ("skipped", Some(why)),
            Outcome::Failed(why) => ("failed", Some(why)),
        };
        write!(f, "{:<15} {word:<10}", self.what)?;
        if let Some(at) = &self.at {
            write!(f, "  {}", at.display())?;
        }
        match why {
            Some(why) => write!(f, "  ({why})"),
            None => Ok(()),
        }
    }
}

/// Puts the `eosin` command on the PATH, when it's an installed app's and nothing is there yet.
/// The app does this at launch.
pub fn link_command(m: &Machine) -> Step {
    link::add(m)
}

/// Sets up every agent on this machine.
pub fn setup(m: &Machine) -> Vec<Step> {
    if m.passing() {
        let why = Outcome::Failed("move Eosin to Applications first, then open it from there".into());
        return vec![Step { what: "Command", at: None, outcome: why }];
    }
    let link = link_command(m);
    // An app has no shell PATH, so it's given a full path: the link, which outlives the app
    // being moved, or the command itself.
    let linked = matches!(link.outcome, Outcome::Done | Outcome::Already);
    let command = link.at.clone().filter(|_| linked).unwrap_or_else(|| m.exe.clone());
    let mut steps = vec![link];
    steps.extend(m.skills().into_iter().map(|dir| {
        let file = dir.join("SKILL.md");
        Step::new("Skill", file.clone(), write_if_changed(&file, SKILL.as_bytes()))
    }));
    steps.extend(mcp::clients(m).into_iter().map(|c| Step::new(c.name, c.file.clone(), mcp::add(&c.file, &command))));
    steps
}

/// Takes away what [`setup`] adds.
pub fn remove(m: &Machine) -> Vec<Step> {
    let mut steps = link::remove(m);
    steps.extend(m.skills().into_iter().map(|dir| {
        let gone = match std::fs::remove_file(dir.join("SKILL.md")) {
            // The folder goes too, unless someone keeps other files in it.
            Ok(()) => std::fs::remove_dir(&dir).map_or(Ok(true), |_| Ok(true)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        };
        Step::new("Skill", dir, gone)
    }));
    steps.extend(mcp::clients(m).into_iter().map(|c| Step::new(c.name, c.file.clone(), mcp::remove(&c.file))));
    steps
}

/// Writes `bytes` to `file` unless it holds them already; whether it wrote. The file is
/// replaced whole, keeping its permissions, and through a link to where it really is.
fn write_if_changed(file: &Path, bytes: &[u8]) -> io::Result<bool> {
    let file = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    if std::fs::read(&file).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = file.clone().into_os_string();
    tmp.push(format!(".eosin-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    // Made empty with the old file's permissions first: a config can hold other tools' keys.
    std::fs::File::create(&tmp)?;
    let put = || {
        if let Ok(meta) = std::fs::metadata(&file) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &file)
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests;
