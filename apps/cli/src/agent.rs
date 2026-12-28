//! Driving the running viewer: `eosin ctl` for scripts, and `eosin mcp`, a stdio MCP server whose
//! tools are the viewer's own commands (open, zoom, pan, switch, mark, annotate, measure,
//! screenshot...), so an agent works the viewer as a person would and sees what it shows.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use crate::cache_cmd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wsi_control::{COMMANDS, ClientError, offered, request};
use wsi_slide::cache;

/// The longest a command may take (a `wait`, an export of a big view).
const TIMEOUT: Duration = Duration::from_secs(600);

/// `eosin ctl CMD [JSON]`: one request, the reply printed as JSON.
pub fn ctl(cmd: &str, args: Option<&str>) -> Result<(), String> {
    if cmd == "help" || cmd == "list" {
        for (name, what) in COMMANDS.iter().filter(|(name, _)| offered(name)) {
            println!("{name:<18} {what}");
        }
        return Ok(());
    }
    let mut req = match args {
        Some(a) => serde_json::from_str::<Value>(a).map_err(|e| format!("arguments aren't JSON: {e}"))?,
        None => json!({}),
    };
    let Value::Object(m) = &mut req else { return Err("arguments must be a JSON object".into()) };
    m.insert("cmd".into(), Value::String(cmd.into()));
    let reply = request(&req, TIMEOUT).map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string_pretty(&reply).unwrap_or_default());
    if reply.get("ok").and_then(Value::as_bool) == Some(true) { Ok(()) } else { Err(reply.get("error").and_then(Value::as_str).unwrap_or("failed").to_string()) }
}

/// `eosin open PATH..`: a folder of cases, or slides side by side, in the viewer (started if
/// it isn't running).
pub fn open(paths: &[PathBuf]) -> Result<(), String> {
    // The viewer has a working folder of its own, so it's told whole paths.
    let paths = paths.iter().map(|p| p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))).collect::<Result<Vec<_>, _>>()?;
    let req = match paths.as_slice() {
        [folder] if folder.is_dir() => json!({ "path": folder }),
        slides if slides.iter().any(|p| p.is_dir()) => return Err("give one folder, or slides".into()),
        slides => json!({ "paths": slides }),
    };
    let cmd = if req.get("path").is_some() { "library" } else { "open" };
    launch(None)?;
    ctl(cmd, Some(&req.to_string()))
}

// ---- MCP -------------------------------------------------------------------------------------

/// Each tool: name, description, and its arguments' JSON Schema properties (and the required).
fn tools() -> Vec<Value> {
    all_tools().into_iter().filter(|t| t["name"].as_str().and_then(|n| command(n, &Value::Null)).is_none_or(|req| req["cmd"].as_str().is_some_and(offered))).collect()
}

