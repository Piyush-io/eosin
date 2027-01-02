//! Driving the running viewer from a shell: `eosin ctl`, `eosin open`, and starting the viewer
//! for them and for the MCP server.

use serde_json::{Value, json};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use wsi_control::{COMMANDS, offered, request};

/// The longest a command may take (a `wait`, an export of a big view).
pub const TIMEOUT: Duration = Duration::from_secs(600);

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
    // Indented for a person; on one line for what reads it, which may pay by the word.
    println!("{}", if std::io::stdout().is_terminal() { format!("{reply:#}") } else { reply.to_string() });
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
pub fn launch(library: Option<&str>) -> Result<Value, String> {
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
        if request(&json!({ "cmd": "state" }), Duration::from_secs(2)).is_ok() {
            return Ok(json!({ "ok": true, "started": true }));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the viewer started but didn't answer within 20 s".into())
}
