//! The `eosin` command on the PATH: a link in a command folder to the one in the app's bundle.

use crate::{Machine, NAME, Outcome, Step};
use std::io;
use std::path::{Path, PathBuf};

const WHAT: &str = "Command";

/// What a command folder has under our name.
enum There {
    Nothing,
    /// A link into an Eosin.app that is there.
    Ours,
    /// A link into an Eosin.app that is gone.
    Broken,
    /// Something else: never touched.
    Other,
}

fn look(at: &Path) -> There {
    match std::fs::read_link(at) {
        Ok(to) if to.ends_with("Eosin.app/Contents/MacOS/eosin") => if at.exists() { There::Ours } else { There::Broken },
        Ok(_) => There::Other,
        Err(e) if e.kind() == io::ErrorKind::NotFound => There::Nothing,
        Err(_) => There::Other,
    }
}

/// The places the link can be, best first.
fn places(m: &Machine) -> impl Iterator<Item = PathBuf> {
    m.bins.iter().cloned().chain([m.home.join(".local/bin")]).map(|d| d.join(NAME))
}

fn step(at: Option<PathBuf>, outcome: Outcome) -> Step {
    Step { what: WHAT, at, outcome }
}

pub(crate) fn add(m: &Machine) -> Step {
    let bundled = m.exe.ends_with("Contents/MacOS/eosin");
    if !cfg!(unix) || !bundled || m.passing() {
        return step(None, Outcome::Skipped("only an app in Applications is linked".into()));
    }
    for at in places(m) {
        match look(&at) {
            There::Nothing => {}
            There::Ours => return step(Some(at), Outcome::Already),
            There::Other => return step(Some(at), Outcome::Skipped("another `eosin` is there".into())),
            There::Broken => {
                let made = std::fs::remove_file(&at).and_then(|()| symlink(&m.exe, &at));
                return Step::new(WHAT, at, made.map(|()| true));
            }
        }
    }
    // The first folder that takes it: the shared ones may be missing or not ours to write.
    let own = m.home.join(".local/bin");
    let _ = std::fs::create_dir_all(&own);
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for at in places(m) {
        match symlink(&m.exe, &at) {
            Ok(()) => return Step::new(WHAT, at, Ok(true)),
            Err(e) => last = e,
        }
    }
    Step::new(WHAT, own.join(NAME), Err(last))
}

pub(crate) fn remove(m: &Machine) -> Vec<Step> {
    places(m)
        .filter(|at| matches!(look(at), There::Ours | There::Broken))
        .map(|at| {
            let gone = std::fs::remove_file(&at).map(|()| true);
            Step::new(WHAT, at, gone)
        })
        .collect()
}

#[cfg(unix)]
fn symlink(to: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
