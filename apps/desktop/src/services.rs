//! Work off the UI thread: opening slides, thumbnails and associated images, and building the
//! pyramids single-level slides need. Each service is one thread with a queue the app replaces or
//! pushes to; results land in an inbox and wake the app (`Waker`), whose `poll` drains them. The
//! UI thread never opens a file or decodes an image.

use rune::Pixels;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use wsi_slide::{RgbaImage, Slide, TileSource, cache};

pub type Waker = rune::Waker;

/// Slides held open after nothing shows them, most recent first: flipping back to a slide finds
/// it open, with its tiles still cached.
const KEEP_RECENT: usize = 6;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// An open slide: the handle every pane, thumbnail and build of the same file shares, so a pane
/// sees its slide's build progress as it paints in.
pub struct Opened {
    /// Names the slide's tiles in the cache (`TileKey::slide`).
    pub id: u64,
    pub path: PathBuf,
    pub slide: Arc<Slide>,
}

impl Opened {
    pub fn source(&self) -> Arc<dyn TileSource> {
        self.slide.clone()
    }
}

/// The open slides, by path.
pub struct Registry {
    cache_root: PathBuf,
    next_id: AtomicU64,
    open: Mutex<OpenSlides>,
    waker: OnceLock<Waker>,
}

/// The open slides, and their paths most recently used first.
#[derive(Default)]
struct OpenSlides {
    by_path: HashMap<PathBuf, Arc<Opened>>,
    recent: VecDeque<PathBuf>,
}

impl OpenSlides {
    fn used(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.push_front(path.to_path_buf());
    }
}

impl Registry {
    pub fn new(cache_root: PathBuf) -> Arc<Registry> {
        Arc::new(Registry { cache_root, next_id: AtomicU64::new(1), open: Mutex::default(), waker: OnceLock::new() })
    }

    pub fn set_waker(&self, w: Waker) {
        let _ = self.waker.set(w);
    }

    pub fn get(&self, path: &Path) -> Option<Arc<Opened>> {
        lock(&self.open).by_path.get(path).cloned()
    }

    /// The slide at `path`, opened now if it isn't (off the UI thread: the services call this).
    pub fn open(&self, path: &Path) -> Result<Arc<Opened>, String> {
        if let Some(o) = self.touch(path) {
            return Ok(o);
        }
        let slide = Slide::open(path, &self.cache_root).map_err(|e| e.to_string())?;
        if let Some(c) = slide.cached() {
            c.record_open();
        }
        if let Some(w) = self.waker.get() {
            let w = w.clone();
            slide.on_progress(move || w());
        }
        let opened = Arc::new(Opened { id: self.next_id.fetch_add(1, Ordering::Relaxed), path: path.to_path_buf(), slide: Arc::new(slide) });
        let mut g = lock(&self.open);
        // Another thread may have opened it meanwhile: the first one stays.
        let o = g.by_path.entry(path.to_path_buf()).or_insert(opened).clone();
        g.used(path);
        Ok(o)
    }

    /// The disk-cache entries of the open slides (their folders' names): housekeeping never
    /// removes these.
    pub fn cache_keys(&self) -> HashSet<String> {
        lock(&self.open).by_path.values().filter_map(|o| Some(o.slide.cached()?.cache_dir().file_name()?.to_string_lossy().into_owned())).collect()
    }

    pub fn cache_root(&self) -> &Path {
        &self.cache_root
    }

    fn touch(&self, path: &Path) -> Option<Arc<Opened>> {
        let mut g = lock(&self.open);
        let o = g.by_path.get(path).cloned()?;
        g.used(path);
        Some(o)
    }

    /// Closes slides nothing holds beyond the most recent few; returns their ids, so their tiles
    /// can leave the cache.
    pub fn trim(&self) -> Vec<u64> {
        let mut g = lock(&self.open);
        let OpenSlides { by_path: map, recent: order } = &mut *g;
        let mut closed = Vec::new();
        let mut kept = 0;
        order.retain(|p| {
            let Some(o) = map.get(p) else { return false };
            // Held elsewhere (a pane, a build): stays, and doesn't count against the recent few.
            if Arc::strong_count(o) > 1 {
                return true;
            }
            kept += 1;
            if kept <= KEEP_RECENT {
                return true;
            }
            closed.push(o.id);
            map.remove(p);
            false
        });
        closed
    }
}

/// Results landing for the UI thread, with a wake for each.
pub struct Inbox<T> {
    items: Mutex<Vec<T>>,
    waker: OnceLock<Waker>,
}

