//! Agents and scripts drive the running viewer through its control channel (`wsi-control`): a
//! thread per connection reads requests and hands them to the UI thread through an inbox, which
//! `poll` answers between frames, so a command changes the app exactly as a click would.
//!
//! The channel is private to this user and exists while the app runs; a second viewer leaves
//! the first one's channel alone.

use crate::annotations::{Kind, PALETTE};
use crate::app::{App, Front, Tool};
use crate::observations::Said;
use crate::pane::{Pane, Start, format_mag};
use crate::services::Inbox;
use rune::Tx;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use wsi_control::{err, ok};
use wsi_render::Adjust;
use wsi_render::viewport::zoom_for_magnification;

/// A request, and where its reply goes.
pub struct Command {
    pub req: Value,
    pub reply: Sender<Value>,
}

/// The longest a connection waits for a reply (a `wait` or an `export` of a big view).
const REPLY_TIMEOUT: Duration = Duration::from_secs(600);

/// Starts listening; the commands land in `inbox`. Off for headless captures, with
/// `WSI_CONTROL=off`, and when another viewer already listens.
pub fn start(inbox: Arc<Inbox<Command>>) {
    if rune::is_headless() || std::env::var("WSI_CONTROL").is_ok_and(|v| v == "off") {
        return;
    }
    let spawned = std::thread::Builder::new().name("eosin-control".into()).spawn(move || match wsi_control::channel::listen() {
        Ok(listener) => loop {
            let Ok(conn) = listener.accept() else { continue };
            let inbox = inbox.clone();
            let _ = std::thread::Builder::new().name("eosin-control-conn".into()).spawn(move || serve(&conn, &inbox));
        },
        Err(e) => eprintln!("eosin: the control channel isn't available: {e}"),
    });
    if let Err(e) = spawned {
        eprintln!("eosin: couldn't start the control thread: {e}");
    }
}

fn serve(conn: &wsi_control::channel::Conn, inbox: &Inbox<Command>) {
    let mut out = conn;
    for line in BufReader::new(conn).lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => {
                let (tx, rx) = channel();
                inbox.push(Command { req, reply: tx });
                rx.recv_timeout(REPLY_TIMEOUT).unwrap_or_else(|_| err("the viewer didn't answer"))
            }
            Err(e) => err(format!("not JSON: {e}")),
        };
        let mut s = reply.to_string();
        s.push('\n');
        if out.write_all(s.as_bytes()).is_err() {
            return;
        }
    }
}

/// Takes the channel down as the app quits (only if this viewer opened it).
pub fn stop() {
    wsi_control::channel::release();
}

// ---- On the UI thread ----------------------------------------------------------------------

