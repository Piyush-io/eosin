//! Housekeeping for the pyramid cache ([`crate::pack`]): what each entry is for, and which
//! entries to remove.
//!
//! Each entry (`<cache>/<hash>/`) keeps an `entry.json` beside its pack: the slide it was built
//! from (path, size, modification time), when it was built and when a viewer last opened it.
//! From that, [`scan`] says what every entry is:
//!
//! - **fresh**: its slide is there and unchanged;
//! - **orphan**: its slide is gone (and the disk it was on is mounted: a slide on an unplugged
//!   drive is *offline*, not gone, and its entry stays);
//! - **stale**: its slide was replaced (another size or time); it would be rebuilt anyway;
//! - **interrupted**: a build that stopped before it finished (temporary files only);
//! - **building**: a build in progress (its files changed in the last minutes); never touched;
//! - **unmatched**: built before entries kept a record, and no slide has claimed it since (by
//!   opening it, or by [`adopt`]). Its slide may be gone; nothing proves it. It is removed only
//!   when asked for by name ([`Policy::unmatched`]), never by age or budget.
//!
//! [`adopt`] gives old entries their record from the slides of a folder: a slide's entry is the
//! hash of its path, and the pack's index holds the size and time of the file it was built from,
//! so no slide is opened.
//!
//! [`plan`] picks what a [`Policy`] removes, never an entry in `protected` (open in a viewer or
//! building there), and [`remove`] does it. Reading ([`scan`], [`plan`]) never writes.

use crate::pack::{Fingerprint, INDEX, PACK};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The record beside each pack.
pub const META: &str = "entry.json";

/// Files of a build newer than this are a build in progress, not an interrupted one.
pub const BUILD_QUIET: Duration = Duration::from_secs(10 * 60);

/// Entries not opened for this long expire by default.
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// The default budget's ceiling, and its share of the disk's free space.
pub const DEFAULT_MAX_BYTES: u64 = 2 << 30;
const FREE_SHARE: f64 = 0.05;

/// What an entry was built from, and when it was last used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub source: PathBuf,
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    /// Seconds since the Unix epoch.
    pub built_at: u64,
    pub last_opened: u64,
}

impl Meta {
    fn fingerprint(&self) -> Fingerprint {
        Fingerprint { size: self.size, mtime_secs: self.mtime_secs, mtime_nanos: self.mtime_nanos }
    }
}

/// Seconds since the Unix epoch, now.
pub fn now() -> u64 {
    secs(SystemTime::now())
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The entry's record, if it has a readable one.
pub fn read_meta(dir: &Path) -> Option<Meta> {
    serde_json::from_slice(&fs::read(dir.join(META)).ok()?).ok()
}

/// Writes the record whole or not at all: a temporary file, then a rename.
fn write_meta(dir: &Path, meta: &Meta) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!("{META}.{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let body = serde_json::to_vec_pretty(meta).map_err(io::Error::other)?;
    let written = File::create(&tmp).and_then(|mut f| f.write_all(&body).and_then(|_| f.sync_all()));
    match written.and_then(|_| fs::rename(&tmp, dir.join(META))) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A pack was just finished for `source` (as `fp`): records it as built and used now.
pub fn record_built(dir: &Path, source: &Path, fp: Fingerprint) -> io::Result<()> {
    let t = now();
    write_meta(dir, &Meta { source: source.to_path_buf(), size: fp.size, mtime_secs: fp.mtime_secs, mtime_nanos: fp.mtime_nanos, built_at: t, last_opened: t })
}

/// A viewer opened `source`, whose complete pack is in `dir`: records the use (and adopts an
/// entry built before entries kept a record). Nothing to do when there is no complete pack.
pub fn record_open(dir: &Path, source: &Path, fp: Fingerprint) -> io::Result<()> {
    let index = dir.join(INDEX);
    if !index.is_file() {
        return Ok(());
    }
    let built_at = read_meta(dir).map(|m| m.built_at).or_else(|| fs::metadata(&index).and_then(|m| m.modified()).ok().map(secs)).unwrap_or_else(now);
    write_meta(dir, &Meta { source: source.to_path_buf(), size: fp.size, mtime_secs: fp.mtime_secs, mtime_nanos: fp.mtime_nanos, built_at, last_opened: now() })
}

/// What [`adopt`] found for one slide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Claim {
    /// An entry without a record, built from this very file: now recorded as the slide's (in a
    /// dry run, it would be).
    Adopted,
    /// The slide's entry already has a record.
    Recorded,
    /// The slide's entry was built from another file at this path (its size or time differ, or
    /// its index is damaged): it stays unmatched, and opening the slide rebuilds it.
    Stale,
}

/// One slide that has an entry in the cache, and what [`adopt`] did with it.
#[derive(Clone, Debug, Serialize)]
pub struct Adoption {
    pub slide: PathBuf,
    pub key: String,
    pub bytes: u64,
    pub claim: Claim,
    /// The record couldn't be written (the entry stays unmatched).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Gives entries built before entries kept a record their record, from `slides`: each slide's
/// entry is found by the hash of its path ([`crate::pack::cache_dir_for`]) and claimed when its
/// index says it was built from this very file (same size and time). No slide is opened. The
/// record's build and last-open times are the index's time, the best the disk knows. Slides with
/// no complete entry are left out; `dry_run` writes nothing.
pub fn adopt(root: &Path, slides: &[PathBuf], dry_run: bool) -> Vec<Adoption> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for slide in slides {
        let dir = crate::pack::cache_dir_for(root, slide);
        let Some(key) = dir.file_name().map(|k| k.to_string_lossy().into_owned()) else { continue };
        let index = dir.join(INDEX);
        if !index.is_file() || !seen.insert(key.clone()) {
            continue;
        }
        let bytes = dir_bytes(&dir);
        let mut error = None;
        let claim = if read_meta(&dir).is_some() {
            Claim::Recorded
        } else {
            match (crate::pack::built_from(&dir), Fingerprint::of(slide)) {
                (Some(built), Ok(now_fp)) if built == now_fp => {
                    if !dry_run {
                        let at = fs::metadata(&index).and_then(|m| m.modified()).map_or_else(|_| now(), secs);
                        let meta = Meta { source: slide.clone(), size: built.size, mtime_secs: built.mtime_secs, mtime_nanos: built.mtime_nanos, built_at: at, last_opened: at };
                        error = write_meta(&dir, &meta).err().map(|e| e.to_string());
                    }
                    Claim::Adopted
                }
                _ => Claim::Stale,
            }
        };
        out.push(Adoption { slide: slide.clone(), key, bytes, claim, error });
    }
    out
}

fn dir_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
}