/// Every tool, archived ones included.
fn all_tools() -> Vec<Value> {
    let xy = json!({ "type": "number", "description": "level-0 pixels" });
    let pane = json!({ "type": "integer", "description": "pane index in a compare tab (default: the focused pane)" });
    let pt = json!({ "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 });
    let color = json!({ "type": "string", "description": "yellow, green, cyan, orange, red, white or #rrggbb (default: the viewer's current colour)" });
    let t = |name: &str, desc: &str, props: Value, required: &[&str]| json!({ "name": name, "description": desc, "inputSchema": { "type": "object", "properties": props, "required": required } });
    vec![
        t("launch_viewer", "Start the viewer if it isn't running (optionally on a folder of cases) and wait until it answers.", json!({ "library": { "type": "string", "description": "folder whose subfolders are cases" } }), &[]),
        t("viewer_state", "What the viewer shows now: library cases and slides, tabs, each pane's slide, centre, visible rectangle (level-0 px), magnification, µm/px, whether it's sharp; the tile cache.", json!({}), &[]),
        t("open_library", "Open a folder of slides; subfolders are cases.", json!({ "path": { "type": "string" } }), &["path"]),
        t("open_slides", "Open one slide, or 2–4 side by side (linked), in a new tab. Paths or library file names (e.g. Case07-Ki67).", json!({ "paths": { "type": "array", "items": { "type": "string" } }, "mag": { "type": "number", "description": "magnification, e.g. 10 for 10x" }, "x": xy, "y": xy }), &["paths"]),
        t("zoom", "Zoom in or out: factor 2 zooms in, 0.5 out (about the centre, or a slide point x, y), or go to a magnification (mag: 2.5, 5, 10, 20, 40).", json!({ "factor": { "type": "number" }, "mag": { "type": "number" }, "x": xy, "y": xy, "pane": pane, "alone": { "type": "boolean", "description": "move only this pane of a linked compare" } }), &[]),
        t("pan", "Pan: dx, dy in view points (the content moves that way), or fx, fy as fractions of the view (fx: -0.5 shows what's half a screen to the right).", json!({ "dx": { "type": "number" }, "dy": { "type": "number" }, "fx": { "type": "number" }, "fy": { "type": "number" }, "pane": pane, "alone": { "type": "boolean" } }), &[]),
        t("go_to", "Centre a pane on a slide point (level-0 px) and/or set its magnification; linked panes follow.", json!({ "x": xy, "y": xy, "mag": { "type": "number" }, "pane": pane }), &[]),
        t("fit", "Fit every pane's whole slide in view.", json!({}), &[]),
        t("switch", "Show another slide in the focused pane by name, step to the next/previous slide (slide: ±1) or case (case: ±1) in the library, or bring a tab to front (tab: 0 is the library).", json!({ "name": { "type": "string" }, "slide": { "type": "integer" }, "case": { "type": "integer" }, "tab": { "type": "integer" } }), &[]),
        t("compare_add", "Add a compare pane beside the current ones (up to 4), with a named slide or the case's next one.", json!({ "name": { "type": "string" } }), &[]),
        t("compare_remove", "Remove a compare pane.", json!({ "pane": pane }), &[]),
        t("link", "Link (pan/zoom together, in microns) or unlink a compare tab's panes.", json!({ "on": { "type": "boolean" } }), &["on"]),
        t("mark", "Drop a numbered mark at a slide point (level-0 px), with an optional label and colour. Saved with the slide.", json!({ "x": xy, "y": xy, "label": { "type": "string" }, "color": color, "pane": pane }), &["x", "y"]),
        t("annotate", "Annotate a region: kind 'rect' (two corners), 'line' (two ends; its length is shown) or 'point', in level-0 px, with a label and colour. Saved with the slide.", json!({ "kind": { "type": "string", "enum": ["point", "rect", "line"] }, "points": { "type": "array", "items": pt }, "label": { "type": "string" }, "color": color, "pane": pane }), &["kind", "points"]),
        t("set_tool", "The tool a person's drag uses: pan, ruler (measure), count (drag draws a box and counts its cells), mark (click drops a mark) or box (drag draws a rectangle).", json!({ "tool": { "type": "string", "enum": ["pan", "ruler", "count", "mark", "box"] } }), &["tool"]),
        t("adjust_display", "Change how a pane's slide is shown (the scan is unchanged): brightness -0.5..0.5 (0 none), contrast 0.5..2 (1 none), gamma 0.4..2.5 (1 none), saturation 0..2 (1 none). Omitted fields keep their value; reset starts from none; case applies it to every slide of the case.", json!({ "brightness": { "type": "number" }, "contrast": { "type": "number" }, "gamma": { "type": "number" }, "saturation": { "type": "number" }, "reset": { "type": "boolean" }, "case": { "type": "boolean" }, "pane": pane }), &[]),
        t("list_annotations", "The marks and annotations on a pane's slide.", json!({ "pane": pane }), &[]),
        t("delete_annotation", "Remove one annotation by id.", json!({ "id": { "type": "integer" }, "pane": pane }), &["id"]),
        t("clear_annotations", "Remove every annotation on a pane's slide.", json!({ "pane": pane }), &[]),
        t("measure", "Measure between two slide points (level-0 px); returns microns and shows the line.", json!({ "from": pt, "to": pt, "pane": pane }), &["from", "to"]),
        t("count_cells", "Count the cells in a box between two corners (level-0 px, at most 4 mm²). Returns the total and, on a brown (DAB) stain such as Ki-67, how many are positive and the percent; outlines each nucleus in the viewer. An estimate for research use only, not for diagnosis.", json!({ "from": pt, "to": pt, "pane": pane }), &["from", "to"]),
        t("screenshot", "Capture the viewer window as shown (chips, marks, compare panes) and return the image.", json!({ "path": { "type": "string" }, "max_side": { "type": "integer", "description": "longest side of the returned image in px (default 1600)" } }), &[]),
        t("export_view", "Render a pane's view of the slide alone (no chrome) at screen resolution and return the image.", json!({ "path": { "type": "string" }, "pane": pane, "max_side": { "type": "integer" } }), &[]),
        t("wait_until_drawn", "Wait until every tile on screen is drawn at full resolution.", json!({ "timeout_ms": { "type": "integer" } }), &[]),
        t("close_tab", "Close a viewer tab (the front one by default).", json!({ "tab": { "type": "integer" } }), &[]),
        t("add_observation", "Note an observation at the focused pane's current view, kept with the slide (marked as yours, not the pathologist's).", json!({ "text": { "type": "string" } }), &["text"]),
        t("read_observations", "How a pane's slide has been read: the pathologist's observations, the steps of the read (looks, sweeps and peeks with box, magnification, dwell and a Pathology-CoT command such as <10x-inspect>) and a summary (time, share seen at 10x or more).", json!({ "pane": pane }), &[]),
        t("ask_question", "Put a question about the case in front into the viewer's Ask panel (as if the pathologist asked).", json!({ "text": { "type": "string" } }), &["text"]),
        t("next_question", "Be the viewer's case assistant: get the pathologist's question waiting in the Ask panel, or wait up to wait_ms for the next. It comes with the case's context (slides, findings, observations, the read so far; no pixels). Answer with answer_question.", json!({ "wait_ms": { "type": "integer", "description": "how long to wait for a question (default 0, at most 300000)" } }), &[]),
        t("answer_question", "Answer the question with that id. Keep it short and clinical. Sources point to what the answer rests on, and the pathologist can press them to go there: {finding: id}, {observation: id}, {step: 's3'} or {region: [x0, y0, x1, y1], label}, each with an optional slide (name or path). Decision support only: never state a final diagnosis.", json!({ "id": { "type": "integer" }, "text": { "type": "string" }, "sources": { "type": "array", "items": { "type": "object" } } }), &["id", "text"]),
        t("cache_status", "The pyramid cache on disk: total size, budget, and per entry its slide, size, days since opened and state (fresh, orphan = slide gone, stale = slide replaced, offline = on an unplugged disk, interrupted, building, unmatched = built before entries kept a record and claimed by no slide since). Changes nothing; works without the viewer.", json!({}), &[]),
        t("cache_prune", "Remove pyramid-cache entries. With no rule: the viewer's own housekeeping (orphans, unused 14 days, least recently opened past the budget). Unmatched entries go only with unmatched: true. Slides open in a running viewer are never removed.", json!({ "orphans": { "type": "boolean", "description": "entries whose slide is gone or replaced, and interrupted builds" }, "older_than": { "type": "string", "description": "not opened for longer than this, e.g. 14d, 12h" }, "max_size": { "type": "string", "description": "least recently opened first until the cache fits, e.g. 2G" }, "unmatched": { "type": "boolean", "description": "entries no slide has claimed (see cache_adopt)" }, "dry_run": { "type": "boolean", "description": "say what would go, remove nothing" } }), &[]),
        t("cache_adopt", "Claim pyramid-cache entries built before entries kept a record, from the slides in these folders (or slide files): an entry built from the very same file (path, size, time) gets its record. No slide is opened. Run it before pruning unmatched entries.", json!({ "folders": { "type": "array", "items": { "type": "string" } }, "dry_run": { "type": "boolean", "description": "say what would be claimed, write nothing" } }), &["folders"]),
        t("cache_clear", "Remove every pyramid-cache entry, or one slide's (path). Slides open in a running viewer are kept.", json!({ "slide": { "type": "string" }, "dry_run": { "type": "boolean" } }), &[]),
    ]
}

/// Tools this process answers itself, without the viewer.
const LOCAL: [&str; 5] = ["launch_viewer", "cache_status", "cache_prune", "cache_clear", "cache_adopt"];

fn local(tool: &str, args: &Value) -> Result<Value, String> {
    let root = wsi_slide::default_cache_root();
    let s = |k: &str| args.get(k).and_then(Value::as_str);
    let flag = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
    match tool {
        "launch_viewer" => launch(s("library")),
        "cache_status" => cache_cmd::status(&root),
        "cache_prune" => {
            let a = cache_cmd::PruneArgs {
                orphans: flag("orphans"),
                older_than: s("older_than").map(cache::parse_age).transpose()?,
                max_size: s("max_size").map(cache::parse_size).transpose()?,
                unmatched: flag("unmatched"),
                dry_run: flag("dry_run"),
            };
            cache_cmd::prune(&root, &a)
        }
        "cache_clear" => cache_cmd::clear(&root, s("slide").map(Path::new), flag("dry_run")),
        "cache_adopt" => {
            let folders: Vec<PathBuf> = args.get("folders").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
            if folders.is_empty() {
                return Err("cache_adopt needs folders: [path, ..]".into());
            }
            cache_cmd::adopt(&root, &folders, flag("dry_run"))
        }
        _ => Err(format!("no tool {tool}")),
    }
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

/// `eosin mcp`: MCP over stdio, one JSON-RPC message a line.
pub fn mcp() -> Result<(), String> {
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
                "instructions": "Drive Eosin, a whole-slide pathology image viewer. Coordinates are level-0 pixels of the slide (see viewer_state for each pane's size and visible rectangle). Call launch_viewer first if it isn't running; wait_until_drawn before a screenshot to see full resolution.",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => Ok(call(params.get("name").and_then(Value::as_str).unwrap_or(""), params.get("arguments").unwrap_or(&Value::Null))),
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

fn text_result(v: &Value, error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default() }], "isError": error })
}