/// Answers `cmd`, now or (for `wait`, `export` and `count_cells`) once it's done. Whether the view changed.
pub fn handle(s: &mut App, cmd: Command, tx: &mut Tx) -> bool {
    // A screen capture runs only once the reader allowed it; until then it waits (and the view
    // asks).
    let Some(cmd) = s.captures.admit(cmd) else { return true };
    let req = cmd.req;
    let name = req.get("cmd").and_then(Value::as_str).unwrap_or("").to_string();
    if !wsi_control::offered(&name) {
        let _ = cmd.reply.send(err(format!("{name} is archived in this build")));
        return false;
    }
    if moves_view(&name) {
        // What shows until the reader acts is the agent's doing, not where the reader looked.
        s.layer.agent_driving(true);
    }
    let reply = match name.as_str() {
        "state" => Some(ok(state(s))),
        "cache" => {
            if req.get("sweep").and_then(Value::as_bool) == Some(true) {
                s.services.sweep_cache();
            }
            let r = &s.services.registry;
            let mut keys: Vec<String> = r.cache_keys().into_iter().collect();
            keys.sort();
            Some(ok(json!({ "root": r.cache_root(), "protected": keys, "disk_cache": disk_cache_json(s) })))
        }
        "library" => Some(match str_arg(&req, "path") {
            Some(p) => {
                s.open_library(Path::new(&p));
                match &s.library_error {
                    Some(e) => err(e),
                    None => ok(json!({ "cases": s.library.as_ref().map_or(0, |l| l.cases.len()), "slides": s.library.as_ref().map_or(0, |l| l.slide_count()) })),
                }
            }
            None => err("library needs {path}"),
        }),
        "open" => Some(open(s, &req)),
        "view" => Some(view(s, &req)),
        "step" => {
            let slides = req.get("slides").and_then(Value::as_i64).unwrap_or(0) as isize;
            let cases = req.get("cases").and_then(Value::as_i64).unwrap_or(0) as isize;
            if s.tab().is_none() {
                Some(err("no viewer tab in front"))
            } else {
                s.step_slide(cases, slides);
                Some(ok(state(s)))
            }
        }
        "link" => Some(match s.tab().map(|t| t.linked) {
            Some(linked) => {
                let on = req.get("on").and_then(Value::as_bool).unwrap_or(!linked);
                if on != linked {
                    s.toggle_link();
                }
                ok(json!({ "linked": on }))
            }
            None => err("no viewer tab in front"),
        }),
        "measure" => Some(measure(s, &req)),
        "count_cells" => count_cells(s, &req, cmd.reply.clone()),
        "zoom" => Some(zoom(s, &req)),
        "pan" => Some(pan(s, &req)),
        "fit" => Some(match s.tab() {
            Some(_) => {
                s.fit();
                s.refresh();
                ok(json!({}))
            }
            None => err("no viewer tab in front"),
        }),
        "switch" => Some(switch(s, &req)),
        "add_pane" => Some(match s.tab().map(|t| t.panes.len()) {
            None => err("no viewer tab in front"),
            Some(n) if n >= crate::app::MAX_PANES => err(format!("a tab compares {} slides at most", crate::app::MAX_PANES)),
            Some(_) => {
                match str_arg(&req, "name").or_else(|| str_arg(&req, "path")) {
                    Some(name) => match find_slide(s, &name) {
                        Some(p) => s.add_pane_with(&p),
                        None => return reply_now(cmd.reply, err(format!("no slide {name:?}")), s),
                    },
                    None => s.add_pane(),
                }
                ok(json!({ "panes": s.tab().map_or(0, |t| t.panes.len()) }))
            }
        }),
        "close_pane" => Some(match pane_index(s, &req) {
            Ok(i) => {
                s.close_pane(i);
                ok(json!({ "panes": s.tab().map_or(0, |t| t.panes.len()) }))
            }
            Err(e) => e,
        }),
        "tool" => Some(match str_arg(&req, "tool").as_deref() {
            Some("pan") => set_tool(s, Tool::Pan),
            Some("ruler" | "measure") => set_tool(s, Tool::Ruler),
            Some("count") => set_tool(s, Tool::Count),
            Some("mark") => set_tool(s, Tool::Mark),
            Some("box" | "rect") => set_tool(s, Tool::Box),
            _ => err("tool needs {tool: pan | ruler | count | mark | box}"),
        }),
        "adjust" => Some(adjust(s, &req)),
        "mark" | "annotate" => Some(annotate(s, &req, name == "mark")),
        "annotations" => Some(match pane_index(s, &req) {
            Ok(i) => {
                let path = s.tab().expect("a tab").panes[i].path.clone();
                ok(json!({ "slide": path, "annotations": s.annotations.of(&path) }))
            }
            Err(e) => e,
        }),
        "delete_annotation" | "clear_annotations" => Some(match pane_index(s, &req) {
            Ok(i) => {
                let path = s.tab().expect("a tab").panes[i].path.clone();
                let id = if name == "clear_annotations" { None } else { req.get("id").and_then(Value::as_u64) };
                if name == "delete_annotation" && id.is_none() {
                    err("delete_annotation needs {id}")
                } else {
                    match s.annotations.remove(&path, id) {
                        Ok(n) => ok(json!({ "removed": n })),
                        Err(e) => err(e),
                    }
                }
            }
            Err(e) => e,
        }),
        "observe" => Some(match str_arg(&req, "text") {
            Some(t) => match s.observe(&t, Said::Agent) {
                Ok(o) => ok(json!({ "observation": o })),
                Err(e) => err(e),
            },
            None => err("observe needs {text}"),
        }),
        "observations" => Some(match pane_index(s, &req) {
            Ok(i) => observations(s, i),
            Err(e) => e,
        }),
        "ask" => Some(match str_arg(&req, "text") {
            Some(t) => match s.ask_copilot(&t, Said::Agent) {
                Ok(id) => ok(json!({ "id": id })),
                Err(e) => err(e),
            },
            None => err("ask needs {text}"),
        }),
        "next_question" => {
            let now = tx.clock();
            let wait = req.get("wait_ms").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 300_000.0) / 1000.0;
            s.copilot.next_question(now, now + wait, cmd.reply.clone());
            if wait > 0.0 {
                tx.wake_after(Duration::from_secs_f64(wait));
            }
            None
        }
        "answer" => Some(match (req.get("id").and_then(Value::as_u64), str_arg(&req, "text")) {
            (Some(id), Some(text)) => {
                let sources = req.get("sources").and_then(Value::as_array).cloned().unwrap_or_default();
                match s.answer_copilot(id, crate::copilot::Answer { text, sources }) {
                    Ok(()) => ok(json!({})),
                    Err(e) => err(e),
                }
            }
            _ => err("answer needs {id, text, sources?}"),
        }),
        "screenshot" => match str_arg(&req, "path") {
            Some(p) => {
                let max_side = req.get("max_side").and_then(Value::as_u64).map(|m| m as u32);
                let id = s.pending.hold(tx.clock() + SCREENSHOT_SECONDS, cmd.reply.clone());
                tx.wake_after(Duration::from_secs_f64(SCREENSHOT_SECONDS));
                crate::export::screenshot(tx, PathBuf::from(p), max_side, id);
                // The capture is of the next frame: make sure there is one.
                s.refresh();
                return true;
            }
            None => Some(err("screenshot needs {path}")),
        },
        "export" => export(s, &req, cmd.reply.clone()),
        "wait" => {
            let ms = req.get("timeout_ms").and_then(Value::as_f64).unwrap_or(30_000.0);
            // The wall clock: the window's frame clock stands still while nothing draws.
            s.waits.push((std::time::Instant::now() + Duration::from_secs_f64(ms.max(0.0) / 1000.0), cmd.reply.clone()));
            tx.wake_after(Duration::from_millis(ms as u64));
            None
        }
        "show" => Some(match req.get("tab").and_then(Value::as_u64) {
            Some(t) => handle_show(s, t),
            None => err("show needs {tab}: 0 for the library, 1.. for viewer tabs"),
        }),
        "close" => {
            let i = req.get("tab").and_then(Value::as_u64).map(|t| t as usize - 1).or(match s.front {
                Front::Viewer(i) => Some(i),
                Front::Library => None,
            });
            Some(match i {
                Some(i) if i < s.tabs.len() => {
                    s.close_tab(i);
                    ok(json!({}))
                }
                _ => err("no such tab"),
            })
        }
        "quit" => {
            let _ = cmd.reply.send(ok(json!({})));
            stop();
            tx.quit();
            return false;
        }
        "" => Some(err("missing \"cmd\"")),
        other => Some(err(format!("unknown command {other:?}; known: {}", wsi_control::COMMANDS.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")))),
    };
    if let Some(r) = reply {
        let _ = cmd.reply.send(r);
    }
    s.refresh();
    true
}

/// A pane's slide as read so far: the observations, the steps of the read (where it was looked
/// at, as Pathology-CoT commands) and their summary, and where the capture log is.
fn observations(s: &mut App, i: usize) -> Value {
    let path = s.tab().expect("a tab").panes[i].path.clone();
    let notes = s.observations.of(&path).to_vec();
    let read = s.read_of(&path).map(|(steps, summary)| json!({ "steps": steps, "summary": summary }));
    ok(json!({ "slide": path, "observations": notes, "read": read, "capture_log": s.layer.file() }))
}

/// Whether a command can change what the reader sees (the slide, pane, tab or view).
fn moves_view(cmd: &str) -> bool {
    matches!(cmd, "library" | "open" | "view" | "step" | "link" | "zoom" | "pan" | "fit" | "switch" | "add_pane" | "close_pane" | "show" | "close")
}

fn reply_now(reply: Sender<Value>, v: Value, s: &mut App) -> bool {
    let _ = reply.send(v);
    s.refresh();
    true
}

fn set_tool(s: &mut App, tool: Tool) -> Value {
    if !tool.available() {
        return err(format!("the {} tool is archived in this build", format!("{tool:?}").to_lowercase()));
    }
    s.tool = tool;
    ok(json!({ "tool": format!("{tool:?}").to_lowercase() }))
}

/// Display adjustment of a pane's slide: the fields given change, the rest stay; `reset` first
/// returns to the scan as is; `case` applies the result to every slide of the case.
fn adjust(s: &mut App, req: &Value) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let path = s.tab().expect("a tab").panes[i].path.clone();
    let mut a = if req.get("reset").and_then(Value::as_bool) == Some(true) { Adjust::NONE } else { s.adjustment(&path) };
    let fields: [(&str, &mut f32); 4] = [("brightness", &mut a.brightness), ("contrast", &mut a.contrast), ("gamma", &mut a.gamma), ("saturation", &mut a.saturation)];
    for (key, field) in fields {
        if let Some(v) = f64_arg(req, key) {
            *field = v as f32;
        }
    }
    let slides = if req.get("case").and_then(Value::as_bool) == Some(true) {
        s.set_case_adjustment(&path, a)
    } else {
        s.set_adjustment(&path, a);
        1
    };
    ok(json!({ "adjust": adjust_json(s.adjustment(&path)), "slides": slides }))
}

fn adjust_json(a: Adjust) -> Value {
    json!({ "brightness": a.brightness, "contrast": a.contrast, "gamma": a.gamma, "saturation": a.saturation })
}

/// A slide by path, or by file name in the library.
fn find_slide(s: &App, name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(name);
    if p.is_file() {
        return Some(p);
    }
    s.library.as_ref()?.slides().find(|e| e.stem.eq_ignore_ascii_case(name)).map(|e| e.path.clone())
}

/// Zoom by a factor (2 in, 0.5 out) about the view's centre or a slide point, or to a
/// magnification.
fn zoom(s: &mut App, req: &Value) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    if let Some(mag) = f64_arg(req, "mag") {
        return view(s, &json!({ "pane": i, "mag": mag }));
    }
    let Some(factor) = f64_arg(req, "factor").filter(|f| f.is_finite() && *f > 0.0) else { return err("zoom needs {factor} (2 zooms in, 0.5 out) or {mag}") };
    let Some(p) = s.tab().map(|t| &t.panes[i]) else { return err("no viewer tab in front") };
    let Some(c) = p.camera else { return err("the slide isn't shown yet; `wait` first") };
    let anchor = match (f64_arg(req, "x"), f64_arg(req, "y")) {
        (Some(x), Some(y)) => c.slide_to_screen(p.view, [x, y]),
        _ => [p.view[0] * 0.5, p.view[1] * 0.5],
    };
    s.zoom(i, factor, anchor, req.get("alone").and_then(Value::as_bool).unwrap_or(false));
    s.refresh();
    ok(json!({ "pane": pane_json(s, i) }))
}