/// Removes an entry's complete pack and record (its slide changed: it is rebuilt from nothing).
/// A build's temporary files stay; they belong to that build.
pub fn drop_pack(dir: &Path) {
    for f in [INDEX, PACK, META] {
        let _ = fs::remove_file(dir.join(f));
    }
}

/// What an entry is (see the module's notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Fresh,
    Orphan,
    Offline,
    Stale,
    Interrupted,
    Building,
    Unmatched,
}

/// One entry of the cache, as found on disk.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    /// The folder's name (a hash of the slide's path).
    pub key: String,
    pub dir: PathBuf,
    pub bytes: u64,
    pub state: State,
    /// The slide it was built from, when its record says.
    pub source: Option<PathBuf>,
    pub built_at: Option<u64>,
    /// When a viewer last opened it; for an entry without a record, its index's time.
    pub last_used: u64,
    /// Files of interrupted builds inside an entry that is otherwise kept.
    #[serde(skip)]
    pub leftovers: Vec<PathBuf>,
    pub leftover_bytes: u64,
}

/// Every entry under `root` (none when the folder doesn't exist). Reads only.
pub fn scan(root: &Path) -> io::Result<Vec<Entry>> {
    let rd = match fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let quiet_since = SystemTime::now().checked_sub(BUILD_QUIET).unwrap_or(UNIX_EPOCH);
    let mut out = Vec::new();
    for item in rd.flatten() {
        let dir = item.path();
        let key = item.file_name().to_string_lossy().into_owned();
        if !dir.is_dir() || !is_key(&key) {
            continue;
        }
        out.push(inspect(&dir, key, quiet_since));
    }
    out.sort_by(|a, b| b.last_used.cmp(&a.last_used).then_with(|| a.key.cmp(&b.key)));
    Ok(out)
}

/// Entry folders are 16 hex digits ([`crate::pack::cache_dir_for`]); anything else isn't ours.
fn is_key(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn inspect(dir: &Path, key: String, quiet_since: SystemTime) -> Entry {
    let mut bytes = 0;
    let mut temps = Vec::new();
    let mut newest_temp = UNIX_EPOCH;
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = f.metadata() else { continue };
        bytes += m.len();
        if f.file_name().to_string_lossy().ends_with(".tmp") {
            let t = m.modified().unwrap_or(UNIX_EPOCH);
            newest_temp = newest_temp.max(t);
            temps.push((f.path(), m.len(), t));
        }
    }
    let index = dir.join(INDEX);
    let index_time = fs::metadata(&index).and_then(|m| m.modified()).ok();
    // A build makes its folder before its first temporary file: a recent folder with no index yet
    // is a build starting, not one that was interrupted.
    let starting = index_time.is_none() && fs::metadata(dir).and_then(|m| m.modified()).is_ok_and(|t| t > quiet_since);
    let building = newest_temp > quiet_since || starting;
    let meta = read_meta(dir);
    let last_used = meta.as_ref().map(|m| m.last_opened).or(index_time.map(secs)).unwrap_or_else(|| secs(newest_temp));
    let state = if building {
        State::Building
    } else if index_time.is_none() {
        State::Interrupted
    } else {
        match &meta {
            None => State::Unmatched,
            Some(m) => source_state(m),
        }
    };
    // Temporary files left by an interrupted build, in an entry whose pack is complete.
    let (leftovers, leftover_bytes) = if building || state == State::Interrupted {
        (Vec::new(), 0)
    } else {
        (temps.iter().map(|t| t.0.clone()).collect(), temps.iter().map(|t| t.1).sum())
    };
    Entry { key, dir: dir.to_path_buf(), bytes, state, source: meta.as_ref().map(|m| m.source.clone()), built_at: meta.as_ref().map(|m| m.built_at), last_used, leftovers, leftover_bytes }
}

