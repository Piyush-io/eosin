//! `eosin mcp`: an MCP server on stdio whose tools are the viewer's own commands. It drives the
//! Eosin window when one is open, so the person sees what the agent does; with none it answers
//! from its own [`Desk`], so the app needn't run.
//!
//! The tool list and every reply are read by a model, each turn again, so both are kept short
//! (see [`crate::reply`]), and a move can bring its image back in the same call.

use crate::agent::{TIMEOUT, launch};
use crate::cache_cmd;
use crate::desk::Desk;
use crate::reply;
use serde_json::{Value, json};
use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};
use wsi_control::{ClientError, offered, request};
use wsi_slide::cache;

/// The longest side of an image sent back, in pixels, unless the agent asks for another.
const IMAGE_SIDE: u32 = 1280;
/// How long an open waits for its slides, and a move that shows its view for the view.
const OPEN_MS: u64 = 3_000;
const LOOK_MS: u64 = 10_000;

const INSTRUCTIONS: &str = "Eosin, a whole-slide pathology viewer. Start with open_slides or open_library; no window is needed (an open Eosin window is used if there is one). Points are [x, y] in level-0 pixels: the slide at full resolution. pane is a compare tab's pane from 0 (default: the focused one). image: true also returns the view as an image, in the same call. Find tissue on the whole slide, then go in.";

/// Tools whose reply can bring the view's image (`image: true`).
const LOOKS: [&str; 8] = ["open_slides", "zoom", "pan", "go_to", "fit", "switch", "compare_add", "adjust_display"];

/// Tools this process answers itself.
const LOCAL: [&str; 2] = ["launch_viewer", "cache"];

/// The tools offered.
fn tools() -> Vec<Value> {
    all_tools().into_iter().filter(|t| t["name"].as_str().and_then(|n| command(n, &Value::Null)).is_none_or(|req| req["cmd"].as_str().is_some_and(offered))).collect()
}