/// Pan by screen points (`dx`, `dy`: the content moves that way) or a fraction of the view
/// (`fx`, `fy`).
fn pan(s: &mut App, req: &Value) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let Some(view) = s.tab().map(|t| t.panes[i].view) else { return err("no viewer tab in front") };
    let dx = f64_arg(req, "dx").or_else(|| f64_arg(req, "fx").map(|f| f * view[0])).unwrap_or(0.0);
    let dy = f64_arg(req, "dy").or_else(|| f64_arg(req, "fy").map(|f| f * view[1])).unwrap_or(0.0);
    s.pan(i, [dx, dy], req.get("alone").and_then(Value::as_bool).unwrap_or(false));
    s.refresh();
    ok(json!({ "pane": pane_json(s, i) }))
}

/// Switch what's shown: a tab, a slide by name (in the focused pane), or the next/previous slide
/// or case.
fn switch(s: &mut App, req: &Value) -> Value {
    if let Some(name) = str_arg(req, "name").or_else(|| str_arg(req, "slide_name")) {
        let Some(path) = find_slide(s, &name) else { return err(format!("no slide {name:?}")) };
        if s.tab().is_some() {
            s.swap_slide(&path);
        } else {
            s.open_tab(&[path], Start::Fit);
        }
        return ok(state(s));
    }
    if let Some(t) = req.get("tab").and_then(Value::as_u64) {
        return handle_show(s, t);
    }
    let slides = req.get("slide").or_else(|| req.get("slides")).and_then(Value::as_i64).unwrap_or(0) as isize;
    let cases = req.get("case").or_else(|| req.get("cases")).and_then(Value::as_i64).unwrap_or(0) as isize;
    if slides == 0 && cases == 0 {
        return err("switch needs {name}, {tab}, {slide: ±n} or {case: ±n}");
    }
    if s.tab().is_none() {
        s.move_selection(cases, slides);
        return ok(json!({ "selected": s.entry(s.sel).map(|e| e.path.clone()) }));
    }
    s.step_slide(cases, slides);
    ok(state(s))
}

