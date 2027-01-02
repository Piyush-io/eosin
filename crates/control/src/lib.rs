//! How agents and scripts drive a running viewer: one JSON object a line over a private
//! channel (see [`channel`]), one JSON reply a line back.
//!
//! A request is `{"cmd": "...", ...arguments}`; a reply is `{"ok": true, ...}` or
//! `{"ok": false, "error": "..."}`. The commands are listed in [`COMMANDS`].

pub mod channel;

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

/// Every command a running viewer answers, with what it takes.
pub const COMMANDS: &[(&str, &str)] = &[
    ("state", "What's on screen: the library, the tabs and their panes (slide, centre, visible rect, magnification, digital_zoom, level, sharp; `opening` while a slow open waits), the cache."),
    ("library", "Open a folder of cases: {path}."),
    ("open", "Open slides in a new tab, side by side when several: {paths: [path or name, ..], mag?, x?, y?} (x, y in level-0 pixels)."),
    ("zoom", "Zoom a pane: {factor} (2 in, 0.5 out) about the centre or {x, y}, or {mag}; {pane?, alone?}."),
    ("pan", "Pan a pane: {dx, dy} view points or {fx, fy} fractions of the view; {pane?, alone?}."),
    ("view", "Place a pane: {pane?, x?, y?, mag?, fit?} (x, y in level-0 pixels; linked panes follow)."),
    ("fit", "Fit every pane to its own whole slide, linked or not; the next zoom brings linked panes to one magnification."),
    ("switch", "Show another slide in the focused pane {name}, the next or previous {slide: ±n} or case {case: ±n}, or a tab {tab}."),
    ("add_pane", "Compare: add a pane with {name?} (else the case's next slide)."),
    ("close_pane", "Remove a compare pane: {pane?}."),
    ("link", "Link or unlink a compare tab's panes: {on}. Linked panes move together and show the same microns a screen pixel, except that none zooms out past its own whole slide."),
    ("tool", "The pointer's tool: {tool: pan | ruler | count | mark | box}."),
    ("adjust", "Display adjustment of a pane's slide (the scan is unchanged): {brightness? -0.5..0.5, contrast? 0.5..2, gamma? 0.4..2.5, saturation? 0..2, reset?, case?, pane?}; case applies it to every slide of the case."),
    ("measure", "Measure on a pane: {pane?, from: [x, y], to: [x, y]} in level-0 pixels; returns microns."),
    ("count_cells", "Count the cells in a box of at most 4 mm², research use only: {pane?, from: [x, y], to: [x, y]} in level-0 pixels; returns the total and, on a brown (DAB) stain such as Ki-67, how many are positive and the percent. Shows the box and each nucleus outlined."),
    ("mark", "Mark a point: {x, y, label?, color?, pane?} in level-0 pixels; saved with the slide's annotations."),
    ("annotate", "Annotate: {kind: point | rect | line, points: [[x, y], ..], label?, color?, pane?}; color is yellow, green, cyan, orange, red, white or #rrggbb."),
    ("annotations", "List a pane's slide annotations: {pane?}."),
    ("delete_annotation", "Remove one annotation: {id, pane?}."),
    ("clear_annotations", "Remove every annotation of a pane's slide: {pane?}."),
    ("observe", "Note an observation at the focused pane's view: {text}; kept with the slide, marked as the agent's."),
    ("observations", "A pane's slide as read so far: observations, the read's steps (where it was looked at, Pathology-CoT style) and summary, the capture log's path: {pane?}."),
    ("ask", "Ask a question about the case in front, as the Ask panel does: {text}."),
    ("next_question", "The question waiting for an answer, or wait up to {wait_ms?} for the next; {question: null} when none. The question carries the case's context (no pixels)."),
    ("answer", "Answer question {id}: {id, text, sources?: [{finding: id} | {observation: id} | {step: \"s3\"} | {region: [x0, y0, x1, y1], label?}, each with slide?]}."),
    ("screenshot", "Capture the window as shown (chips, marks and all) to a PNG, or a JPEG when path ends in .jpg: {path, max_side?}."),
    ("export", "Render a pane's view without chrome, at screen resolution, to a PNG, or a JPEG when path ends in .jpg: {path, pane?, max_side?}."),
    ("wait", "Reply once every tile on screen is drawn and nothing is loading: {timeout_ms?}. A single-level slide opened for the first time builds its zoomed-out levels (each pane's `building` is the fraction done); until then `wait` answers settled false with a `building` note. Not settled by the timeout: settled false with a `reason`."),
    ("show", "Bring a tab to the front: {tab} (0 is the library)."),
    ("close", "Close a viewer tab: {tab?} (the front one by default)."),
    ("cache", "The pyramid cache on disk: its folder, the entries open here (never removed) and its size; {sweep?: true} tidies it now."),
    ("quit", "Quit the viewer."),
];

/// Parts of the viewer that are built and kept but archived for now: the app hides them, the
/// socket refuses their commands and the MCP server leaves out their tools. Their code, saved
/// files and tests stay. Set one to `true` to bring it back.
pub mod archive {
    /// Findings: marks, regions, observations and the Findings panel.
    pub const FINDINGS: bool = false;
    /// Ask: the case assistant panel, its voice keys and its agent commands.
    pub const ASK: bool = false;
}

/// Whether the viewer answers `cmd` (false: its part is archived).
pub fn offered(cmd: &str) -> bool {
    match cmd {
        "mark" | "annotate" | "annotations" | "delete_annotation" | "clear_annotations" | "observe" => archive::FINDINGS,
        "ask" | "next_question" | "answer" => archive::ASK,
        _ => true,
    }
}

#[derive(Debug)]
pub enum ClientError {
    /// No viewer is listening (it isn't running).
    NotRunning(std::io::Error),
    Io(std::io::Error),
    BadReply(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::NotRunning(e) => write!(f, "Eosin isn't running ({e} at {})", channel::describe()),
            ClientError::Io(e) => write!(f, "{e}"),
            ClientError::BadReply(r) => write!(f, "unreadable reply: {r}"),
        }
    }
}

/// Sends one request and waits up to `timeout` for its reply.
pub fn request(req: &Value, timeout: Duration) -> Result<Value, ClientError> {
    let conn = channel::connect(timeout).map_err(ClientError::NotRunning)?;
    let mut line = serde_json::to_string(req).map_err(|e| ClientError::BadReply(e.to_string()))?;
    line.push('\n');
    (&conn).write_all(line.as_bytes()).map_err(ClientError::Io)?;
    let mut reply = String::new();
    BufReader::new(&conn).read_line(&mut reply).map_err(ClientError::Io)?;
    serde_json::from_str(reply.trim()).map_err(|_| ClientError::BadReply(reply))
}

pub fn ok(mut v: Value) -> Value {
    if let Value::Object(m) = &mut v {
        m.insert("ok".into(), Value::Bool(true));
        return v;
    }
    json!({ "ok": true, "value": v })
}

pub fn err(msg: impl std::fmt::Display) -> Value {
    json!({ "ok": false, "error": msg.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archived_parts_take_their_commands_with_them() {
        assert!(offered("zoom") && offered("screenshot") && offered("observations"));
        let known: Vec<&str> = COMMANDS.iter().map(|c| c.0).collect();
        for (cmds, on) in [(&["mark", "annotate", "annotations", "delete_annotation", "clear_annotations", "observe"][..], archive::FINDINGS), (&["ask", "next_question", "answer"][..], archive::ASK)] {
            for c in cmds {
                // A real command, gated by its part.
                assert!(known.contains(c), "{c}");
                assert_eq!(offered(c), on, "{c}");
            }
        }
    }
}