/// Every tool, archived ones included: name, description, and its arguments' JSON Schema
/// properties (and the required).
fn all_tools() -> Vec<Value> {
    let (num, int, yes, txt) = (json!({ "type": "number" }), json!({ "type": "integer" }), json!({ "type": "boolean" }), json!({ "type": "string" }));
    let (xy, pane) = (num.clone(), int.clone());
    let pt = json!({ "type": "array", "items": num });
    let color = json!({ "type": "string", "description": "yellow, green, cyan, orange, red, white or #rrggbb" });
    let t = |name: &str, desc: &str, mut props: Value, required: &[&str]| {
        if LOOKS.contains(&name) {
            props["image"] = json!({ "type": "boolean" });
        }
        let mut schema = json!({ "type": "object", "properties": props });
        if !required.is_empty() {
            schema["required"] = json!(required);
        }
        json!({ "name": name, "description": desc, "inputSchema": schema })
    };
    vec![
        t("open_library", "Open a folder of slides (subfolders are cases) and list them.", json!({ "path": txt }), &["path"]),
        t("open_slides", "Open one slide, or 2-4 side by side and linked, in a new tab: paths, or names from the library.", json!({ "paths": { "type": "array", "items": txt }, "mag": num, "x": xy, "y": xy }), &["paths"]),
        t("go_to", "Centre on a point and/or set the magnification (10 is 10x).", json!({ "x": xy, "y": xy, "mag": num, "pane": pane }), &[]),
        t("zoom", "Zoom by factor (2 in, 0.5 out) about the centre or a point. alone: leave linked panes.", json!({ "factor": num, "x": xy, "y": xy, "pane": pane, "alone": yes }), &["factor"]),
        t("pan", "Move the content by fractions of the view: fx -0.5 shows what is half a view to the right.", json!({ "fx": num, "fy": num, "pane": pane, "alone": yes }), &[]),
        t("fit", "Show the whole slide in every pane.", json!({}), &[]),
        t("switch", "Show another slide in the focused pane: by name, or slide/case +-1 in the library. Or bring a tab to front.", json!({ "name": txt, "slide": int, "case": int, "tab": int }), &[]),
        t("compare_add", "Add a linked pane: a named slide, or the case's next.", json!({ "name": txt }), &[]),
        t("compare_remove", "Remove a pane.", json!({ "pane": pane }), &[]),
        t("link", "Link panes (they move together, in microns) or unlink them.", json!({ "on": yes }), &["on"]),
        t("close_tab", "Close a tab (default: the front one).", json!({ "tab": int }), &[]),
        t("viewer_state", "The library, tabs and panes now. case: list that case's slides.", json!({ "case": txt }), &[]),
        t("measure", "The distance between two points, in microns.", json!({ "from": pt, "to": pt, "pane": pane }), &["from", "to"]),
        t("count_cells", "Count cells in a box of two corners, at most 4 mm2; on a brown (DAB) stain such as Ki-67 also the percent positive. An estimate for research use only.", json!({ "from": pt, "to": pt, "pane": pane }), &["from", "to"]),
        t("adjust_display", "How a slide is shown (the file is unchanged): brightness -0.5..0.5, contrast 0.5..2, gamma 0.4..2.5, saturation 0..2. reset: start from the scan. case: all its slides.", json!({ "brightness": num, "contrast": num, "gamma": num, "saturation": num, "reset": yes, "case": yes, "pane": pane }), &[]),
        t("export_view", "One pane's view as an image. path: also save it there (.jpg or .png).", json!({ "path": txt, "pane": pane, "max_side": int }), &[]),
        t("screenshot", "All panes side by side as an image, counted cells outlined; with a window, the window. path: also save it there.", json!({ "path": txt, "max_side": int }), &[]),
        t("wait_until_drawn", "Wait until the slides are ready at every zoom; needed only when a reply says building.", json!({ "timeout_ms": int }), &[]),
        t("launch_viewer", "Show the Eosin window so a person can watch; open slides move to it.", json!({ "library": txt }), &[]),
        t("set_tool", "Window only: what a person's drag does.", json!({ "tool": { "type": "string", "enum": ["pan", "ruler", "count", "mark", "box"] } }), &["tool"]),
        t("read_observations", "Window only: how the person has read a pane's slide so far, as steps (place, magnification, time) and a summary.", json!({ "pane": pane }), &[]),
        t("cache", "The disk cache of built slide levels. prune tidies it, or by older_than (14d), max_size (2G), orphans, unmatched. adopt claims old entries for the slides in folders. clear removes all, or one slide's. Open slides are kept.", json!({ "action": { "type": "string", "enum": ["status", "prune", "adopt", "clear"] }, "slide": txt, "folders": { "type": "array", "items": txt }, "older_than": txt, "max_size": txt, "orphans": yes, "unmatched": yes, "dry_run": yes }), &["action"]),
        t("mark", "Drop a numbered mark at a slide point (level-0 px), with an optional label and colour. Saved with the slide.", json!({ "x": xy, "y": xy, "label": { "type": "string" }, "color": color, "pane": pane }), &["x", "y"]),
        t("annotate", "Annotate a region: kind 'rect' (two corners), 'line' (two ends; its length is shown) or 'point', in level-0 px, with a label and colour. Saved with the slide.", json!({ "kind": { "type": "string", "enum": ["point", "rect", "line"] }, "points": { "type": "array", "items": pt }, "label": { "type": "string" }, "color": color, "pane": pane }), &["kind", "points"]),
        t("list_annotations", "The marks and annotations on a pane's slide.", json!({ "pane": pane }), &[]),
        t("delete_annotation", "Remove one annotation by id.", json!({ "id": { "type": "integer" }, "pane": pane }), &["id"]),
        t("clear_annotations", "Remove every annotation on a pane's slide.", json!({ "pane": pane }), &[]),
        t("add_observation", "Note an observation at the focused pane's current view, kept with the slide (marked as yours, not the pathologist's).", json!({ "text": { "type": "string" } }), &["text"]),
        t("ask_question", "Put a question about the case in front into the viewer's Ask panel (as if the pathologist asked).", json!({ "text": { "type": "string" } }), &["text"]),
        t("next_question", "Be the viewer's case assistant: get the pathologist's question waiting in the Ask panel, or wait up to wait_ms for the next. It comes with the case's context (slides, findings, observations, the read so far; no pixels). Answer with answer_question.", json!({ "wait_ms": { "type": "integer", "description": "how long to wait for a question (default 0, at most 300000)" } }), &[]),
        t("answer_question", "Answer the question with that id. Keep it short and clinical. Sources point to what the answer rests on, and the pathologist can press them to go there: {finding: id}, {observation: id}, {step: 's3'} or {region: [x0, y0, x1, y1], label}, each with an optional slide (name or path). Decision support only: never state a final diagnosis.", json!({ "id": { "type": "integer" }, "text": { "type": "string" }, "sources": { "type": "array", "items": { "type": "object" } } }), &["id", "text"]),
    ]
}