fn handle_show(s: &mut App, tab: u64) -> Value {
    match tab {
        0 => s.show(Front::Library),
        i if (i as usize) <= s.tabs.len() => s.show(Front::Viewer(i as usize - 1)),
        _ => return err("no such tab: 0 is the library, 1.. the viewer tabs"),
    }
    ok(json!({ "front": tab }))
}

/// Marks a point, or annotates a box or line, in level-0 pixels.
fn annotate(s: &mut App, req: &Value, mark: bool) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let kind = if mark { Kind::Point } else { match str_arg(req, "kind").as_deref().and_then(Kind::parse) {
        Some(k) => k,
        None => return err("annotate needs {kind: point | rect | line}"),
    } };
    let points: Vec<[f64; 2]> = match (point_arg(req, "at"), req.get("points").and_then(Value::as_array)) {
        (Some(p), _) => vec![p],
        (None, Some(a)) => a.iter().filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?])).collect(),
        _ => match (f64_arg(req, "x"), f64_arg(req, "y")) {
            (Some(x), Some(y)) => vec![[x, y]],
            _ => return err("give the place: {x, y}, {at: [x, y]} or {points: [[x, y], ..]} in level-0 pixels"),
        },
    };
    let label = str_arg(req, "label").unwrap_or_default();
    let color = str_arg(req, "color").unwrap_or_else(|| PALETTE[s.ink.min(PALETTE.len() - 1)].0.to_string());
    let path = s.tab().expect("a tab").panes[i].path.clone();
    match s.annotations.add(&path, kind, points, label, &color) {
        Ok(a) => ok(json!({ "annotation": a })),
        Err(e) => err(e),
    }
}