fn source_state(m: &Meta) -> State {
    match Fingerprint::of(&m.source) {
        Ok(fp) if fp == m.fingerprint() => State::Fresh,
        Ok(_) => State::Stale,
        Err(_) if mounted(&m.source) => State::Orphan,
        Err(_) => State::Offline,
    }
}

/// Whether the disk `path` lives on is attached: its mount point exists. Paths on the system
/// disk always are; ones under `/Volumes/<disk>` (macOS), `/media/<user>/<disk>`,
/// `/run/media/<user>/<disk>`, `/mnt/<disk>` (Linux) or a drive letter (Windows) need it there.
pub fn mounted(path: &Path) -> bool {
    mount_point(path).is_none_or(|m| m.exists())
}

fn mount_point(path: &Path) -> Option<PathBuf> {
    let parts: Vec<Component> = path.components().collect();
    if let Some(Component::Prefix(p)) = parts.first() {
        let mut root = PathBuf::from(p.as_os_str());
        root.push(std::path::MAIN_SEPARATOR_STR);
        return Some(root);
    }
    let names: Vec<&str> = parts.iter().filter_map(|c| if let Component::Normal(n) = c { n.to_str() } else { None }).collect();
    let depth = match names.as_slice() {
        ["Volumes", _, ..] | ["mnt", _, ..] => 2,
        ["media", _, _, ..] => 3,
        ["run", "media", _, _, ..] => 4,
        _ => return None,
    };
    Some(names[..depth].iter().fold(PathBuf::from("/"), |p, n| p.join(n)))
}

/// What to remove.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// Entries whose slide is gone or replaced, and interrupted builds.
    pub orphans: bool,
    /// Entries not opened for longer than this.
    pub older_than: Option<Duration>,
    /// Least recently opened entries first, until the cache fits.
    pub max_bytes: Option<u64>,
    /// Entries no slide has claimed ([`State::Unmatched`]). Only ever on request: no other rule
    /// removes them.
    pub unmatched: bool,
}

impl Policy {
    /// The housekeeping a viewer runs: orphans, entries unused for `WSI_CACHE_MAX_AGE` (default
    /// 14 days), and the budget [`budget`]. Never unmatched entries.
    pub fn standard(root: &Path) -> Policy {
        Policy { orphans: true, older_than: Some(max_age()), max_bytes: Some(budget(root)), unmatched: false }
    }
}

/// Why an entry goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    Orphan,
    Stale,
    Interrupted,
    Unused,
    OverBudget,
    Unmatched,
    Cleared,
}

/// One entry to remove (by its place in the scanned list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removal {
    pub entry: usize,
    pub reason: Reason,
}

/// What `policy` removes from `entries`, in order, at time `now`. Never an entry whose key is in
/// `protected`, nor a build in progress, nor an unmatched entry unless `policy.unmatched` asks.
pub fn plan(entries: &[Entry], policy: &Policy, now: u64, protected: &HashSet<String>) -> Vec<Removal> {
    let movable = |e: &Entry| !protected.contains(&e.key) && e.state != State::Building && e.state != State::Unmatched;
    let mut out: Vec<Removal> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if protected.contains(&e.key) {
            continue;
        }
        let reason = match e.state {
            State::Building => None,
            State::Unmatched => policy.unmatched.then_some(Reason::Unmatched),
            State::Orphan if policy.orphans => Some(Reason::Orphan),
            State::Stale if policy.orphans => Some(Reason::Stale),
            State::Interrupted if policy.orphans => Some(Reason::Interrupted),
            _ => policy.older_than.filter(|age| now.saturating_sub(e.last_used) > age.as_secs()).map(|_| Reason::Unused),
        };
        if let Some(reason) = reason {
            out.push(Removal { entry: i, reason });
        }
    }
    if let Some(max) = policy.max_bytes {
        let gone: HashSet<usize> = out.iter().map(|r| r.entry).collect();
        let mut total: u64 = entries.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, e)| e.bytes).sum();
        let mut lru: Vec<usize> = (0..entries.len()).filter(|i| !gone.contains(i) && movable(&entries[*i])).collect();
        lru.sort_by_key(|&i| (entries[i].last_used, entries[i].key.clone()));
        for i in lru {
            if total <= max {
                break;
            }
            total -= entries[i].bytes;
            out.push(Removal { entry: i, reason: Reason::OverBudget });
        }
    }
    out
}