fn call(tool: &str, args: &Value) -> Value {
    if LOCAL.contains(&tool) {
        return match local(tool, args) {
            Ok(v) => text_result(&v, false),
            Err(e) => text_result(&json!({ "error": e }), true),
        };
    }
    let Some(mut req) = command(tool, args) else { return text_result(&json!({ "error": format!("no tool {tool}") }), true) };
    // Images go to a file the agent can keep, and come back inline.
    let image = matches!(tool, "screenshot" | "export_view");
    if image && req.get("path").is_none() {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let p = std::env::temp_dir().join(format!("wsi-{tool}-{n}.png"));
        req["path"] = json!(p);
    }
    if image && req.get("max_side").is_none() {
        req["max_side"] = json!(1600);
    }
    match request(&req, TIMEOUT) {
        Ok(reply) => {
            let ok = reply.get("ok").and_then(Value::as_bool) == Some(true);
            if ok && image {
                let path = reply.get("path").and_then(Value::as_str).map(PathBuf::from);
                if let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) {
                    return json!({ "content": [
                        { "type": "image", "data": base64(&bytes), "mimeType": "image/png" },
                        { "type": "text", "text": serde_json::to_string_pretty(&reply).unwrap_or_default() },
                    ], "isError": false });
                }
            }
            text_result(&reply, !ok)
        }
        Err(e @ ClientError::NotRunning(_)) => text_result(&json!({ "error": format!("{e}; call launch_viewer first") }), true),
        Err(e) => text_result(&json!({ "error": e.to_string() }), true),
    }
}