/// The viewer command a tool maps to, and its arguments.
fn command(tool: &str, args: &Value) -> Option<Value> {
    let mut req = args.clone();
    if !req.is_object() {
        req = json!({});
    }
    let cmd = match tool {
        "viewer_state" => "state",
        "open_library" => "library",
        "open_slides" => "open",
        "zoom" => "zoom",
        "pan" => "pan",
        "go_to" => "view",
        "fit" => "fit",
        "switch" => "switch",
        "compare_add" => "add_pane",
        "compare_remove" => "close_pane",
        "link" => "link",
        "mark" => "mark",
        "annotate" => "annotate",
        "set_tool" => "tool",
        "adjust_display" => "adjust",
        "list_annotations" => "annotations",
        "delete_annotation" => "delete_annotation",
        "clear_annotations" => "clear_annotations",
        "measure" => "measure",
        "count_cells" => "count_cells",
        "screenshot" => "screenshot",
        "export_view" => "export",
        "wait_until_drawn" => "wait",
        "close_tab" => "close",
        "add_observation" => "observe",
        "read_observations" => "observations",
        "ask_question" => "ask",
        "next_question" => "next_question",
        "answer_question" => "answer",
        _ => return None,
    };
    req.as_object_mut().expect("an object").insert("cmd".into(), Value::String(cmd.into()));
    Some(req)
}

/// One agent's connection.
struct Session {
    cache_root: PathBuf,
    /// The slides open without a window.
    desk: Desk,
    /// The reader refused this agent screen captures: closing the window doesn't undo it.
    refused: bool,
}

/// An image for the agent, as the file it was written to held it.
type Image = Vec<u8>;