/// Every entry, or those built from `slide`, except protected ones and builds in progress.
pub fn plan_clear(entries: &[Entry], slide: Option<&Path>, root: &Path, protected: &HashSet<String>) -> Vec<Removal> {
    let key = slide.map(|s| crate::pack::cache_dir_for(root, s).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| key.as_ref().is_none_or(|k| *k == e.key) && !protected.contains(&e.key) && e.state != State::Building)
        .map(|(i, _)| Removal { entry: i, reason: Reason::Cleared })
        .collect()
}

/// What a sweep did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Swept {
    pub removed: usize,
    pub bytes: u64,
}

/// Removes the planned entries, and the leftovers of interrupted builds in the entries kept.
pub fn remove(entries: &[Entry], plan: &[Removal]) -> Swept {
    let mut done = Swept::default();
    let mut gone = HashSet::new();
    for r in plan {
        let e = &entries[r.entry];
        if fs::remove_dir_all(&e.dir).is_ok() {
            done.removed += 1;
            done.bytes += e.bytes;
            gone.insert(r.entry);
        }
    }
    for (i, e) in entries.iter().enumerate() {
        if gone.contains(&i) {
            continue;
        }
        for f in &e.leftovers {
            let len = fs::metadata(f).map_or(0, |m| m.len());
            if fs::remove_file(f).is_ok() {
                done.bytes += len;
            }
        }
    }
    done
}

/// Totals of a scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub entries: usize,
    pub bytes: u64,
    pub orphans: usize,
    /// Entries no slide has claimed, and their size.
    pub unmatched: usize,
    pub unmatched_bytes: u64,
    pub budget: u64,
}

pub fn summarize(entries: &[Entry], budget: u64) -> Summary {
    let unmatched = || entries.iter().filter(|e| e.state == State::Unmatched);
    Summary {
        entries: entries.len(),
        bytes: entries.iter().map(|e| e.bytes).sum(),
        orphans: entries.iter().filter(|e| matches!(e.state, State::Orphan | State::Stale | State::Interrupted)).count(),
        unmatched: unmatched().count(),
        unmatched_bytes: unmatched().map(|e| e.bytes).sum(),
        budget,
    }
}

/// The cache's budget: `WSI_CACHE_MAX` (e.g. `2G`, `500M`), else the smaller of 2 GiB and 5% of
/// the free space on the cache's disk.
pub fn budget(root: &Path) -> u64 {
    if let Some(b) = std::env::var("WSI_CACHE_MAX").ok().and_then(|v| parse_size(&v).ok()) {
        return b;
    }
    default_budget(free_space(root))
}

/// The smaller of 2 GiB and 5% of `free` bytes (2 GiB when the free space is unknown).
pub fn default_budget(free: Option<u64>) -> u64 {
    free.map_or(DEFAULT_MAX_BYTES, |f| ((f as f64 * FREE_SHARE) as u64).min(DEFAULT_MAX_BYTES))
}

/// How long an unopened entry lives: `WSI_CACHE_MAX_AGE` (e.g. `14d`), else 14 days.
pub fn max_age() -> Duration {
    std::env::var("WSI_CACHE_MAX_AGE").ok().and_then(|v| parse_age(&v).ok()).unwrap_or(DEFAULT_MAX_AGE)
}

/// A size for people, in the same powers of 1024 that [`parse_size`] reads: "1.5 GiB", "340 MiB".
pub fn show_size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..0x10_0000 => format!("{:.0} KiB", b / 1024.0),
        0x10_0000..0x4000_0000 => format!("{:.0} MiB", b / f64::from(1 << 20)),
        _ => format!("{:.1} GiB", b / f64::from(1 << 30)),
    }
}

/// A size: bytes, or a number with K, M, G or T (powers of 1024; a trailing `B` or `iB` allowed).
pub fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim();
    let upper = t.to_ascii_uppercase();
    let body = upper.strip_suffix("IB").or_else(|| upper.strip_suffix('B')).unwrap_or(&upper);
    let (num, unit) = match body.char_indices().find(|(_, c)| c.is_ascii_alphabetic()) {
        Some((at, _)) => (&body[..at], &body[at..]),
        None => (body, ""),
    };
    let shift = match unit.trim() {
        "" => 0,
        "K" => 10,
        "M" => 20,
        "G" => 30,
        "T" => 40,
        _ => return Err(format!("{s:?} isn't a size (try 2G, 500M or a number of bytes)")),
    };
    let n: f64 = num.trim().parse().map_err(|_| format!("{s:?} isn't a size (try 2G, 500M or a number of bytes)"))?;
    if !n.is_finite() || n < 0.0 {
        return Err(format!("{s:?} isn't a size"));
    }
    Ok((n * (1u64 << shift) as f64) as u64)
}

