//! Push-to-talk through Hex (<https://github.com/anomalyco/hex>), the local dictation app: hold
//! a key to record, release to have the words. Audio and text stay on the Mac.
//!
//! A hold runs `hex dictation start`, which returns once Hex records. The release runs `hex
//! dictation stop --print`, which ends the recording and prints the transcript (exit 4: no
//! speech heard; exit 3: Hex isn't running). Esc during a hold runs `hex dictation cancel`, which
//! drops the recording. Each take's commands run in order on one thread, so a quick release can
//! never reach Hex before its start. The viewer never starts Hex.

use crate::services::Inbox;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

/// What the words are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A question to the diagnosis copilot.
    Ask,
    /// An observation at the current view.
    Observe,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Words(String),
    /// The recording had no speech in it.
    Silence,
    Failed(String),
}

/// A finished dictation, for the UI thread.
pub struct Dictation {
    pub take: u64,
    pub purpose: Purpose,
    pub heard: Heard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    /// The key is held: Hex is recording.
    Recording(Purpose),
    /// Released: Hex is turning the recording into words.
    Transcribing(Purpose),
}

/// How a take ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Keep the words.
    Stop,
    /// Drop the recording.
    Cancel,
}

pub struct Voice {
    pub state: State,
    /// Which hold the next result belongs to; a cancelled hold's result is dropped.
    take: u64,
    /// Ends the take in progress (dropped: the take is cancelled).
    end: Option<Sender<End>>,
    hex: Option<PathBuf>,
    pub heard: Arc<Inbox<Dictation>>,
}

impl Default for Voice {
    fn default() -> Self {
        Voice::with_hex(find_hex(&candidates()))
    }
}

impl Voice {
    fn with_hex(hex: Option<PathBuf>) -> Voice {
        Voice { state: State::Idle, take: 0, end: None, hex, heard: Inbox::new() }
    }

    pub fn available(&self) -> bool {
        self.hex.is_some()
    }

    /// The key went down: start recording.
    pub fn hold(&mut self, purpose: Purpose) -> Result<(), String> {
        if self.state != State::Idle {
            return Ok(());
        }
        let hex = self.hex.clone().ok_or("Hex isn't installed: get it from anoma.ly/hex to dictate")?;
        let take = self.take + 1;
        let (end, ended) = channel();
        let inbox = self.heard.clone();
        std::thread::Builder::new()
            .name("hex-dictation".into())
            .spawn(move || {
                // A dropped sender (the app quit) cancels.
                let heard = run_take(&hex, || ended.recv().unwrap_or(End::Cancel));
                if let Some(heard) = heard {
                    inbox.push(Dictation { take, purpose, heard });
                }
            })
            .map_err(|e| e.to_string())?;
        self.take = take;
        self.end = Some(end);
        self.state = State::Recording(purpose);
        Ok(())
    }

    /// The key came up: finish the recording; the words arrive in `heard`.
    pub fn release(&mut self) {
        if let State::Recording(p) = self.state {
            self.state = State::Transcribing(p);
            self.finish(End::Stop);
        }
    }

    /// Esc while holding: drop the recording.
    pub fn cancel(&mut self) -> bool {
        if self.state == State::Idle {
            return false;
        }
        // Whatever the take still hears belongs to no one.
        self.take += 1;
        self.state = State::Idle;
        self.finish(End::Cancel);
        true
    }

    /// The dictations that finished, for this hold (older, cancelled ones are dropped).
    pub fn take_heard(&mut self) -> Vec<Dictation> {
        let done: Vec<Dictation> = self.heard.drain().into_iter().filter(|d| d.take == self.take).collect();
        if !done.is_empty() {
            self.state = State::Idle;
        }
        done
    }

    fn finish(&mut self, how: End) {
        if let Some(end) = self.end.take() {
            // The take may have ended on its own (Hex failed to start): nothing waits.
            let _ = end.send(how);
        }
    }
}

/// One take with Hex: start recording, wait for how it ends (`ended`), then stop (and read the
/// words) or cancel. `None`: cancelled, nothing to say.
fn run_take(hex: &Path, ended: impl FnOnce() -> End) -> Option<Heard> {
    match Command::new(hex).args(["dictation", "start"]).output() {
        Ok(out) if out.status.success() => {}
        Ok(out) => return Some(outcome(out.status.code(), "", &String::from_utf8_lossy(&out.stderr))),
        Err(e) => return Some(Heard::Failed(format!("couldn't run Hex: {e}"))),
    }
    match ended() {
        End::Stop => Some(match Command::new(hex).args(["dictation", "stop", "--print"]).output() {
            Ok(out) => outcome(out.status.code(), &String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr)),
            Err(e) => Heard::Failed(format!("couldn't run Hex: {e}")),
        }),
        End::Cancel => {
            let _ = Command::new(hex).args(["dictation", "cancel"]).output();
            None
        }
    }
}

/// What `hex dictation stop --print` (or a failed `start`) answered.
pub fn outcome(code: Option<i32>, stdout: &str, stderr: &str) -> Heard {
    match code {
        Some(0) => {
            let words = stdout.trim();
            if words.is_empty() { Heard::Silence } else { Heard::Words(words.to_string()) }
        }
        Some(4) => Heard::Silence,
        Some(3) => Heard::Failed("Hex isn't running: open Hex to dictate".into()),
        _ => {
            let why = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("Hex stopped without a transcript").trim();
            Heard::Failed(why.to_string())
        }
    }
}