impl<T> Inbox<T> {
    pub fn new() -> Arc<Self> {
        Arc::new(Inbox { items: Mutex::new(Vec::new()), waker: OnceLock::new() })
    }
    pub fn push(&self, t: T) {
        lock(&self.items).push(t);
        if let Some(w) = self.waker.get() {
            w();
        }
    }
    pub fn set_waker(&self, w: Waker) {
        let _ = self.waker.set(w);
    }
    pub fn drain(&self) -> Vec<T> {
        std::mem::take(&mut *lock(&self.items))
    }
}

/// A queue one worker thread pulls from, newest requests first where `urgent`.
struct Queue<T> {
    items: Mutex<(VecDeque<T>, bool)>,
    ready: Condvar,
}

impl<T: PartialEq> Queue<T> {
    fn new() -> Arc<Self> {
        Arc::new(Queue { items: Mutex::new((VecDeque::new(), false)), ready: Condvar::new() })
    }
    fn push(&self, t: T, urgent: bool) {
        let mut g = lock(&self.items);
        g.0.retain(|x| *x != t);
        if urgent { g.0.push_front(t) } else { g.0.push_back(t) }
        self.ready.notify_one();
    }
    fn pop(&self) -> Option<T> {
        let mut g = lock(&self.items);
        loop {
            if g.1 {
                return None;
            }
            if let Some(t) = g.0.pop_front() {
                return Some(t);
            }
            g = self.ready.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    fn clear(&self) {
        lock(&self.items).0.clear();
    }
    fn close(&self) {
        lock(&self.items).1 = true;
        self.ready.notify_all();
    }
}

/// What a service hands back.
pub enum Landed {
    /// A slide opened for a pane.
    Opened { path: PathBuf, result: Result<Arc<Opened>, String> },
    /// A thumbnail: `None` while the slide's pyramid isn't built; with the tissue's bounding
    /// box in it, as fractions of the slide (see [`wsi_render::tissue`]).
    Thumb { path: PathBuf, result: Result<Option<Pictures>, String>, tissue: Option<[f64; 4]> },
    /// A slide's label and macro images, for the info panel.
    Associated { path: PathBuf, images: Vec<(String, RgbaImage)> },
    /// A pyramid build finished (or failed).
    Built { path: PathBuf, result: Result<wsi_slide::BuildReport, String> },
    /// A view exported as PNG (or not).
    /// `quiet`: asked for by an agent, which hears the result itself.
    Exported { path: PathBuf, result: Result<(), String>, quiet: bool },
    /// The cells of a box counted (or not).
    Cells(crate::cells::Finished),
    /// The disk cache was swept: what it holds now, and what went.
    Swept { summary: cache::Summary, swept: cache::Swept },
}

#[derive(PartialEq)]
enum Request {
    Open(PathBuf),
    Thumb(PathBuf),
    Associated(PathBuf),
}

/// Thumbnails' longer side, in pixels (cards are at most about 240 points across on a 2x screen).
pub const THUMB_SIDE: u32 = 480;

/// The side of a slide's small square picture, in pixels (the slide list's, on a 2x screen).
const TILE_SIDE: u32 = 2 * crate::theme::RAIL_THUMB as u32;
/// How much of the tissue's shorter side the small picture shows.
const TILE_SHARE: f64 = 0.7;

/// A slide in pictures: all of it, and a small square of its tissue.
pub struct Pictures {
    pub whole: RgbaImage,
    pub tile: RgbaImage,
}

/// Where the stain is densest, averaged down to the size it is drawn at: shrunk as it is drawn,
/// it would break up into dots.
fn tile(whole: &RgbaImage, tissue: Option<[f64; 4]>) -> RgbaImage {
    let [x0, y0, x1, y1] = tissue.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let across = ((x1 - x0) * whole.width as f64).min((y1 - y0) * whole.height as f64);
    let side = ((across * TILE_SHARE) as u32).max(TILE_SIDE).min(whole.width).min(whole.height);
    let [x, y] = wsi_render::tissue::densest_square(&whole.data, whole.width, whole.height, side);
    whole.crop(x, y, side, side).resize_area(TILE_SIDE, TILE_SIDE)
}

/// A decoded image as a Rune image. On the UI thread only: Rune's images belong to the thread
/// that runs the view.
pub fn pixels(img: RgbaImage) -> Pixels {
    Pixels::from_shared(img.width, img.height, Arc::from(img.data))
}

pub struct Services {
    pub registry: Arc<Registry>,
    pub inbox: Arc<Inbox<Landed>>,
    /// Opening for panes: never waits behind thumbnails.
    open: Arc<Queue<Request>>,
    /// Thumbnails and associated images.
    images: Arc<Queue<Request>>,
    build: Arc<Queue<PathBuf>>,
    building: Arc<Mutex<Option<PathBuf>>>,
    /// Disk-cache housekeeping, one job at a time: a sweep at start and after each build, and
    /// claiming old entries for a library's slides when it opens.
    sweep: Arc<Queue<CacheJob>>,
    cancel: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Services {
    pub fn new(registry: Arc<Registry>, build_threads: usize) -> Services {
        let inbox = Inbox::new();
        let open: Arc<Queue<Request>> = Queue::new();
        let images: Arc<Queue<Request>> = Queue::new();
        let build: Arc<Queue<PathBuf>> = Queue::new();
        let building = Arc::new(Mutex::new(None));
        let sweep: Arc<Queue<CacheJob>> = Queue::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        // One opener (each open on its own short thread), two image workers (thumbnails are a few
        // milliseconds of I/O and resampling each), one builder (a build uses its own threads).
        threads.push(spawn_opener(open.clone(), registry.clone(), inbox.clone()));
        for i in 0..2 {
            threads.push(spawn(&format!("wsi-images-{i}"), images.clone(), registry.clone(), inbox.clone()));
        }
        {
            let (queue, registry, inbox) = (sweep.clone(), registry.clone(), inbox.clone());
            threads.push(
                std::thread::Builder::new()
                    .name("wsi-cache".into())
                    .spawn(move || {
                        while let Some(job) = queue.pop() {
                            let run = || {
                                if let CacheJob::Adopt(slides) = &job {
                                    cache::adopt(registry.cache_root(), slides, false);
                                }
                                sweep_cache(&registry, job == CacheJob::Clear)
                            };
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                                Ok(Ok(l)) => inbox.push(l),
                                Ok(Err(e)) => eprintln!("eosin: cache housekeeping: {e}"),
                                Err(_) => eprintln!("eosin: cache housekeeping panicked"),
                            }
                        }
                    })
                    .expect("spawn the cache thread"),
            );
        }
        // Housekeeping once at start, off the UI thread.
        sweep.push(CacheJob::Sweep, false);
        {
            let (build, registry, inbox, building, cancel, sweep) = (build.clone(), registry.clone(), inbox.clone(), building.clone(), cancel.clone(), sweep.clone());
            threads.push(
                std::thread::Builder::new()
                    .name("wsi-build".into())
                    .spawn(move || {
                        while let Some(path) = build.pop() {
                            *lock(&building) = Some(path.clone());
                            let result = registry.open(&path).and_then(|o| match o.slide.build(build_threads, &cancel) {
                                Ok(r) => Ok(r),
                                Err(wsi_slide::BuildError::NotNeeded) => Err(String::new()),
                                Err(e) => Err(e.to_string()),
                            });
                            *lock(&building) = None;
                            if cancel.load(Ordering::Acquire) {
                                return;
                            }
                            // Nothing to build (already built): no news.
                            if result.as_ref().is_err_and(|e| e.is_empty()) {
                                continue;
                            }
                            // The cache grew: keep it within its budget.
                            if result.is_ok() {
                                sweep.push(CacheJob::Sweep, false);
                            }
                            inbox.push(Landed::Built { path, result });
                        }
                    })
                    .expect("spawn the build thread"),
            );
        }
        Services { registry, inbox, open, images, build, building, sweep, cancel, threads }
    }

    /// Sweeps the disk cache again (in the background).
    pub fn sweep_cache(&self) {
        self.sweep.push(CacheJob::Sweep, false);
    }

    /// Empties the disk cache but for the slides open here (in the background).
    pub fn clear_cache(&self) {
        self.sweep.push(CacheJob::Clear, true);
    }

    /// Lets go of the builds that wait; the one running goes on.
    pub fn drop_builds(&self) {
        self.build.clear();
    }

    /// Claims old cache entries for `slides` (a library just opened), then sweeps; in the
    /// background. No slide is opened.
    pub fn adopt_cache(&self, slides: Vec<PathBuf>) {
        self.sweep.push(CacheJob::Adopt(slides), false);
    }

    pub fn set_waker(&self, w: Waker) {
        self.registry.set_waker(w.clone());
        let _ = self.inbox.waker.set(w);
    }

    pub fn open(&self, path: &Path) {
        self.open.push(Request::Open(path.to_path_buf()), true);
    }

    pub fn thumb(&self, path: &Path) {
        self.images.push(Request::Thumb(path.to_path_buf()), false);
    }

    pub fn associated(&self, path: &Path) {
        self.images.push(Request::Associated(path.to_path_buf()), true);
    }

    /// Queues a pyramid build; `urgent` (a slide on screen) goes first.
    pub fn build(&self, path: &Path, urgent: bool) {
        if lock(&self.building).as_deref() == Some(path) {
            return;
        }
        self.build.push(path.to_path_buf(), urgent);
    }

    /// The slide whose pyramid is building now.
    pub fn building(&self) -> Option<PathBuf> {
        lock(&self.building).clone()
    }
}

fn spawn(name: &str, queue: Arc<Queue<Request>>, registry: Arc<Registry>, inbox: Arc<Inbox<Landed>>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            while let Some(req) = queue.pop() {
                let landed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(&registry, req)));
                match landed {
                    Ok(Some(l)) => inbox.push(l),
                    Ok(None) => {}
                    Err(_) => eprintln!("eosin: a background request panicked"),
                }
            }
        })
        .expect("spawn a service thread")
}