/// Replies that a later frame answers (a screenshot needs a drawn frame), each with a
/// deadline: a hidden or minimised window draws nothing, and the caller must hear so.
#[derive(Default)]
pub struct Pending {
    next: u64,
    items: Vec<(u64, f64, Sender<Value>)>,
}

impl Pending {
    /// Holds `reply` until `due` (on the runtime clock); returns the id that claims it.
    pub fn hold(&mut self, due: f64, reply: Sender<Value>) -> u64 {
        self.next += 1;
        self.items.push((self.next, due, reply));
        self.next
    }

    /// The reply held as `id`, unless it already timed out.
    pub fn take(&mut self, id: u64) -> Option<Sender<Value>> {
        let at = self.items.iter().position(|(i, ..)| *i == id)?;
        Some(self.items.swap_remove(at).2)
    }

    /// Answers every reply past its deadline with `why`.
    pub fn expire(&mut self, now: f64, why: &str) {
        self.items.retain(|(_, due, reply)| {
            if now >= *due {
                let _ = reply.send(err(why));
                false
            } else {
                true
            }
        });
    }
}

/// How long a screenshot waits for the window to draw.
pub const SCREENSHOT_SECONDS: f64 = 5.0;

/// Answers the `wait`s that are due: settled, or out of time; and times out held replies.
pub fn answer_waits(s: &mut App, now: f64) {
    s.pending.expire(now, "the window drew no frame in time: it is hidden, minimised or on another Space; show it and retry");
    if s.waits.is_empty() {
        return;
    }
    let settled = s.settled();
    let state = state(s);
    let building: Vec<(String, f32)> = s
        .tab()
        .map(|t| t.panes.iter().filter_map(|p| Some((p.path.file_name()?.to_string_lossy().into_owned(), p.building()?))).collect())
        .unwrap_or_default();
    let note = crate::pane::building_note(&building);
    let panes: Vec<&Pane> = s.tabs.iter().flat_map(|t| &t.panes).collect();
    let reason = unsettled_reason(&panes, !building.is_empty());
    let now = std::time::Instant::now();
    s.waits.retain(|(due, reply)| match wait_answer(settled, now, *due) {
        Some(true) => {
            let _ = reply.send(ok(json!({ "settled": true, "state": state })));
            false
        }
        Some(false) => {
            let _ = reply.send(ok(json!({ "settled": false, "reason": reason, "building": note, "state": state })));
            false
        }
        None => true,
    });
}

