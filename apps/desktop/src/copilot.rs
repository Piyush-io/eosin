//! The diagnosis copilot: questions about the case on screen, answered with sources the
//! pathologist can press to go to (a finding, an observation, a step of the read, a region).
//!
//! The viewer holds the conversation and the case's context; the answering is pluggable:
//!
//! - **Agent** (the default): the question waits for an agent connected over `eosin mcp`
//!   (`copilot_next_question`, then `copilot_answer`). The agent decides what it may use; the
//!   context it gets has no pixels.
//! - **Command**: `WSI_COPILOT_CMD` names a local program (a local model, say). It gets
//!   `{"question", "context"}` as JSON on stdin and answers on stdout with `{"answer",
//!   "sources"}` or plain text.
//!
//! Decision support only: the copilot never writes findings or a diagnosis by itself.

use crate::observations::Said;
use crate::services::Inbox;
use rune::TextEdit;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use wsi_capture::Viewport;

/// What an answer points at.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Finding { slide: PathBuf, id: u64 },
    Observation { slide: PathBuf, id: u64 },
    /// A step of the read (`s3`): where the pathologist looked.
    Step { slide: PathBuf, id: String },
    Region { slide: PathBuf, viewport: Viewport, label: String },
}

impl Source {
    pub fn slide(&self) -> &PathBuf {
        match self {
            Source::Finding { slide, .. } | Source::Observation { slide, .. } | Source::Step { slide, .. } | Source::Region { slide, .. } => slide,
        }
    }

    /// From an answer's `sources` entry: `{"finding": 2}`, `{"observation": 1}`, `{"step": "s3"}`
    /// or `{"region": [x0, y0, x1, y1], "label": ".."}`, each with an optional `"slide"` (a path
    /// or file name; else `slide`).
    pub fn parse(v: &Value, slide: &Path, resolve: &dyn Fn(&str) -> Option<PathBuf>) -> Result<Source, String> {
        let slide = match v.get("slide").and_then(Value::as_str) {
            Some(name) => resolve(name).ok_or_else(|| format!("no slide {name:?} in the case"))?,
            None => slide.to_path_buf(),
        };
        if let Some(id) = v.get("finding").and_then(Value::as_u64) {
            return Ok(Source::Finding { slide, id });
        }
        if let Some(id) = v.get("observation").and_then(Value::as_u64) {
            return Ok(Source::Observation { slide, id });
        }
        if let Some(id) = v.get("step").and_then(Value::as_str) {
            return Ok(Source::Step { slide, id: id.to_string() });
        }
        if let Some(r) = v.get("region").and_then(Value::as_array) {
            let n: Vec<f64> = r.iter().filter_map(Value::as_f64).collect();
            if n.len() == 4 {
                let label = v.get("label").and_then(Value::as_str).unwrap_or("Region").to_string();
                return Ok(Source::Region { slide, viewport: Viewport::from_corners([n[0], n[1], n[2], n[3]]), label });
            }
        }
        Err(format!("a source is {{finding}}, {{observation}}, {{step}} or {{region: [x0, y0, x1, y1]}}; got {v}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Pathologist,
    Copilot,
    /// The viewer's own line: an error, the copilot not connected.
    Viewer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub role: Role,
    pub text: String,
    pub sources: Vec<Source>,
    pub said: Option<Said>,
}

#[derive(Clone, Debug)]
pub struct Question {
    pub id: u64,
    pub case: String,
    pub text: String,
    pub context: Value,
    /// The slide in focus when it was asked: sources without a slide are on it.
    pub slide: PathBuf,
}

impl Question {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "case": self.case, "question": self.text, "context": self.context })
    }
}

pub struct Answer {
    pub text: String,
    pub sources: Vec<Value>,
}

struct Reply {
    id: u64,
    answer: Result<Answer, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Backend {
    Agent,
    Command(String),
}

pub struct Copilot {
    pub backend: Backend,
    threads: HashMap<String, Vec<Message>>,
    pending: Option<Question>,
    pub draft: TextEdit,
    replies: Arc<Inbox<Reply>>,
    /// Agents waiting for a question: until when, and where it goes.
    waiters: Vec<(f64, Sender<Value>)>,
    /// When an agent last asked for questions (seconds on the app clock).
    pub agent_seen: Option<f64>,
    /// The pending question reached whoever answers (an agent took it, or the command runs).
    delivered: bool,
    next_id: u64,
}

impl Copilot {
    pub fn from_env() -> Copilot {
        let backend = std::env::var("WSI_COPILOT_CMD").ok().filter(|c| !c.trim().is_empty()).map_or(Backend::Agent, Backend::Command);
        Copilot { backend, threads: HashMap::new(), pending: None, draft: TextEdit::default(), replies: Inbox::new(), waiters: Vec::new(), agent_seen: None, delivered: false, next_id: 0 }
    }