/// The viewer's program name on this platform.
fn viewer_exe() -> String {
    format!("eosin-viewer{}", std::env::consts::EXE_SUFFIX)
}

/// The installed macOS app (scripts/install-mac.sh puts it in ~/Applications), if any.
fn installed_app() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let app = format!("Applications/{}.app", wsi_places::APP);
    wsi_places::home().map(|h| h.join(&app)).into_iter().chain([PathBuf::from("/").join(&app)]).find(|p| p.is_dir())
}

/// How to start the viewer: on macOS the installed app through LaunchServices, so it has its
/// icon and name; else the viewer beside this binary (where every package puts both); else the
/// one on the PATH.
fn viewer_command(library: Option<&str>) -> std::process::Command {
    let mut cmd = if let Some(app) = installed_app() {
        let mut c = std::process::Command::new("open");
        c.arg("-a").arg(app);
        if let Some(l) = library {
            c.arg("--env").arg(format!("WSI_LIBRARY={l}"));
        }
        c
    } else {
        let exe = viewer_exe();
        let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(&exe))).filter(|p| p.is_file());
        let mut c = std::process::Command::new(beside.unwrap_or_else(|| PathBuf::from(exe)));
        if let Some(l) = library {
            c.env("WSI_LIBRARY", l);
        }
        c
    };
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd
}

/// Starts the viewer unless it answers, then waits for its socket.
fn launch(library: Option<&str>) -> Result<Value, String> {
    if request(&json!({ "cmd": "state" }), Duration::from_secs(5)).is_ok() {
        if let Some(l) = library {
            return request(&json!({ "cmd": "library", "path": l }), TIMEOUT).map_err(|e| e.to_string());
        }
        return Ok(json!({ "ok": true, "already_running": true }));
    }
    let mut cmd = viewer_command(library);
    cmd.spawn().map_err(|e| format!("couldn't start {:?}: {e}", cmd.get_program()))?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if let Ok(v) = request(&json!({ "cmd": "state" }), Duration::from_secs(2)) {
            return Ok(json!({ "ok": true, "started": true, "state": v }));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the viewer started but didn't answer within 20 s".into())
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
        let known: Vec<&str> = COMMANDS.iter().map(|c| c.0).collect();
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
