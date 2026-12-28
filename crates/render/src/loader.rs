//! Tiles decoded on a pool of worker threads into the [`TileCache`], in the order the view asks.
//!
//! As darkline's page renderer: the view hands over its whole wish list, in priority order, every
//! time it moves; the list replaces the queue, so work for where the view no longer is drops out
//! without being done. Workers take from the front, read the tile from its [`TileSource`], and
//! call `notify` (which wakes the UI) as each one lands. The UI thread never decodes.
//!
//! The UI thread takes the state lock on every step of a pan, so nothing slow runs under it: tiles
//! are copied before it is taken and freed after it is let go.

use crate::cache::{CacheStats, Priority, Released, TileCache, TileImage, TileKey};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use wsi_slide::{TileError, TileSource};

/// One tile wanted.
#[derive(Clone)]
pub struct Job {
    pub key: TileKey,
    pub generation: u32,
    pub priority: Priority,
    pub source: Arc<dyn TileSource>,
}

/// What the loader has done, for the debug overlay and measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoaderStats {
    pub cache: CacheStats,
    pub queued: usize,
    pub in_flight: usize,
    pub decoded: u64,
    pub failed: usize,
    /// Pixels decoded, and the seconds workers spent decoding them (summed over workers).
    pub decoded_pixels: u64,
    pub decode_seconds: f64,
    pub threads: usize,
}

impl LoaderStats {
    /// Megapixels a second one worker decodes.
    pub fn megapixels_per_worker_second(&self) -> f64 {
        if self.decode_seconds <= 0.0 { 0.0 } else { self.decoded_pixels as f64 / 1e6 / self.decode_seconds }
    }
}

type Notify = Arc<dyn Fn() + Send + Sync>;

struct State {
    queue: VecDeque<Job>,
    in_flight: HashMap<TileKey, u32>,
    cache: TileCache,
    /// Tiles that can't be read: not asked for again.
    failed: HashSet<TileKey>,
    /// Tiles a pyramid build hasn't reached: asked for again after `retry_pending`.
    pending: HashSet<TileKey>,
    /// The tiles on screen: never evicted.
    keep: HashSet<TileKey>,
    decoded: u64,
    decoded_pixels: u64,
    decode_seconds: f64,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    work: Condvar,
    notify: Mutex<Option<Notify>>,
    /// Set whenever a tile lands, for the UI's poll to see without taking the state lock.
    landed: AtomicBool,
}