    pub fn set_waker(&self, w: rune::Waker) {
        self.replies.set_waker(w);
    }

    pub fn thread(&self, case: &str) -> &[Message] {
        self.threads.get(case).map_or(&[], Vec::as_slice)
    }

    pub fn pending(&self) -> Option<&Question> {
        self.pending.as_ref()
    }

    /// Whether an agent asked for questions in the last minute.
    pub fn agent_connected(&self, now_s: f64) -> bool {
        self.agent_seen.is_some_and(|t| now_s - t < 60.0)
    }

    /// Whether the question waiting has reached whoever answers it.
    pub fn delivered(&self) -> bool {
        self.pending.is_some() && self.delivered
    }

    /// Whether an agent is waiting for a question right now.
    pub fn agent_listening(&self) -> bool {
        !self.waiters.is_empty()
    }

    /// Asks `text` about `case`; the answer arrives later.
    pub fn ask(&mut self, case: &str, slide: PathBuf, text: &str, said: Said, context: Value) -> Result<u64, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("ask a question first".into());
        }
        if self.pending.is_some() {
            return Err("the copilot is still answering the last question".into());
        }
        self.next_id += 1;
        let q = Question { id: self.next_id, case: case.to_string(), text: text.to_string(), context, slide };
        self.threads.entry(case.to_string()).or_default().push(Message { role: Role::Pathologist, text: q.text.clone(), sources: Vec::new(), said: Some(said) });
        self.delivered = !self.waiters.is_empty();
        if let Backend::Command(cmd) = &self.backend {
            run_command(cmd.clone(), q.clone(), self.replies.clone());
            self.delivered = true;
        }
        for (_, w) in self.waiters.drain(..) {
            let _ = w.send(wsi_control::ok(json!({ "question": q.to_json() })));
        }
        let id = q.id;
        self.pending = Some(q);
        Ok(id)
    }

    /// An answer to question `id`. `resolve` finds a case slide by path or name.
    pub fn answer(&mut self, id: u64, answer: Answer, resolve: &dyn Fn(&str) -> Option<PathBuf>) -> Result<(), String> {
        let q = self.pending.as_ref().filter(|q| q.id == id).ok_or_else(|| format!("question {id} isn't waiting for an answer"))?;
        let sources = answer.sources.iter().map(|v| Source::parse(v, &q.slide, resolve)).collect::<Result<Vec<_>, _>>()?;
        let q = self.pending.take().expect("checked above");
        self.threads.entry(q.case).or_default().push(Message { role: Role::Copilot, text: answer.text.trim().to_string(), sources, said: None });
        Ok(())
    }

    /// Stops waiting for the answer.
    pub fn cancel(&mut self) -> bool {
        let Some(q) = self.pending.take() else { return false };
        self.threads.entry(q.case).or_default().push(Message { role: Role::Viewer, text: "Stopped.".into(), sources: Vec::new(), said: None });
        true
    }

    /// Answers from a command that came back; whether any did.
    pub fn take_replies(&mut self, resolve: &dyn Fn(&str) -> Option<PathBuf>) -> bool {
        let mut any = false;
        for r in self.replies.drain() {
            any = true;
            // A reply to a question since stopped is dropped: it must not touch a newer one.
            if self.pending.as_ref().is_none_or(|q| q.id != r.id) {
                continue;
            }
            let result = r.answer.and_then(|a| self.answer(r.id, a, resolve));
            if let Err(e) = result
                && let Some(q) = self.pending.take()
            {
                self.threads.entry(q.case).or_default().push(Message { role: Role::Viewer, text: format!("No answer: {e}"), sources: Vec::new(), said: None });
            }
        }
        any
    }

    /// An agent asks for the question waiting, or to be told of the next until `deadline`.
    pub fn next_question(&mut self, now_s: f64, deadline: f64, reply: Sender<Value>) {
        self.agent_seen = Some(now_s);
        match &self.pending {
            Some(q) => {
                self.delivered = true;
                let _ = reply.send(wsi_control::ok(json!({ "question": q.to_json() })));
            }
            None if deadline <= now_s => {
                let _ = reply.send(wsi_control::ok(json!({ "question": null })));
            }
            None => self.waiters.push((deadline, reply)),
        }
    }

    /// Agents whose wait ran out hear there is no question. Returns the next deadline.
    pub fn expire(&mut self, now_s: f64) -> Option<f64> {
        self.waiters.retain(|(until, w)| {
            if *until <= now_s {
                let _ = w.send(wsi_control::ok(json!({ "question": null })));
                false
            } else {
                true
            }
        });
        self.waiters.iter().map(|(t, _)| *t).reduce(f64::min)
    }
}