/// What a `wait` due at `due` answers now: settled, out of time (not settled), or nothing yet.
fn wait_answer(settled: bool, now: std::time::Instant, due: std::time::Instant) -> Option<bool> {
    if settled {
        Some(true)
    } else if now >= due {
        Some(false)
    } else {
        None
    }
}

/// Why the viewer isn't settled, in a line an agent can act on. `building`: a slide on screen
/// is still building its pyramid.
fn unsettled_reason(panes: &[&Pane], building: bool) -> String {
    let name = |p: &Pane| p.path.file_name().map_or_else(|| p.path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let opening: Vec<String> = panes.iter().filter(|p| p.slide.is_none() && p.error.is_none()).map(|p| name(p)).collect();
    if !opening.is_empty() {
        return format!("slide not open yet: {}", opening.join(", "));
    }
    let failed: Vec<String> = panes.iter().filter_map(|p| Some(format!("{}: {}", name(p), p.error.as_ref()?))).collect();
    if !failed.is_empty() {
        return format!("slide could not open: {}", failed.join("; "));
    }
    if building {
        return "pyramid still building".into();
    }
    if panes.iter().any(|p| p.cells.as_ref().is_some_and(|c| c.counting())) {
        return "cells still being counted".into();
    }
    "tiles still loading".into()
}

fn str_arg(req: &Value, key: &str) -> Option<String> {
    req.get(key).and_then(Value::as_str).map(str::to_string)
}

fn f64_arg(req: &Value, key: &str) -> Option<f64> {
    req.get(key).and_then(Value::as_f64)
}

fn point_arg(req: &Value, key: &str) -> Option<[f64; 2]> {
    let a = req.get(key)?.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

/// The pane a request names (`pane`), else the focused one.
fn pane_index(s: &App, req: &Value) -> Result<usize, Value> {
    let t = s.tab().ok_or_else(|| err("no viewer tab in front"))?;
    let i = req.get("pane").and_then(Value::as_u64).map_or(t.focus, |p| p as usize);
    if i < t.panes.len() { Ok(i) } else { Err(err(format!("no pane {i}: the tab has {}", t.panes.len()))) }
}

fn open(s: &mut App, req: &Value) -> Value {
    let paths: Vec<PathBuf> = match req.get("paths").or_else(|| req.get("path")) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(PathBuf::from).collect(),
        Some(Value::String(p)) => vec![PathBuf::from(p)],
        _ => return err("open needs {paths: [..]}"),
    };
    // A bare name opens that slide of the library.
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .map(|p| if p.is_file() { p } else { s.library.as_ref().and_then(|l| l.slides().find(|e| e.stem.eq_ignore_ascii_case(&p.to_string_lossy())).map(|e| e.path.clone())).unwrap_or(p) })
        .collect();
    if let Some(missing) = paths.iter().find(|p| !p.is_file()) {
        return err(format!("no such slide: {}", missing.display()));
    }
    let start = match (f64_arg(req, "mag"), f64_arg(req, "x"), f64_arg(req, "y")) {
        (Some(mag), Some(x), Some(y)) => Start::Point { mag, center: [x, y] },
        (Some(mag), _, _) => Start::Mag { mag, at: [0.5, 0.5] },
        _ => Start::Fit,
    };
    s.open_tab(&paths, start);
    ok(json!({ "tab": s.tabs.len(), "panes": paths.len() }))
}

fn view(s: &mut App, req: &Value) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    if req.get("fit").and_then(Value::as_bool) == Some(true) {
        s.fit();
    }
    if let (Some(x), Some(y)) = (f64_arg(req, "x"), f64_arg(req, "y")) {
        let size = s.tab().and_then(|t| t.panes[i].size());
        match size {
            Some(size) => s.center_on(i, [x / size.0 as f64, y / size.1 as f64]),
            None => return err("the slide isn't open yet; `wait` first"),
        }
    }
    if let Some(mag) = f64_arg(req, "mag") {
        let scale = s.scale;
        let Some(t) = s.tab_mut() else { return err("no viewer tab in front") };
        let p = &mut t.panes[i];
        let Some(objective) = p.objective() else { return err("the slide's objective is unknown") };
        p.set_zoom(zoom_for_magnification(mag, scale, objective), scale);
        s.sync_zoom(i);
    }
    s.refresh();
    ok(json!({ "pane": pane_json(s, i) }))
}