/// The opener: each open runs on a thread of its own, so one file that can't be read yet (macOS
/// holding the read while it asks for access to the folder, a slow network share) never holds
/// up the next. A path already opening isn't opened twice.
fn spawn_opener(queue: Arc<Queue<Request>>, registry: Arc<Registry>, inbox: Arc<Inbox<Landed>>) -> std::thread::JoinHandle<()> {
    let opening: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
    std::thread::Builder::new()
        .name("wsi-open".into())
        .spawn(move || {
            while let Some(req) = queue.pop() {
                let Request::Open(path) = req else { continue };
                if !lock(&opening).insert(path.clone()) {
                    continue;
                }
                let (registry, inbox, opening) = (registry.clone(), inbox.clone(), opening.clone());
                let spawned = std::thread::Builder::new().name("wsi-open-file".into()).spawn(move || {
                    let landed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(&registry, Request::Open(path.clone()))));
                    lock(&opening).remove(&path);
                    match landed {
                        Ok(Some(l)) => inbox.push(l),
                        Ok(None) => {}
                        Err(_) => inbox.push(Landed::Opened { path, result: Err("opening the slide failed unexpectedly".into()) }),
                    }
                });
                if let Err(e) = spawned {
                    eprintln!("eosin: couldn't start an open: {e}");
                }
            }
        })
        .expect("spawn the opener")
}

