//! The reader's say over pixels leaving the viewer. An agent's `screenshot` or `export` (slide
//! images, which may show a label's handwritten case number) waits until the reader allows
//! captures; the answer holds until the app quits.

use crate::control::Command;
use serde_json::{Value, json};

/// Commands that take pixels out of the viewer.
const CAPTURES: [&str; 2] = ["screenshot", "export"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Consent {
    #[default]
    Unasked,
    Allowed,
    Refused,
}

#[derive(Default)]
pub struct Captures {
    consent: Consent,
    /// Captures asked for while the reader hasn't answered, in order.
    waiting: Vec<Command>,
}

impl Captures {
    /// `cmd` if it may run now. A capture the reader hasn't allowed waits (`None`), or is
    /// answered at once when they refused.
    pub fn admit(&mut self, cmd: Command) -> Option<Command> {
        if !is_capture(&cmd.req) {
            return Some(cmd);
        }
        match self.consent {
            Consent::Allowed => Some(cmd),
            Consent::Refused => {
                refuse(&cmd);
                None
            }
            Consent::Unasked => {
                self.waiting.push(cmd);
                None
            }
        }
    }

    /// Whether the reader is being asked.
    pub fn asking(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// How many captures wait.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// The reader answered: the captures that waited, to run now when allowed (when refused,
    /// each is answered and none returned).
    pub fn decide(&mut self, allow: bool) -> Vec<Command> {
        self.consent = if allow { Consent::Allowed } else { Consent::Refused };
        let waiting = std::mem::take(&mut self.waiting);
        if allow {
            return waiting;
        }
        for cmd in &waiting {
            refuse(cmd);
        }
        Vec::new()
    }
}

fn is_capture(req: &Value) -> bool {
    req.get("cmd").and_then(Value::as_str).is_some_and(|c| CAPTURES.contains(&c))
}

fn refuse(cmd: &Command) {
    // The agent may have hung up: nothing to tell.
    let _ = cmd.reply.send(json!({ "ok": false, "refused": true, "error": "the reader didn't allow screen captures for this session" }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    fn cmd(name: &str) -> (Command, Receiver<Value>) {
        let (tx, rx) = channel();
        (Command { req: json!({ "cmd": name, "path": "/tmp/x.png" }), reply: tx }, rx)
    }

    #[test]
    fn other_commands_never_wait() {
        let mut c = Captures::default();
        assert!(c.admit(cmd("zoom").0).is_some());
        assert!(!c.asking());
    }

    #[test]
    fn captures_wait_for_the_reader_then_run_in_order() {
        let mut c = Captures::default();
        let (shot, _) = cmd("screenshot");
        let (export, _) = cmd("export");
        assert!(c.admit(shot).is_none());
        assert!(c.admit(export).is_none());
        assert_eq!(c.waiting(), 2);
        let run: Vec<String> = c.decide(true).iter().map(|c| c.req["cmd"].as_str().unwrap().to_string()).collect();
        assert_eq!(run, ["screenshot", "export"]);
        assert!(!c.asking());
        // Allowed holds for the session.
        assert!(c.admit(cmd("screenshot").0).is_some());
    }

    #[test]
    fn a_refusal_answers_the_waiting_and_the_later_ones() {
        let mut c = Captures::default();
        let (shot, waited) = cmd("screenshot");
        assert!(c.admit(shot).is_none());
        assert!(c.decide(false).is_empty());
        assert_eq!(waited.try_recv().unwrap()["ok"], json!(false));
        let (later, answer) = cmd("export");
        assert!(c.admit(later).is_none());
        assert!(!c.asking());
        assert_eq!(answer.try_recv().unwrap()["ok"], json!(false));
    }
}