fn measure(s: &mut App, req: &Value) -> Value {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let (Some(a), Some(b)) = (point_arg(req, "from"), point_arg(req, "to")) else { return err("measure needs {from: [x, y], to: [x, y]}") };
    let Some(t) = s.tab_mut() else { return err("no viewer tab in front") };
    let p = &mut t.panes[i];
    p.ruler = Some([a, b]);
    match p.ruler_length() {
        Some((um, px)) => ok(json!({ "microns": um, "pixels": px, "calibrated": um.is_some() })),
        None => err("nothing measured"),
    }
}

/// Counts the cells in a box; the reply comes when they are.
fn count_cells(s: &mut App, req: &Value, reply: Sender<Value>) -> Option<Value> {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return Some(e),
    };
    let (Some(a), Some(b)) = (point_arg(req, "from"), point_arg(req, "to")) else { return Some(err("count_cells needs {from: [x, y], to: [x, y]}")) };
    crate::cells::start(s, i, a, b, Some(reply));
    None
}

fn export(s: &mut App, req: &Value, reply: Sender<Value>) -> Option<Value> {
    let i = match pane_index(s, req) {
        Ok(i) => i,
        Err(e) => return Some(e),
    };
    let Some(path) = str_arg(req, "path") else { return Some(err("export needs {path}")) };
    let Some(job) = crate::export::job(s, i) else { return Some(err("the pane has nothing to export yet; `wait` first")) };
    let max_side = req.get("max_side").and_then(Value::as_u64).map(|m| m as u32);
    crate::export::render_to(s, job.at_most(max_side), PathBuf::from(path), Some(reply));
    None
}

fn pane_json(s: &App, i: usize) -> Value {
    let Some(p) = s.tab().and_then(|t| t.panes.get(i)) else { return Value::Null };
    pane_value(s, p)
}

fn pane_value(s: &App, p: &Pane) -> Value {
    let entry = s.locate(&p.path).and_then(|at| s.entry(at));
    let c = p.camera;
    let visible = c.map(|c| c.visible(p.view));
    json!({
        "path": p.path,
        "stain": entry.map(|e| &e.name.stain),
        "note": entry.and_then(|e| e.name.note.as_ref()),
        "case": entry.and_then(|e| e.name.case.clone()),
        "open": p.slide.is_some(),
        "opening": opening_json(p),
        "error": p.error,
        "size": p.size().map(|(w, h)| [w, h]),
        "center": c.map(|c| c.center),
        "visible": visible,
        "zoom": c.map(|c| c.zoom),
        "magnification": p.magnification(s.scale),
        "magnification_label": p.magnification(s.scale).map(|m| mag_label(m, p.digital_zoom(s.scale))),
        "digital_zoom": p.digital_zoom(s.scale),
        "um_per_px": p.mpp(),
        "level": p.plan.level,
        "tiles_drawn": p.plan.draw.len(),
        "sharp": p.plan.sharp,
        "view": p.view,
        "building": p.building(),
        "ruler_um": p.ruler_length().and_then(|(um, _)| um),
        "cells": p.cells.as_ref().map(|c| c.json()),
        "adjust": adjust_json(s.adjustment(&p.path)),
    })
}

/// A pending open that is slow: how long it has waited and what is likely holding it.
fn opening_json(p: &Pane) -> Value {
    use crate::pane::{OPEN_SLOW_NOTE, Opening, opening_after};
    match p.opening.map(|t| (t.elapsed(), opening_after(t.elapsed()))) {
        Some((waited, Opening::Slow | Opening::TimedOut)) => json!({ "since_ms": waited.as_millis() as u64, "note": OPEN_SLOW_NOTE }),
        _ => Value::Null,
    }
}

/// A magnification label that says when the view is past the scan's own resolution.
fn mag_label(mag: f64, digital: Option<f64>) -> String {
    match digital {
        Some(_) => format!("{} (digital zoom)", format_mag(mag)),
        None => format_mag(mag),
    }
}