/// An age: a number with `d` (days), `h` (hours), `m` (minutes) or `s`; a bare number is days.
pub fn parse_age(s: &str) -> Result<Duration, String> {
    let t = s.trim().to_ascii_lowercase();
    let (num, unit) = match t.char_indices().find(|(_, c)| c.is_ascii_alphabetic()) {
        Some((at, _)) => (&t[..at], &t[at..]),
        None => (t.as_str(), "d"),
    };
    let secs = match unit {
        "d" | "day" | "days" => 86_400.0,
        "h" | "hour" | "hours" => 3_600.0,
        "m" | "min" | "mins" => 60.0,
        "s" => 1.0,
        _ => return Err(format!("{s:?} isn't an age (try 14d or 12h)")),
    };
    let n: f64 = num.trim().parse().map_err(|_| format!("{s:?} isn't an age (try 14d or 12h)"))?;
    if !n.is_finite() || n < 0.0 {
        return Err(format!("{s:?} isn't an age"));
    }
    Ok(Duration::from_secs_f64(n * secs))
}

/// Free bytes on the disk holding `path` (or its nearest existing ancestor).
pub fn free_space(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    free_space_at(existing)
}

#[cfg(unix)]
fn free_space_at(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is a valid NUL-terminated path and `st` a properly sized out buffer.
    let r = unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) };
    if r != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it filled `st`.
    let st = unsafe { st.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
fn free_space_at(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated; the out pointer is valid; the others may be null.
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::RgbaImage;
    use crate::pack::Pack;
    use crate::pyramid::{Pyramid, TileCoord};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsi-cache-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A finished one-tile pack for `slide` (a real file) in its entry folder under `root`.
    fn built(root: &Path, slide: &Path) -> PathBuf {
        let dir = crate::pack::cache_dir_for(root, slide);
        let fp = Fingerprint::of(slide).unwrap();
        let p = Pyramid::new(2000, 2000);
        let pack = Pack::create(&dir, fp, p, 2).unwrap();
        let t = TileCoord::new(2, 0, 0);
        let (_, _, w, h) = p.tile_rect(t);
        pack.put(t, &RgbaImage::filled(w, h, [200, 100, 150, 255])).unwrap();
        pack.finish().unwrap();
        record_built(&dir, slide, fp).unwrap();
        dir
    }

    fn slide(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, name.as_bytes()).unwrap();
        p
    }

    fn entry(key: &str, bytes: u64, last_used: u64, state: State) -> Entry {
        Entry { key: key.into(), dir: PathBuf::from(key), bytes, state, source: None, built_at: None, last_used, leftovers: Vec::new(), leftover_bytes: 0 }
    }

    fn by_key(entries: &[Entry], plan: &[Removal]) -> Vec<(String, Reason)> {
        plan.iter().map(|r| (entries[r.entry].key.clone(), r.reason)).collect()
    }

    #[test]
    fn a_slide_that_is_gone_leaves_an_orphan() {
        let base = temp("orphan");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let kept = slide(&slides, "AB-1001-25A.tiff");
        let trashed = slide(&slides, "AB-1002-25A.tiff");
        built(&root, &kept);
        built(&root, &trashed);
        fs::remove_file(&trashed).unwrap();
        let entries = scan(&root).unwrap();
        let state = |s: &Path| entries.iter().find(|e| e.source.as_deref() == Some(s)).unwrap().state;
        assert_eq!(state(&kept), State::Fresh);
        assert_eq!(state(&trashed), State::Orphan);
        let p = plan(&entries, &Policy { orphans: true, ..Policy::default() }, now(), &HashSet::new());
        assert_eq!(p.len(), 1);
        assert_eq!(entries[p[0].entry].source.as_deref(), Some(trashed.as_path()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_slide_on_an_unplugged_disk_is_offline_not_gone() {
        assert!(mounted(Path::new("/Users/someone/slides/AB-1001.svs")));
        assert!(!mounted(Path::new("/Volumes/No Such Disk 7f3a/slides/AB-1001.svs")));
        assert!(!mounted(Path::new("/media/u/nodisk-7f3a/AB-1001.svs")));
        assert_eq!(mount_point(Path::new("/Volumes/Lab/x.svs")), Some(PathBuf::from("/Volumes/Lab")));
        assert_eq!(mount_point(Path::new("/run/media/u/Lab/x.svs")), Some(PathBuf::from("/run/media/u/Lab")));
        let m = Meta { source: PathBuf::from("/Volumes/No Such Disk 7f3a/AB-1001.svs"), size: 1, mtime_secs: 1, mtime_nanos: 0, built_at: 1, last_opened: 1 };
        assert_eq!(source_state(&m), State::Offline);
        let entries = vec![entry("aaaaaaaaaaaaaaaa", 10, 0, State::Offline)];
        assert!(plan(&entries, &Policy { orphans: true, ..Policy::default() }, 100, &HashSet::new()).is_empty());
    }

    #[test]
    fn a_changed_slide_makes_its_entry_stale_and_dropped() {
        let base = temp("stale");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1003-25B.tiff");
        let dir = built(&root, &s);
        // The vendor sent a rescan under the same name.
        fs::write(&s, b"a different, longer file").unwrap();
        let entries = scan(&root).unwrap();
        assert_eq!(entries[0].state, State::Stale);
        let p = plan(&entries, &Policy { orphans: true, ..Policy::default() }, now(), &HashSet::new());
        assert_eq!(by_key(&entries, &p), vec![(entries[0].key.clone(), Reason::Stale)]);
        // Opening it drops the old pack, so it is rebuilt from nothing.
        drop_pack(&dir);
        assert!(!dir.join(INDEX).exists() && !dir.join(PACK).exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn over_the_budget_the_least_recently_opened_go_first() {
        let entries = vec![
            entry("aaaaaaaaaaaaaaaa", 400, 300, State::Fresh),
            entry("bbbbbbbbbbbbbbbb", 400, 100, State::Fresh),
            entry("cccccccccccccccc", 400, 200, State::Fresh),
            entry("dddddddddddddddd", 400, 400, State::Fresh),
        ];
        // 1600 bytes, 900 allowed: the two oldest go, oldest first.
        let p = plan(&entries, &Policy { max_bytes: Some(900), ..Policy::default() }, 500, &HashSet::new());
        assert_eq!(by_key(&entries, &p), vec![("bbbbbbbbbbbbbbbb".into(), Reason::OverBudget), ("cccccccccccccccc".into(), Reason::OverBudget)]);
        // Within budget: nothing.
        assert!(plan(&entries, &Policy { max_bytes: Some(1600), ..Policy::default() }, 500, &HashSet::new()).is_empty());
    }

    #[test]
    fn open_and_building_entries_are_never_removed() {
        let entries = vec![
            entry("aaaaaaaaaaaaaaaa", 500, 100, State::Fresh),
            entry("bbbbbbbbbbbbbbbb", 500, 50, State::Orphan),
            entry("cccccccccccccccc", 500, 10, State::Building),
            entry("dddddddddddddddd", 500, 400, State::Fresh),
        ];
        // The oldest fresh entry and the orphan are open in a tab.
        let open: HashSet<String> = ["aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb"].map(String::from).into();
        let all = Policy { orphans: true, older_than: Some(Duration::from_secs(1)), max_bytes: Some(0), unmatched: false };
        let p = plan(&entries, &all, 1000, &open);
        assert_eq!(by_key(&entries, &p), vec![("dddddddddddddddd".into(), Reason::Unused)]);
        assert!(plan_clear(&entries, None, Path::new("/nowhere"), &open).iter().all(|r| entries[r.entry].key == "dddddddddddddddd"));
    }

    #[test]
    fn entries_unopened_too_long_expire() {
        let day = 86_400;
        let entries = vec![entry("aaaaaaaaaaaaaaaa", 1, 100 * day - 15 * day, State::Fresh), entry("bbbbbbbbbbbbbbbb", 1, 100 * day - 2 * day, State::Fresh)];
        let p = plan(&entries, &Policy { older_than: Some(DEFAULT_MAX_AGE), ..Policy::default() }, 100 * day, &HashSet::new());
        assert_eq!(by_key(&entries, &p), vec![("aaaaaaaaaaaaaaaa".into(), Reason::Unused)]);
    }

    #[test]
    fn an_interrupted_build_is_found_and_cleaned_up() {
        let base = temp("interrupted");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1004-25C.tiff");
        let dir = crate::pack::cache_dir_for(&root, &s);
        // A build that stopped half way: its temporary pack only, quiet for an hour.
        let p = Pyramid::new(2000, 2000);
        let pack = Pack::create(&dir, Fingerprint::of(&s).unwrap(), p, 2).unwrap();
        drop(pack);
        let tmp = fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().ends_with(".tmp")).unwrap().path();
        age(&tmp);
        age(&dir);
        let entries = scan(&root).unwrap();
        assert_eq!(entries[0].state, State::Interrupted);
        // The pack never opens (no index), so the slide rebuilds.
        assert!(Pack::open(&dir, Fingerprint::of(&s).unwrap(), p).is_none());
        let plan = plan(&entries, &Policy { orphans: true, ..Policy::default() }, now(), &HashSet::new());
        assert_eq!(by_key(&entries, &plan), vec![(entries[0].key.clone(), Reason::Interrupted)]);
        assert_eq!(remove(&entries, &plan).removed, 1);
        assert!(!dir.exists());

        // A build still writing is left alone.
        let pack = Pack::create(&dir, Fingerprint::of(&s).unwrap(), p, 2).unwrap();
        let entries = scan(&root).unwrap();
        assert_eq!(entries[0].state, State::Building);
        assert!(plan_clear(&entries, None, &root, &HashSet::new()).is_empty());
        pack.discard();

        // A build that has made its folder but no file yet is starting, not interrupted; the
        // same empty folder an hour later is what a killed build left.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(scan(&root).unwrap()[0].state, State::Building);
        age(&dir);
        assert_eq!(scan(&root).unwrap()[0].state, State::Interrupted);
        let _ = fs::remove_dir_all(&base);
    }

    /// Makes a file or folder look last changed an hour ago.
    fn age(path: &Path) {
        File::open(path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
    }

    #[test]
    fn a_corrupt_record_or_index_does_not_break_the_scan() {
        let base = temp("corrupt");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1005-25A.tiff");
        let dir = built(&root, &s);
        fs::write(dir.join(META), b"{ not json").unwrap();
        fs::write(dir.join(INDEX), b"torn").unwrap();
        fs::create_dir_all(root.join("not-an-entry")).unwrap();
        let entries = scan(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].state, State::Unmatched);
        // The damaged index is refused, so the slide rebuilds; opening it records it afresh.
        assert!(Pack::open(&dir, Fingerprint::of(&s).unwrap(), Pyramid::new(2000, 2000)).is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scanning_and_planning_write_nothing() {
        let base = temp("readonly");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let gone = slide(&slides, "AB-1006-25A.tiff");
        let dir = built(&root, &gone);
        fs::remove_file(&gone).unwrap();
        let before = listing(&root);
        let entries = scan(&root).unwrap();
        let p = plan(&entries, &Policy { orphans: true, older_than: Some(Duration::ZERO), max_bytes: Some(0), unmatched: false }, now() + 10, &HashSet::new());
        assert!(!p.is_empty());
        assert_eq!(listing(&root), before);
        assert!(dir.join(PACK).exists());
        let _ = fs::remove_dir_all(&base);
    }

    fn listing(root: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
        let mut out = Vec::new();
        for d in fs::read_dir(root).unwrap().flatten() {
            for f in fs::read_dir(d.path()).unwrap().flatten() {
                let m = f.metadata().unwrap();
                out.push((f.path(), m.len(), m.modified().unwrap()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn opening_records_the_use_and_adopts_old_entries() {
        let base = temp("record");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1007-25A.tiff");
        let dir = built(&root, &s);
        fs::remove_file(dir.join(META)).unwrap();
        assert_eq!(scan(&root).unwrap()[0].state, State::Unmatched);
        record_open(&dir, &s, Fingerprint::of(&s).unwrap()).unwrap();
        let m = read_meta(&dir).unwrap();
        assert_eq!(m.source, s);
        assert!(m.last_opened >= m.built_at);
        assert_eq!(scan(&root).unwrap()[0].state, State::Fresh);
        // No complete pack: nothing recorded.
        let empty = root.join("0123456789abcdef");
        fs::create_dir_all(&empty).unwrap();
        record_open(&empty, &s, Fingerprint::of(&s).unwrap()).unwrap();
        assert!(read_meta(&empty).is_none());
        let _ = fs::remove_dir_all(&base);
    }

    /// An entry as built before entries kept a record: a finished pack, no `entry.json`.
    fn old_entry(root: &Path, slide: &Path) -> PathBuf {
        let dir = built(root, slide);
        fs::remove_file(dir.join(META)).unwrap();
        dir
    }

    #[test]
    fn adoption_claims_an_old_entry_by_its_slides_key() {
        let base = temp("adopt");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1008-25A.tiff");
        let other = slide(&slides, "AB-1009-25A.tiff");
        let dir = old_entry(&root, &s);
        let gone = slide(&slides, "AB-1010-25A.tiff");
        old_entry(&root, &gone);
        fs::remove_file(&gone).unwrap();
        assert!(scan(&root).unwrap().iter().all(|e| e.state == State::Unmatched));
        // `other` has no entry: it is left out.
        let found = adopt(&root, &[s.clone(), other], false);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].claim, found[0].error.as_deref()), (Claim::Adopted, None));
        let m = read_meta(&dir).unwrap();
        let index_time = secs(fs::metadata(dir.join(INDEX)).unwrap().modified().unwrap());
        assert_eq!((m.source.as_path(), m.built_at, m.last_opened), (s.as_path(), index_time, index_time));
        let entries = scan(&root).unwrap();
        let state = |k: &str| entries.iter().find(|e| e.key == k).unwrap().state;
        assert_eq!(state(&found[0].key), State::Fresh);
        // The slide that was trashed claims nothing: its entry stays unmatched.
        assert_eq!(entries.iter().filter(|e| e.state == State::Unmatched).count(), 1);
        assert_eq!(summarize(&entries, 0).unmatched, 1);
        // Adopting again finds the record and changes nothing.
        assert_eq!(adopt(&root, &[s], false)[0].claim, Claim::Recorded);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_changed_file_leaves_its_old_entry_unmatched() {
        let base = temp("adopt-stale");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1011-25A.tiff");
        let dir = old_entry(&root, &s);
        // A rescan under the same name: another size.
        fs::write(&s, b"a rescan, longer than the first file").unwrap();
        let found = adopt(&root, std::slice::from_ref(&s), false);
        assert_eq!(found[0].claim, Claim::Stale);
        assert!(read_meta(&dir).is_none());
        // Same size, another time: still not the file it was built from.
        let t = slide(&slides, "AB-1012-25A.tiff");
        let dir = old_entry(&root, &t);
        File::options().write(true).open(&t).unwrap().set_modified(SystemTime::now() - Duration::from_secs(7200)).unwrap();
        assert_eq!(adopt(&root, std::slice::from_ref(&t), false)[0].claim, Claim::Stale);
        assert!(read_meta(&dir).is_none());
        assert!(scan(&root).unwrap().iter().all(|e| e.state == State::Unmatched));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_dry_run_adoption_writes_nothing() {
        let base = temp("adopt-dry");
        let (slides, root) = (base.join("slides"), base.join("cache"));
        fs::create_dir_all(&slides).unwrap();
        let s = slide(&slides, "AB-1013-25A.tiff");
        let dir = old_entry(&root, &s);
        let before = listing(&root);
        let found = adopt(&root, std::slice::from_ref(&s), true);
        assert_eq!(found[0].claim, Claim::Adopted);
        assert_eq!(listing(&root), before);
        assert!(read_meta(&dir).is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn only_asking_for_unmatched_entries_removes_them() {
        let entries = vec![
            entry("aaaaaaaaaaaaaaaa", 900, 10, State::Unmatched),
            entry("bbbbbbbbbbbbbbbb", 100, 20, State::Fresh),
            entry("cccccccccccccccc", 100, 30, State::Orphan),
        ];
        // Every automatic rule at its harshest: age zero, budget zero. The unmatched entry stays,
        // though it is the oldest and the largest.
        let automatic = Policy { orphans: true, older_than: Some(Duration::ZERO), max_bytes: Some(0), unmatched: false };
        let p = plan(&entries, &automatic, 1000, &HashSet::new());
        assert!(p.iter().all(|r| entries[r.entry].state != State::Unmatched), "{p:?}");
        assert_eq!(p.len(), 2);
        assert!(!Policy::standard(Path::new("/nowhere")).unmatched);
        // Asked for by name: only the unmatched entry goes.
        let asked = Policy { unmatched: true, ..Policy::default() };
        assert_eq!(by_key(&entries, &plan(&entries, &asked, 1000, &HashSet::new())), vec![("aaaaaaaaaaaaaaaa".into(), Reason::Unmatched)]);
        // Never while a viewer has it open.
        let open: HashSet<String> = ["aaaaaaaaaaaaaaaa".to_string()].into();
        assert!(plan(&entries, &asked, 1000, &open).is_empty());
    }

    #[test]
    fn sizes_and_ages_parse() {
        assert_eq!(parse_size("2G"), Ok(2 << 30));
        assert_eq!(parse_size("500M"), Ok(500 << 20));
        assert_eq!(parse_size("1.5GiB"), Ok(3 << 29));
        assert_eq!(parse_size("4096"), Ok(4096));
        assert_eq!(parse_size("10kb"), Ok(10 << 10));
        assert!(parse_size("2X").is_err() && parse_size("").is_err() && parse_size("-1G").is_err());
        assert_eq!(show_size(2 << 30), "2.0 GiB");
        assert_eq!(show_size(500 << 20), "500 MiB");
        assert_eq!(show_size(4096), "4 KiB");
        assert_eq!(parse_age("14d"), Ok(Duration::from_secs(14 * 86_400)));
        assert_eq!(parse_age("12h"), Ok(Duration::from_secs(12 * 3_600)));
        assert_eq!(parse_age("7"), Ok(Duration::from_secs(7 * 86_400)));
        assert!(parse_age("2w").is_err() && parse_age("d").is_err());
        assert_eq!(default_budget(Some(10 << 30)), (10u64 << 30) / 20);
        assert_eq!(default_budget(Some(1 << 40)), DEFAULT_MAX_BYTES);
        assert_eq!(default_budget(None), DEFAULT_MAX_BYTES);
    }
}