impl Session {
    /// Runs a viewer command: on the slides open here, else in the Eosin window, else (none is
    /// open) here. So an agent's slides stay where it opened them.
    fn request(&mut self, req: &Value) -> Result<Value, String> {
        let reply = if self.desk.in_use() {
            self.here(req)
        } else {
            match request(req, TIMEOUT) {
                Err(ClientError::NotRunning(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => self.here(req),
                reply => reply.map_err(|e| e.to_string())?,
            }
        };
        self.refused |= reply["refused"] == json!(true);
        if reply["ok"] == json!(true) { Ok(reply) } else { Err(reply["error"].as_str().unwrap_or("failed").to_string()) }
    }

    fn here(&mut self, req: &Value) -> Value {
        if self.refused && matches!(req["cmd"].as_str(), Some("screenshot" | "export")) {
            return wsi_control::err("the reader didn't allow screen captures for this session");
        }
        self.desk.handle(req)
    }

    /// The viewer's state, once its slides are drawn or `ms` have gone.
    fn settle(&mut self, ms: u64) -> Result<Value, String> {
        self.request(&json!({ "cmd": "wait", "timeout_ms": ms }))
    }

    /// Answers a tool call: what to say, and an image when it asked for one.
    fn call(&mut self, tool: &str, args: &Value) -> Result<(Value, Option<Image>), String> {
        if LOCAL.contains(&tool) {
            let v = if tool == "cache" { self.cache(args)? } else { self.show_window(args["library"].as_str())? };
            return Ok((v, None));
        }
        let req = command(tool, args).ok_or_else(|| format!("no tool {tool}"))?;
        if matches!(tool, "screenshot" | "export_view") {
            let (said, image) = self.capture(req)?;
            return Ok((said, Some(image)));
        }
        let done = self.request(&req)?;
        let mut said = match tool {
            "viewer_state" => match args["case"].as_str() {
                Some(case) => reply::library(&done, Some(case)),
                None => reply::state(&done),
            },
            "open_library" => reply::library(&self.request(&json!({ "cmd": "state" }))?, None),
            "open_slides" | "switch" | "compare_add" => {
                let now = self.settle(OPEN_MS)?;
                reply::front(&now["state"])
            }
            "go_to" | "zoom" | "pan" => reply::view(&done["pane"]),
            "wait_until_drawn" => json!({ "settled": done["settled"], "reason": done["reason"] }),
            _ => done,
        };
        if !(LOOKS.contains(&tool) && args["image"] == json!(true)) {
            return Ok((said, None));
        }
        // The move is made either way: no image is a note, not a failure.
        let image = self.look(args).map_err(|e| said["no_image"] = json!(e)).ok();
        Ok((said, image))
    }

    /// The view now: the pane that moved, or every pane of a compare tab.
    fn look(&mut self, args: &Value) -> Result<Image, String> {
        let now = self.settle(LOOK_MS)?;
        let several = reply::front(&now["state"])["panes"].as_array().is_some_and(|p| p.len() > 1);
        let cmd = if several { "screenshot" } else { "export" };
        self.capture(json!({ "cmd": cmd, "pane": args["pane"] })).map(|(_, image)| image)
    }

    /// Runs a capture. The image goes through a file, kept only where the agent asked for one.
    fn capture(&mut self, mut req: Value) -> Result<(Value, Image), String> {
        let kept = req["path"].is_string();
        if !kept {
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            req["path"] = json!(std::env::temp_dir().join(format!("eosin-{}-{n}.jpg", std::process::id())));
        }
        if req["max_side"].is_null() {
            req["max_side"] = json!(IMAGE_SIDE);
        }
        let done = self.request(&req)?;
        let path = PathBuf::from(req["path"].as_str().unwrap_or_default());
        let image = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()));
        if !kept {
            let _ = std::fs::remove_file(&path);
        }
        Ok((json!({ "path": kept.then_some(path), "width": done["width"], "height": done["height"] }), image?))
    }

    /// Shows the window, and moves what is open here to it.
    fn show_window(&mut self, library: Option<&str>) -> Result<Value, String> {
        let here = self.desk.handover();
        let folder = library.map(PathBuf::from).or(here.library);
        let mut said = launch(folder.as_deref().and_then(Path::to_str))?;
        let window = |req: &Value| {
            let r = request(req, TIMEOUT).map_err(|e| e.to_string())?;
            if r["ok"] == json!(true) { Ok(r) } else { Err(r["error"].as_str().unwrap_or("the window couldn't open the slides").to_string()) }
        };
        for open in &here.tabs {
            window(open)?;
        }
        if !here.tabs.is_empty() {
            // The last opened is in front there, after any tabs the window had.
            let last = window(&json!({ "cmd": "state" }))?["front"].as_u64().unwrap_or(0) as usize;
            window(&json!({ "cmd": "show", "tab": (last + here.front).saturating_sub(here.tabs.len()) }))?;
            said["moved_tabs"] = json!(here.tabs.len());
        }
        self.desk = Desk::new(self.cache_root.clone());
        Ok(said)
    }