/// Work for the disk-cache thread (a job already waiting isn't queued twice).
#[derive(PartialEq)]
enum CacheJob {
    Sweep,
    /// Remove every entry, but for the slides open here.
    Clear,
    /// Claim old entries for these slides ([`cache::adopt`]), then sweep.
    Adopt(Vec<PathBuf>),
}

/// One housekeeping pass over the disk cache with the standard policy (orphans, unused entries,
/// the budget), or of every entry (`all`), never touching a slide open here.
fn sweep_cache(registry: &Registry, all: bool) -> std::io::Result<Landed> {
    let root = registry.cache_root();
    let protected = registry.cache_keys();
    let entries = cache::scan(root)?;
    let policy = cache::Policy::standard(root);
    let plan = if all { cache::plan_clear(&entries, None, root, &protected) } else { cache::plan(&entries, &policy, cache::now(), &protected) };
    let swept = cache::remove(&entries, &plan);
    let budget = policy.max_bytes.unwrap_or(cache::DEFAULT_MAX_BYTES);
    let summary = cache::summarize(&cache::scan(root)?, budget);
    Ok(Landed::Swept { summary, swept })
}

fn serve(registry: &Registry, req: Request) -> Option<Landed> {
    Some(match req {
        Request::Open(path) => Landed::Opened { result: registry.open(&path), path },
        Request::Thumb(path) => {
            // A slide already open is shared; one that isn't is opened just for this and closed
            // again, so browsing a library holds no file handles.
            let result = match registry.get(&path) {
                Some(o) => o.slide.thumbnail(THUMB_SIDE).map_err(|e| e.to_string()),
                None => Slide::open(&path, &registry.cache_root).map_err(|e| e.to_string()).and_then(|s| s.thumbnail(THUMB_SIDE).map_err(|e| e.to_string())),
            };
            let tissue = result.as_ref().ok().and_then(Option::as_ref).and_then(|img| wsi_render::tissue::tissue_box(&img.data, img.width, img.height));
            let result = result.map(|img| img.map(|whole| Pictures { tile: tile(&whole, tissue), whole }));
            Landed::Thumb { path, result, tissue }
        }
        Request::Associated(path) => {
            let o = registry.open(&path).ok()?;
            let mut images = Vec::new();
            for name in ["label", "macro"] {
                if o.slide.info().has_associated(name)
                    && let Ok(img) = o.slide.associated_image(name)
                {
                    images.push((name.to_string(), img));
                }
            }
            Landed::Associated { path, images }
        }
    })
}

impl Drop for Services {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.open.close();
        self.images.close();
        self.build.close();
        self.sweep.close();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