pub struct TileLoader {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl TileLoader {
    /// `threads` workers (0: from the core count), `budget` bytes of cached tiles.
    pub fn new(threads: usize, budget: usize) -> Self {
        let threads = if threads == 0 { default_threads() } else { threads };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                in_flight: HashMap::new(),
                cache: TileCache::new(budget),
                failed: HashSet::new(),
                pending: HashSet::new(),
                keep: HashSet::new(),
                decoded: 0,
                decoded_pixels: 0,
                decode_seconds: 0.0,
                shutdown: false,
            }),
            work: Condvar::new(),
            notify: Mutex::new(None),
            landed: AtomicBool::new(false),
        });
        let threads = (0..threads)
            .map(|i| {
                let shared = shared.clone();
                std::thread::Builder::new().name(format!("tile-{i}")).spawn(move || worker(shared)).expect("spawn tile worker")
            })
            .collect();
        Self { shared, threads }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called from a worker whenever a tile lands (wake the UI here).
    pub fn set_notify(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.shared.notify.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    /// Replaces the queue with `jobs` (highest priority first), leaving out what's cached, being
    /// read, failed or pending; `keep` is what the view draws now, spared from eviction.
    pub fn request(&self, jobs: Vec<Job>, keep: HashSet<TileKey>) {
        let mut s = self.state();
        s.keep = keep;
        let mut seen = HashSet::with_capacity(jobs.len());
        let mut queue = VecDeque::with_capacity(jobs.len());
        for j in jobs {
            if !seen.insert(j.key) || s.cache.has(&j.key, j.generation) || s.in_flight.get(&j.key) == Some(&j.generation) || s.failed.contains(&j.key) || s.pending.contains(&j.key) {
                continue;
            }
            queue.push_back(j);
        }
        let any = !queue.is_empty();
        s.queue = queue;
        drop(s);
        if any {
            self.shared.work.notify_all();
        }
    }

    /// The cached tile, whatever its generation, marked as recently used.
    pub fn get(&self, key: &TileKey) -> Option<Arc<TileImage>> {
        self.state().cache.get(key).map(|(img, _)| img)
    }

    /// Every cached tile of `keys` (the view's whole draw list in one lock).
    pub fn get_many(&self, keys: &[TileKey]) -> Vec<Option<Arc<TileImage>>> {
        let mut s = self.state();
        keys.iter().map(|k| s.cache.get(k).map(|(img, _)| img)).collect()
    }

    /// A pyramid build moved on: pending tiles may be readable now.
    pub fn retry_pending(&self) {
        self.state().pending.clear();
    }

    /// Takes whether a tile landed since the last call.
    pub fn take_landed(&self) -> bool {
        self.shared.landed.swap(false, Ordering::AcqRel)
    }

    /// Forgets slide `slide`: its cached tiles, failures and queued work.
    pub fn forget_slide(&self, slide: u64) {
        let mut s = self.state();
        let released = s.cache.remove_slide(slide);
        s.failed.retain(|k| k.slide != slide);
        s.pending.retain(|k| k.slide != slide);
        s.queue.retain(|j| j.key.slide != slide);
        drop(s);
        drop(released);
    }

    pub fn set_budget(&self, bytes: usize) {
        let mut s = self.state();
        let keep = std::mem::take(&mut s.keep);
        let released = s.cache.set_budget(bytes, &keep);
        s.keep = keep;
        drop(s);
        drop(released);
    }

    /// Nothing queued or being read: the view has everything it asked for that exists.
    pub fn idle(&self) -> bool {
        let s = self.state();
        s.queue.is_empty() && s.in_flight.is_empty()
    }

    pub fn stats(&self) -> LoaderStats {
        let s = self.state();
        LoaderStats {
            cache: s.cache.stats(),
            queued: s.queue.len(),
            in_flight: s.in_flight.len(),
            decoded: s.decoded,
            failed: s.failed.len(),
            decoded_pixels: s.decoded_pixels,
            decode_seconds: s.decode_seconds,
            threads: self.threads.len(),
        }
    }
}

impl Drop for TileLoader {
    fn drop(&mut self) {
        self.state().shutdown = true;
        self.shared.work.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Workers: the cores less two (the UI thread and the compositor), between 2 and 8. More than 8
/// only contend on OpenSlide's per-slide locks.
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get().saturating_sub(2)).unwrap_or(4).clamp(2, 8)
}

fn worker(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.shutdown {
                    return;
                }
                if let Some(j) = s.queue.pop_front() {
                    s.in_flight.insert(j.key, j.generation);
                    break j;
                }
                s = shared.work.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        let start = Instant::now();
        // A panic in a decoder fails this tile, not the worker.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.source.read_tile(job.key.coord))).unwrap_or_else(|_| Err(TileError::Failed("the decoder panicked".into())));
        let seconds = start.elapsed().as_secs_f64();
        let result = result.map(|img| Arc::new(TileImage { width: img.width, height: img.height, pixels: img.data.into() }));
        let mut released = Released::new();
        let landed = {
            let mut s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            s.in_flight.remove(&job.key);
            match result {
                Ok(tile) => {
                    s.decoded += 1;
                    s.decoded_pixels += tile.width as u64 * tile.height as u64;
                    s.decode_seconds += seconds;
                    let keep = std::mem::take(&mut s.keep);
                    released = s.cache.insert(job.key, tile, job.generation, job.priority, &keep);
                    s.keep = keep;
                    true
                }
                Err(TileError::Pending) => {
                    s.pending.insert(job.key);
                    false
                }
                Err(TileError::Failed(e)) => {
                    eprintln!("eosin: tile {:?} of slide {} failed: {e}", job.key.coord, job.key.slide);
                    s.failed.insert(job.key);
                    true
                }
            }
        };
        drop(released);
        if landed {
            shared.landed.store(true, Ordering::Release);
            let n = shared.notify.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(n) = n {
                n();
            }
        }
    }
}