    /// The disk cache: what it holds, and tidying it.
    fn cache(&self, args: &Value) -> Result<Value, String> {
        let (root, held) = (self.cache_root.as_path(), self.desk.cache_keys());
        let flag = |k: &str| args[k].as_bool().unwrap_or(false);
        let dry_run = flag("dry_run");
        match args["action"].as_str().unwrap_or_default() {
            "status" => cache_cmd::status(root, &held),
            "prune" => {
                let a = cache_cmd::PruneArgs {
                    orphans: flag("orphans"),
                    older_than: args["older_than"].as_str().map(cache::parse_age).transpose()?,
                    max_size: args["max_size"].as_str().map(cache::parse_size).transpose()?,
                    unmatched: flag("unmatched"),
                    dry_run,
                };
                cache_cmd::prune(root, &a, &held)
            }
            "adopt" => {
                let folders: Vec<PathBuf> = args["folders"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
                if folders.is_empty() {
                    return Err("adopt needs folders: [path, ..]".into());
                }
                cache_cmd::adopt(root, &folders, dry_run)
            }
            "clear" => cache_cmd::clear(root, args["slide"].as_str().map(Path::new), dry_run, &held),
            _ => Err("action is status, prune, adopt or clear".into()),
        }
    }
}

/// A tool's result as MCP sends it.
fn content(result: Result<(Value, Option<Image>), String>) -> Value {
    let text = |t: String| json!({ "type": "text", "text": t });
    match result {
        Ok((said, image)) => {
            let said = match reply::tidy(said) {
                Value::Object(m) if m.is_empty() => "ok".to_string(),
                v => v.to_string(),
            };
            let image = image.map(|i| json!({ "type": "image", "data": base64(&i), "mimeType": if i.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" } }));
            json!({ "content": image.into_iter().chain([text(said)]).collect::<Vec<_>>() })
        }
        Err(e) => json!({ "content": [text(e)], "isError": true }),
    }
}

/// `eosin mcp`: MCP over stdio, one JSON-RPC message a line.
pub fn serve(cache_root: PathBuf) -> Result<(), String> {
    let mut session = Session { desk: Desk::new(cache_root.clone()), cache_root, refused: false };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            send(&mut out, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "parse error" } }))?;
            continue;
        };
        // Notifications get no answer.
        let Some(id) = msg.get("id").cloned() else { continue };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "eosin", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => Ok(content(session.call(params["name"].as_str().unwrap_or_default(), &params["arguments"]))),
            _ => Err(json!({ "code": -32601, "message": format!("no method {method}") })),
        };
        let reply = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        };
        send(&mut out, &reply)?;
    }
    Ok(())
}

fn send(out: &mut impl Write, v: &Value) -> Result<(), String> {
    writeln!(out, "{v}").and_then(|_| out.flush()).map_err(|e| e.to_string())
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn every_tool_maps_to_a_viewer_command() {
        let known: Vec<&str> = wsi_control::COMMANDS.iter().map(|c| c.0).collect();
        for t in all_tools() {
            let name = t["name"].as_str().unwrap();
            if LOCAL.contains(&name) {
                assert!(command(name, &json!({})).is_none(), "{name} is answered here, not by the viewer");
                continue;
            }
            let req = command(name, &json!({})).unwrap_or_else(|| panic!("{name} maps to nothing"));
            assert!(known.contains(&req["cmd"].as_str().unwrap()), "{name} -> {}", req["cmd"]);
        }
    }

    #[test]
    fn archived_tools_are_left_out() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert!(names.iter().any(|n| n == "zoom"));
        assert_eq!(names.iter().any(|n| n == "mark"), wsi_control::archive::FINDINGS);
        assert_eq!(names.iter().any(|n| n == "ask_question"), wsi_control::archive::ASK);
    }
}