/// Where Hex may be: `WSI_HEX`, then the PATH. On macOS also the places Hex links itself, since
/// an app opened from the Finder has a short PATH; Linux and Windows installs put it on the PATH.
fn candidates() -> Vec<PathBuf> {
    let exe = format!("hex{}", std::env::consts::EXE_SUFFIX);
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("WSI_HEX").filter(|p| !p.is_empty()) {
        out.push(PathBuf::from(p));
    }
    if let Some(path) = std::env::var_os("PATH") {
        out.extend(std::env::split_paths(&path).map(|d| d.join(&exe)));
    }
    if cfg!(target_os = "macos") {
        let home = wsi_places::home().unwrap_or_default();
        out.extend([PathBuf::from("/opt/homebrew/bin/hex"), PathBuf::from("/usr/local/bin/hex"), home.join(".local/bin/hex"), PathBuf::from("/Applications/Hex.app/Contents/MacOS/hex")]);
    }
    out
}

fn find_hex(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| is_executable(p)).cloned()
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Windows runs any `.exe` file.
#[cfg(windows)]
fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_answers_read_as_words_silence_or_why_not() {
        assert_eq!(outcome(Some(0), "  Mitoses are frequent.\n", ""), Heard::Words("Mitoses are frequent.".into()));
        assert_eq!(outcome(Some(0), "\n", ""), Heard::Silence);
        assert_eq!(outcome(Some(4), "", ""), Heard::Silence);
        assert_eq!(outcome(Some(3), "", "not-running"), Heard::Failed("Hex isn't running: open Hex to dictate".into()));
        assert_eq!(outcome(Some(1), "", "\nmicrophone access denied\n"), Heard::Failed("microphone access denied".into()));
    }

    // The stand-in `hex` below is a shell script, so these tests run where scripts do.

    /// A stand-in for `hex` that logs its commands to `<dir>/calls`, takes 200 ms to start and
    /// says `words` when stopped.
    #[cfg(unix)]
    fn fake_hex(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let exe = dir.join("hex");
        let log = dir.join("calls");
        std::fs::write(&exe, format!("#!/bin/sh\n[ \"$1\" = probe ] && exit 0\n[ \"$2\" = start ] && sleep 0.2\necho \"$*\" >> '{}'\n[ \"$2\" = stop ] && echo 'Mitoses are frequent.'\nexit 0\n", log.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        runnable(&exe);
        exe
    }

    /// Waits until a script just written can run. On Linux, a process another test forks while
    /// the script is still open for writing keeps that handle until it execs, and running the
    /// script meanwhile fails with "Text file busy" (ETXTBSY).
    #[cfg(unix)]
    fn runnable(exe: &Path) {
        const ETXTBSY: i32 = 26;
        for _ in 0..200 {
            match std::process::Command::new(exe).arg("probe").status() {
                Err(e) if e.raw_os_error() == Some(ETXTBSY) => std::thread::sleep(std::time::Duration::from_millis(5)),
                _ => return,
            }
        }
    }

    #[cfg(unix)]
    fn wait_for(v: &mut Voice) -> Vec<Dictation> {
        for _ in 0..200 {
            let got = v.take_heard();
            if !got.is_empty() {
                return got;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Vec::new()
    }

    #[test]
    #[cfg(unix)]
    fn a_quick_release_stops_only_after_hex_started() {
        let dir = std::env::temp_dir().join(format!("wsi-voice-stop-{}", std::process::id()));
        let mut v = Voice::with_hex(Some(fake_hex(&dir)));
        v.hold(Purpose::Observe).unwrap();
        // Released while `start` is still running.
        v.release();
        let got = wait_for(&mut v);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].heard, Heard::Words("Mitoses are frequent.".into()));
        assert_eq!(v.state, State::Idle);
        assert_eq!(std::fs::read_to_string(dir.join("calls")).unwrap(), "dictation start\ndictation stop --print\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn a_cancelled_hold_cancels_after_start_and_says_nothing() {
        let dir = std::env::temp_dir().join(format!("wsi-voice-cancel-{}", std::process::id()));
        let mut v = Voice::with_hex(Some(fake_hex(&dir)));
        v.hold(Purpose::Ask).unwrap();
        assert!(v.cancel());
        assert_eq!(v.state, State::Idle);
        let calls = dir.join("calls");
        for _ in 0..200 {
            if std::fs::read_to_string(&calls).is_ok_and(|c| c.lines().count() == 2) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "dictation start\ndictation cancel\n");
        assert!(v.take_heard().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn hex_is_found_where_it_is_executable() {
        let dir = std::env::temp_dir().join(format!("wsi-hex-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plain, exe) = (dir.join("plain"), dir.join("hex"));
        std::fs::write(&plain, "").unwrap();
        std::fs::write(&exe, "").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_hex(&[dir.join("missing"), plain, exe.clone()]), Some(exe));
        assert_eq!(find_hex(&[dir.join("missing")]), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