/// Runs the copilot command off the UI thread; its answer lands in `replies`.
fn run_command(cmd: String, q: Question, replies: Arc<Inbox<Reply>>) {
    let _ = std::thread::Builder::new().name("copilot-command".into()).spawn(move || {
        let answer = (|| -> Result<Answer, String> {
            let mut child = Command::new("/bin/sh").args(["-c", &cmd]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("couldn't run WSI_COPILOT_CMD: {e}"))?;
            let input = serde_json::to_vec(&json!({ "question": q.text, "context": q.context })).map_err(|e| e.to_string())?;
            // Written beside the read of its output, so a command that answers before it has
            // read all of the question can't block on a full pipe.
            let mut stdin = child.stdin.take().ok_or("no stdin")?;
            let writer = std::thread::Builder::new()
                .name("copilot-stdin".into())
                .spawn(move || match stdin.write_all(&input) {
                    // A command may answer without reading the question: that's its call.
                    Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                    written => written,
                })
                .map_err(|e| e.to_string())?;
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            writer.join().map_err(|_| "the question couldn't be sent".to_string())?.map_err(|e| format!("couldn't send the question: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("the command failed").trim().to_string());
            }
            Ok(parse_answer(&String::from_utf8_lossy(&out.stdout)))
        })();
        replies.push(Reply { id: q.id, answer });
    });
}

/// A command's answer: `{"answer", "sources"}` JSON, or plain text.
pub fn parse_answer(out: &str) -> Answer {
    match serde_json::from_str::<Value>(out.trim()) {
        Ok(v) if v.get("answer").and_then(Value::as_str).is_some() => Answer { text: v["answer"].as_str().unwrap_or_default().to_string(), sources: v.get("sources").and_then(Value::as_array).cloned().unwrap_or_default() },
        _ => Answer { text: out.trim().to_string(), sources: Vec::new() },
    }
}

/// The case as the copilot sees it: its slides, what is on screen, the findings, observations
/// and the read so far (steps of the viewing trail). No pixels, and slides by file name and
/// stain, never by folder path (folder names often carry accession or patient numbers).
pub fn context(s: &mut crate::app::App) -> Option<(String, PathBuf, Value)> {
    let t = s.tab()?;
    let focused = t.focused().path.clone();
    let case_paths = s.case_of(&focused);
    let case = s.locate(&focused).and_then(|at| s.entry(at)).and_then(|e| e.name.case.clone()).unwrap_or_else(|| focused.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
    let shown: Vec<(PathBuf, Value)> = t.panes.iter().map(|p| (p.path.clone(), json!({ "visible": p.camera.map(|c| c.visible(p.view)), "magnification": p.magnification(s.scale) }))).collect();
    let name = |p: &PathBuf| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let mut slides = Vec::new();
    for path in &case_paths {
        let entry = s.locate(path).and_then(|at| s.entry(at)).map(|e| (e.name.label(), e.name.block.clone()));
        let findings: Vec<Value> = s.annotations.of(path).iter().map(|a| json!({ "id": a.id, "kind": a.kind, "label": a.label, "points": a.points, "color": a.color })).collect();
        let observations: Vec<Value> = s.observations.of(path).iter().map(|o| json!({ "id": o.id, "text": o.text, "said": o.said.label(), "viewport": o.viewport, "magnification": o.magnification })).collect();
        let read = s.read_of(path).map(|(steps, summary)| json!({ "summary": summary, "steps": steps.iter().rev().take(60).rev().collect::<Vec<_>>() }));
        let on_screen = shown.iter().find(|(p, _)| p == path).map(|(_, v)| v.clone());
        let opened = s.services.registry.get(path).map(|o| {
            let i = o.slide_info();
            json!({ "width": i.width, "height": i.height, "mpp": i.mpp, "objective": i.objective })
        });
        if findings.is_empty() && observations.is_empty() && read.is_none() && on_screen.is_none() && opened.is_none() {
            slides.push(json!({ "name": name(path), "stain": entry.as_ref().map(|e| e.0.clone()), "block": entry.and_then(|e| e.1) }));
            continue;
        }
        slides.push(json!({
            "name": name(path), "stain": entry.as_ref().map(|e| e.0.clone()), "block": entry.and_then(|e| e.1),
            "slide": opened, "on_screen": on_screen, "findings": findings, "observations": observations, "read": read,
        }));
    }
    let v = json!({
        "case": case,
        "focused_slide": name(&focused),
        "slides": slides,
        "units": "level-0 pixels; um per pixel in slide.mpp; times in ms since the read began",
        "privacy": "No pixels and no folder paths. Name a source's slide by its name or stain.",
    });
    Some((case, focused, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(name: &str) -> Option<PathBuf> {
        (name == "CD20").then(|| PathBuf::from("/case/CD20.svs"))
    }

    #[test]
    fn sources_parse_with_the_slide_defaulting_to_the_question_s() {
        let here = PathBuf::from("/case/HE.svs");
        assert_eq!(Source::parse(&json!({ "finding": 2 }), &here, &resolve).unwrap(), Source::Finding { slide: here.clone(), id: 2 });
        assert_eq!(Source::parse(&json!({ "step": "s4", "slide": "CD20" }), &here, &resolve).unwrap(), Source::Step { slide: PathBuf::from("/case/CD20.svs"), id: "s4".into() });
        let r = Source::parse(&json!({ "region": [10, 20, 0, 0], "label": "hot spot" }), &here, &resolve).unwrap();
        assert_eq!(r, Source::Region { slide: here.clone(), viewport: Viewport { x: 0.0, y: 0.0, w: 10.0, h: 20.0 }, label: "hot spot".into() });
        assert!(Source::parse(&json!({ "finding": 1, "slide": "nope" }), &here, &resolve).is_err());
        assert!(Source::parse(&json!({ "weird": 1 }), &here, &resolve).is_err());
    }

    #[test]
    fn a_question_waits_for_its_answer_and_only_one_at_a_time() {
        let mut c = Copilot { backend: Backend::Agent, threads: HashMap::new(), pending: None, draft: TextEdit::default(), replies: Inbox::new(), waiters: Vec::new(), agent_seen: None, delivered: false, next_id: 0 };
        let (tx, rx) = std::sync::mpsc::channel();
        c.next_question(0.0, 30.0, tx);
        let id = c.ask("HS-1", PathBuf::from("/case/HE.svs"), "Is there capsular invasion?", Said::Dictated, json!({})).unwrap();
        // The waiting agent hears it at once.
        assert_eq!(rx.recv().unwrap()["question"]["question"], "Is there capsular invasion?");
        assert!(c.delivered());
        assert!(c.ask("HS-1", PathBuf::from("/case/HE.svs"), "Another?", Said::Typed, json!({})).is_err());
        assert!(c.answer(id + 1, Answer { text: "x".into(), sources: vec![] }, &resolve).is_err());
        c.answer(id, Answer { text: " No; see the box. ".into(), sources: vec![json!({ "finding": 1 })] }, &resolve).unwrap();
        let t = c.thread("HS-1");
        assert_eq!(t.len(), 2);
        assert_eq!((t[1].role, t[1].text.as_str(), t[1].sources.len()), (Role::Copilot, "No; see the box.", 1));
        assert!(c.pending().is_none());
    }

    #[test]
    fn a_late_reply_to_a_stopped_question_leaves_the_next_alone() {
        let mut c = Copilot { backend: Backend::Agent, threads: HashMap::new(), pending: None, draft: TextEdit::default(), replies: Inbox::new(), waiters: Vec::new(), agent_seen: None, delivered: false, next_id: 0 };
        let first = c.ask("HS-1", PathBuf::from("/case/HE.svs"), "First?", Said::Typed, json!({})).unwrap();
        c.cancel();
        let second = c.ask("HS-1", PathBuf::from("/case/HE.svs"), "Second?", Said::Typed, json!({})).unwrap();
        c.replies.push(Reply { id: first, answer: Ok(Answer { text: "late".into(), sources: vec![] }) });
        c.take_replies(&resolve);
        assert_eq!(c.pending().map(|q| q.id), Some(second));
    }

    #[test]
    fn command_answers_read_as_json_or_text() {
        let a = parse_answer(r#"{"answer": "Likely reactive.", "sources": [{"finding": 3}]}"#);
        assert_eq!((a.text.as_str(), a.sources.len()), ("Likely reactive.", 1));
        assert_eq!(parse_answer("  plain words \n").text, "plain words");
    }
}
