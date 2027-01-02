//! `eosin cache status | prune | clear`, and the same as MCP tools: the pyramid cache on disk
//! (see `wsi_slide::cache`). Status and dry runs only read. Before removing anything, a running
//! viewer is asked which entries it has open; when it is running but can't say, nothing is
//! removed. `held` names the entries this process has open itself (the MCP server's slides).

use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use wsi_control::{ClientError, request};
use wsi_slide::cache::{self, Claim, Entry, Policy, Removal};

/// What `prune` removes; all unset means the viewer's own housekeeping.
#[derive(Clone, Debug, Default)]
pub struct PruneArgs {
    pub orphans: bool,
    pub older_than: Option<Duration>,
    pub max_size: Option<u64>,
    pub unmatched: bool,
    pub dry_run: bool,
}

impl PruneArgs {
    fn policy(&self, root: &Path) -> Policy {
        if !self.orphans && self.older_than.is_none() && self.max_size.is_none() && !self.unmatched {
            return Policy::standard(root);
        }
        Policy { orphans: self.orphans, older_than: self.older_than, max_bytes: self.max_size, unmatched: self.unmatched }
    }
}

/// The entries a running viewer has open (or is building), which are never removed: empty when no
/// viewer runs, or when it uses another cache folder. An error when a viewer runs but can't say.
fn protected(root: &Path) -> Result<HashSet<String>, String> {
    match request(&json!({ "cmd": "cache" }), Duration::from_secs(5)) {
        Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
            let theirs = reply.get("root").and_then(Value::as_str).map(PathBuf::from);
            if theirs.is_some_and(|t| !same_folder(&t, root)) {
                return Ok(HashSet::new());
            }
            Ok(reply.get("protected").and_then(Value::as_array).into_iter().flatten().filter_map(|k| k.as_str().map(String::from)).collect())
        }
        Ok(_) => Err("the running viewer is an older build that can't say which slides it has open: quit it first, or use --dry-run".into()),
        Err(ClientError::NotRunning(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => Ok(HashSet::new()),
        Err(e) => Err(format!("a viewer seems to be running but didn't say which slides it has open ({e}); nothing was removed")),
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

fn entry_json(e: &Entry, now: u64, protected: &HashSet<String>) -> Value {
    json!({
        "key": e.key,
        "slide": e.source,
        "state": e.state,
        "bytes": e.bytes,
        "built_at": e.built_at,
        "last_used": e.last_used,
        "days_unused": (now.saturating_sub(e.last_used)) / 86_400,
        "open": protected.contains(&e.key),
        "leftover_bytes": e.leftover_bytes,
    })
}

/// `cache status`: every entry, its slide, size, last use and state. Reads only.
pub fn status(root: &Path, held: &HashSet<String>) -> Result<Value, String> {
    let entries = cache::scan(root).map_err(|e| format!("{}: {e}", root.display()))?;
    // Read only: a viewer that can't answer just leaves "open" unknown (false).
    let mut open = protected(root).unwrap_or_default();
    open.extend(held.iter().cloned());
    let budget = cache::budget(root);
    let sum = cache::summarize(&entries, budget);
    let now = cache::now();
    Ok(json!({
        "schema": "wsi.cache/1",
        "root": root,
        "entries": sum.entries,
        "bytes": sum.bytes,
        "budget": budget,
        "max_age_days": cache::max_age().as_secs() / 86_400,
        "orphans": sum.orphans,
        "unmatched": { "entries": sum.unmatched, "bytes": sum.unmatched_bytes },
        "items": entries.iter().map(|e| entry_json(e, now, &open)).collect::<Vec<_>>(),
    }))
}

/// `cache adopt <folder>..`: claims old entries for the slides found in `folders` (or named
/// directly). With `dry_run`, only says what it would claim.
pub fn adopt(root: &Path, folders: &[PathBuf], dry_run: bool) -> Result<Value, String> {
    let mut slides = Vec::new();
    for f in folders {
        if f.is_file() {
            slides.push(f.clone());
        } else if f.is_dir() {
            slides_under(f, &mut slides);
        } else {
            return Err(format!("{}: no such folder or slide", f.display()));
        }
    }
    let unmatched_before = unmatched_keys(root)?;
    let found = cache::adopt(root, &slides, dry_run);
    let claimed: HashSet<&str> = found.iter().filter(|a| a.claim == Claim::Adopted && a.error.is_none()).map(|a| a.key.as_str()).collect();
    let still: Vec<&(String, u64)> = unmatched_before.iter().filter(|(k, _)| !claimed.contains(k.as_str())).collect();
    let count = |c: Claim| found.iter().filter(|a| a.claim == c).count();
    let bytes = |c: Claim| found.iter().filter(|a| a.claim == c).map(|a| a.bytes).sum::<u64>();
    Ok(json!({
        "schema": "wsi.cache-adopt/1",
        "dry_run": dry_run,
        "slides": slides.len(),
        "adopted": { "entries": count(Claim::Adopted), "bytes": bytes(Claim::Adopted) },
        "recorded": { "entries": count(Claim::Recorded), "bytes": bytes(Claim::Recorded) },
        "stale": { "entries": count(Claim::Stale), "bytes": bytes(Claim::Stale) },
        "errors": found.iter().filter(|a| a.error.is_some()).count(),
        "unmatched_after": { "entries": still.len(), "bytes": still.iter().map(|(_, b)| b).sum::<u64>() },
        "items": found,
    }))
}

/// The keys and sizes of the entries no slide has claimed.
fn unmatched_keys(root: &Path) -> Result<Vec<(String, u64)>, String> {
    let entries = cache::scan(root).map_err(|e| format!("{}: {e}", root.display()))?;
    Ok(entries.into_iter().filter(|e| e.state == cache::State::Unmatched).map(|e| (e.key, e.bytes)).collect())
}

/// Every slide file under `dir`, at any depth; folders reached through links are not followed.
fn slides_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for item in rd.flatten() {
        let Ok(ft) = item.file_type() else { continue };
        let path = item.path();
        if ft.is_dir() {
            slides_under(&path, out);
        } else if (ft.is_file() || ft.is_symlink()) && wsi_library::is_slide(&path) {
            out.push(path);
        }
    }
}

/// `cache prune`: removes what the policy picks (or, with `dry_run`, only says).
pub fn prune(root: &Path, a: &PruneArgs, held: &HashSet<String>) -> Result<Value, String> {
    let entries = cache::scan(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let open = guard(root, a.dry_run, held)?;
    let policy = a.policy(root);
    let plan = cache::plan(&entries, &policy, cache::now(), &open);
    finish(root, &entries, &plan, a.dry_run, &open)
}

/// `cache clear [<slide>]`: every entry (or the slide's), except ones open in a viewer.
pub fn clear(root: &Path, slide: Option<&Path>, dry_run: bool, held: &HashSet<String>) -> Result<Value, String> {
    let entries = cache::scan(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let open = guard(root, dry_run, held)?;
    let plan = cache::plan_clear(&entries, slide, root, &open);
    if let Some(s) = slide
        && plan.is_empty()
    {
        let key = wsi_slide::cache_dir_for(root, s);
        let held = key.file_name().is_some_and(|k| open.contains(&*k.to_string_lossy()));
        return Err(if held { format!("{} is open in the viewer: close it first", s.display()) } else { format!("{} has nothing in the cache", s.display()) });
    }
    finish(root, &entries, &plan, dry_run, &open)
}

/// The protected set, or a refusal; a dry run never refuses (it removes nothing).
fn guard(root: &Path, dry_run: bool, held: &HashSet<String>) -> Result<HashSet<String>, String> {
    match protected(root) {
        Ok(p) => Ok(&p | held),
        Err(_) if dry_run => Ok(held.clone()),
        Err(e) => Err(e),
    }
}

fn finish(root: &Path, entries: &[Entry], plan: &[Removal], dry_run: bool, open: &HashSet<String>) -> Result<Value, String> {
    let now = cache::now();
    let planned_bytes: u64 = plan.iter().map(|r| entries[r.entry].bytes).sum();
    let total: u64 = entries.iter().map(|e| e.bytes).sum();
    let items: Vec<Value> = plan
        .iter()
        .map(|r| {
            let mut v = entry_json(&entries[r.entry], now, open);
            v["reason"] = json!(r.reason);
            v
        })
        .collect();
    let swept = if dry_run { None } else { Some(cache::remove(entries, plan)) };
    let after = match swept {
        Some(_) => cache::scan(root).map(|e| e.iter().map(|x| x.bytes).sum::<u64>()).unwrap_or(total.saturating_sub(planned_bytes)),
        None => total.saturating_sub(planned_bytes),
    };
    Ok(json!({
        "schema": "wsi.cache-prune/1",
        "dry_run": dry_run,
        "before": { "entries": entries.len(), "bytes": total },
        "removed": { "entries": swept.map_or(plan.len(), |s| s.removed), "bytes": swept.map_or(planned_bytes, |s| s.bytes) },
        "after": { "entries": entries.len() - swept.map_or(plan.len(), |s| s.removed), "bytes": after },
        "kept_open": entries.iter().filter(|e| open.contains(&e.key)).count(),
        "by_reason": by_reason(entries, plan),
        "items": items,
    }))
}

fn by_reason(entries: &[Entry], plan: &[Removal]) -> Value {
    let mut out = serde_json::Map::new();
    for r in plan {
        let name = serde_json::to_value(r.reason).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let slot = out.entry(name).or_insert_with(|| json!({ "entries": 0, "bytes": 0 }));
        slot["entries"] = json!(slot["entries"].as_u64().unwrap_or(0) + 1);
        slot["bytes"] = json!(slot["bytes"].as_u64().unwrap_or(0) + entries[r.entry].bytes);
    }
    Value::Object(out)
}

// ---- Human output --------------------------------------------------------------------------

fn state_word(v: &Value) -> &str {
    v["state"].as_str().unwrap_or("?")
}

pub fn print_status(v: &Value) {
    println!("{}", v["root"].as_str().unwrap_or(""));
    println!(
        "  {} entries, {} of a {} budget; {} to tidy (slide gone, replaced, or build interrupted); unused entries expire after {} days",
        v["entries"],
        cache::show_size(v["bytes"].as_u64().unwrap_or(0)),
        cache::show_size(v["budget"].as_u64().unwrap_or(0)),
        v["orphans"],
        v["max_age_days"],
    );
    let un = &v["unmatched"];
    if un["entries"].as_u64().unwrap_or(0) > 0 {
        println!(
            "  {} unmatched entries ({}): built before entries kept a record, claimed by no slide; `eosin cache adopt <folder>` claims them, `prune --unmatched` removes the rest",
            un["entries"],
            cache::show_size(un["bytes"].as_u64().unwrap_or(0)),
        );
    }
    for e in v["items"].as_array().into_iter().flatten() {
        let slide = e["slide"].as_str().unwrap_or("(no slide has claimed it)");
        let open = if e["open"].as_bool() == Some(true) { " open" } else { "" };
        println!("  {:<11}{:>9}  {:>4} d  {}{}", state_word(e), cache::show_size(e["bytes"].as_u64().unwrap_or(0)), e["days_unused"], slide, open);
    }
}

pub fn print_adopt(v: &Value) {
    let dry = v["dry_run"].as_bool() == Some(true);
    let part = |k: &str| format!("{} ({})", v[k]["entries"], cache::show_size(v[k]["bytes"].as_u64().unwrap_or(0)));
    println!("{} slides found", v["slides"]);
    println!("  {} {}", if dry { "would adopt " } else { "adopted     " }, part("adopted"));
    println!("  already recorded {}", part("recorded"));
    println!("  stale        {} (built from another file at that path; stays unmatched)", part("stale"));
    println!("  unmatched {} {}", if dry { "would remain" } else { "remain" }, part("unmatched_after"));
    if v["errors"].as_u64().unwrap_or(0) > 0 {
        println!("  {} records couldn't be written (see --json)", v["errors"]);
    }
}

pub fn print_prune(v: &Value) {
    let verb = if v["dry_run"].as_bool() == Some(true) { "would remove" } else { "removed" };
    let b = |p: &str| cache::show_size(v[p]["bytes"].as_u64().unwrap_or(0));
    println!("{} {} entries ({}); {} entries, {} before; {} entries, {} after", verb, v["removed"]["entries"], b("removed"), v["before"]["entries"], b("before"), v["after"]["entries"], b("after"));
    if let Some(m) = v["by_reason"].as_object() {
        for (reason, r) in m {
            println!("  {reason:<13}{:>4} entries {:>9}", r["entries"], cache::show_size(r["bytes"].as_u64().unwrap_or(0)));
        }
    }
    if v["kept_open"].as_u64().unwrap_or(0) > 0 {
        println!("  kept {} entries open in the viewer", v["kept_open"]);
    }
}