/// The pyramid cache on disk as the last housekeeping sweep left it (none before the first).
fn disk_cache_json(s: &App) -> Value {
    match &s.disk_cache {
        Some((sum, swept)) => json!({
            "root": s.services.registry.cache_root(),
            "entries": sum.entries,
            "bytes": sum.bytes,
            "budget": sum.budget,
            "orphans": sum.orphans,
            "unmatched": { "entries": sum.unmatched, "bytes": sum.unmatched_bytes },
            "last_sweep": { "removed": swept.removed, "bytes": swept.bytes },
        }),
        None => json!({ "root": s.services.registry.cache_root(), "sweeping": true }),
    }
}

pub fn state(s: &App) -> Value {
    let st = s.loader.stats();
    let tabs: Vec<Value> = s
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| json!({ "tab": i + 1, "linked": t.linked, "focus": t.focus, "panes": t.panes.iter().map(|p| pane_value(s, p)).collect::<Vec<_>>() }))
        .collect();
    json!({
        "front": match s.front { Front::Library => 0, Front::Viewer(i) => i + 1 },
        "library": s.library.as_ref().map(|l| json!({
            "root": l.root,
            "cases": l.cases.iter().map(|c| json!({ "name": c.name, "slides": c.slides.iter().map(|e| json!({ "path": e.path, "stain": e.name.stain, "note": e.name.note, "block": e.name.block })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        })),
        "tabs": tabs,
        "settled": s.settled(),
        "tool": format!("{:?}", s.tool).to_lowercase(),
        "color": PALETTE[s.ink.min(PALETTE.len() - 1)].0,
        "cache": { "bytes": st.cache.bytes, "budget": st.cache.budget, "tiles": st.cache.entries, "evicted": st.cache.evicted, "queued": st.queued, "decoding": st.in_flight, "decoded": st.decoded },
        "building": s.services.building(),
        "disk_cache": disk_cache_json(s),
        "panel": s.panel.map(|p| p.title()),
        "reading": {
            "recording": s.layer.recording(),
            "capture_log": s.layer.file(),
        },
        "ask": { "waiting": s.copilot.pending().map(|q| json!({ "id": q.id, "question": q.text })) },
        "voice": { "hex": s.voice.available(), "state": format!("{:?}", s.voice.state) },
        "update": s.updater.describe(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_wait_holds_until_settled_or_its_deadline() {
        let now = Instant::now();
        let due = now + Duration::from_secs(180);
        assert_eq!(wait_answer(false, now, due), None, "not settled and in time: keep waiting");
        assert_eq!(wait_answer(false, now + Duration::from_secs(179), due), None);
        assert_eq!(wait_answer(false, due, due), Some(false), "out of time");
        assert_eq!(wait_answer(true, now, due), Some(true), "settled answers at once");
    }

    #[test]
    fn an_unsettled_wait_says_why() {
        let mut a = Pane::new(1, PathBuf::from("/slides/AB-1001.tiff"), Start::Fit);
        let mut b = Pane::new(2, PathBuf::from("/slides/AB-1002.svs"), Start::Fit);
        assert_eq!(unsettled_reason(&[&a, &b], false), "slide not open yet: AB-1001.tiff, AB-1002.svs");
        a.error = Some("not a slide".into());
        b.error = Some(crate::pane::OPEN_TIMEOUT_ERROR.into());
        let r = unsettled_reason(&[&a, &b], false);
        assert!(r.starts_with("slide could not open: AB-1001.tiff: not a slide; AB-1002.svs: "), "{r}");
        assert!(r.contains("Files and Folders"), "{r}");
        assert_eq!(unsettled_reason(&[], true), "pyramid still building");
    }

    #[test]
    fn a_slow_open_shows_and_digital_zoom_is_labelled() {
        let mut p = Pane::new(1, PathBuf::from("AB-1001.tiff"), Start::Fit);
        assert_eq!(opening_json(&p), Value::Null, "a fresh open says nothing yet");
        p.opening = Instant::now().checked_sub(Duration::from_secs(5));
        let o = opening_json(&p);
        assert!(o["since_ms"].as_u64().unwrap() >= 5000, "{o}");
        assert!(o["note"].as_str().unwrap().contains("macOS may be asking"), "{o}");
        p.opening = None;
        assert_eq!(opening_json(&p), Value::Null, "the open landed");
        assert_eq!(mag_label(41.0, Some(2.05)), "41x (digital zoom)");
        assert_eq!(mag_label(6.9, None), "6.9x");
    }
}
