//! Decoded tiles under a hard byte budget, least recently used evicted first.
//!
//! Bytes are counted as decoded RGBA, the memory the tiles actually hold. Tiles the view is
//! drawing (`keep`) are never evicted, even over budget: the budget bounds what's cached beyond
//! the screen, and the screen is bounded by its size. Overview tiles, the backdrop every pan and
//! zoom draws first, go last: they are few, and losing one shows a blank.
//!
//! What a call drops from the cache it hands back ([`Released`]): a tile is about a megabyte to
//! free, and the caller holds a lock the UI thread waits for.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use wsi_slide::TileCoord;

/// One tile of one slide. Which slide is the caller's number for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub slide: u64,
    pub coord: TileCoord,
}

/// Decoded straight-alpha sRGB RGBA8 pixels, shared with the view without copying.
#[derive(Debug)]
pub struct TileImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

impl TileImage {
    pub fn byte_len(&self) -> usize {
        self.pixels.len()
    }
}

/// Eviction order: lower goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Normal = 0,
    Overview = 1,
}

/// Tiles no longer cached. Let go of the cache's lock before dropping them.
pub type Released = Vec<Arc<TileImage>>;

struct Entry {
    image: Arc<TileImage>,
    /// The source's generation the pixels are from ([`wsi_slide::TileSource::tile_generation`]).
    generation: u32,
    priority: Priority,
    tick: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub bytes: usize,
    pub budget: usize,
    pub entries: usize,
    pub evicted: u64,
}

pub struct TileCache {
    map: HashMap<TileKey, Entry>,
    bytes: usize,
    budget: usize,
    tick: u64,
    evicted: u64,
}

impl TileCache {
    pub fn new(budget: usize) -> Self {
        Self { map: HashMap::new(), bytes: 0, budget, tick: 0, evicted: 0 }
    }

    pub fn set_budget(&mut self, budget: usize, keep: &HashSet<TileKey>) -> Released {
        self.budget = budget;
        self.evict(keep)
    }

    /// The tile's pixels and their generation, whatever it is, marked as recently used.
    pub fn get(&mut self, key: &TileKey) -> Option<(Arc<TileImage>, u32)> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|e| {
            e.tick = tick;
            (e.image.clone(), e.generation)
        })
    }

    /// Whether the cache holds `key` at `generation` (so it needn't be read again).
    pub fn has(&self, key: &TileKey, generation: u32) -> bool {
        self.map.get(key).is_some_and(|e| e.generation == generation)
    }

    /// Adds (or replaces) a tile, then evicts down to the budget, sparing `keep`.
    pub fn insert(&mut self, key: TileKey, image: Arc<TileImage>, generation: u32, priority: Priority, keep: &HashSet<TileKey>) -> Released {
        self.tick += 1;
        let len = image.byte_len();
        let old = self.map.insert(key, Entry { image, generation, priority, tick: self.tick });
        if let Some(old) = &old {
            self.bytes -= old.image.byte_len();
        }
        self.bytes += len;
        let mut released = self.evict(keep);
        released.extend(old.map(|e| e.image));
        released
    }

    /// Drops every tile of `slide` (its tab closed).
    pub fn remove_slide(&mut self, slide: u64) -> Released {
        let released: Released = self.map.extract_if(|k, _| k.slide == slide).map(|(_, e)| e.image).collect();
        self.bytes -= released.iter().map(|i| i.byte_len()).sum::<usize>();
        released
    }

    fn evict(&mut self, keep: &HashSet<TileKey>) -> Released {
        let mut released = Vec::new();
        if self.bytes <= self.budget {
            return released;
        }
        // One sort of the candidates rather than a scan per victim: a budget drop can evict
        // thousands of tiles.
        let mut victims: Vec<(Priority, u64, TileKey)> = self.map.iter().filter(|(k, _)| !keep.contains(k)).map(|(k, e)| (e.priority, e.tick, *k)).collect();
        victims.sort_unstable();
        for (_, _, k) in victims {
            if self.bytes <= self.budget {
                break;
            }
            if let Some(e) = self.map.remove(&k) {
                self.bytes -= e.image.byte_len();
                self.evicted += 1;
                released.push(e.image);
            }
        }
        released
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats { bytes: self.bytes, budget: self.budget, entries: self.map.len(), evicted: self.evicted }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(slide: u64, col: u32) -> TileKey {
        TileKey { slide, coord: TileCoord::new(0, col, 0) }
    }

    fn img(bytes: usize) -> Arc<TileImage> {
        Arc::new(TileImage { width: (bytes / 4) as u32, height: 1, pixels: vec![0u8; bytes].into() })
    }

    #[test]
    fn evicts_least_recently_used_down_to_the_budget() {
        let none = HashSet::new();
        let mut c = TileCache::new(300);
        c.insert(key(1, 0), img(100), 0, Priority::Normal, &none);
        c.insert(key(1, 1), img(100), 0, Priority::Normal, &none);
        c.insert(key(1, 2), img(100), 0, Priority::Normal, &none);
        assert_eq!(c.stats().bytes, 300);
        // Touch 0: 1 is now the oldest.
        assert!(c.get(&key(1, 0)).is_some());
        let released = c.insert(key(1, 3), img(100), 0, Priority::Normal, &none);
        assert_eq!(released.len(), 1, "the evicted tile is the caller's to free");
        assert!(c.get(&key(1, 1)).is_none());
        assert!(c.get(&key(1, 0)).is_some());
        let s = c.stats();
        assert_eq!((s.bytes, s.entries, s.evicted), (300, 3, 1));
    }

    #[test]
    fn tiles_on_screen_are_never_evicted() {
        let mut c = TileCache::new(150);
        let keep: HashSet<TileKey> = [key(1, 0), key(1, 1)].into();
        c.insert(key(1, 0), img(100), 0, Priority::Normal, &keep);
        c.insert(key(1, 1), img(100), 0, Priority::Normal, &keep);
        // Over budget, but both are on screen.
        assert_eq!(c.stats().bytes, 200);
        c.insert(key(1, 2), img(100), 0, Priority::Normal, &keep);
        assert!(c.get(&key(1, 2)).is_none());
        assert_eq!(c.stats().bytes, 200);
    }

    #[test]
    fn overview_tiles_go_last() {
        let none = HashSet::new();
        let mut c = TileCache::new(200);
        c.insert(key(1, 0), img(100), 0, Priority::Overview, &none);
        c.insert(key(1, 1), img(100), 0, Priority::Normal, &none);
        c.insert(key(1, 2), img(100), 0, Priority::Normal, &none);
        assert!(c.get(&key(1, 0)).is_some(), "the oldest, but an overview tile");
        assert!(c.get(&key(1, 1)).is_none());
    }

    #[test]
    fn replacing_a_generation_counts_bytes_once() {
        let none = HashSet::new();
        let mut c = TileCache::new(1000);
        c.insert(key(1, 0), img(100), 0, Priority::Normal, &none);
        assert!(c.has(&key(1, 0), 0) && !c.has(&key(1, 0), 1));
        let released = c.insert(key(1, 0), img(100), 1, Priority::Normal, &none);
        assert_eq!(released.len(), 1, "the replaced tile is the caller's to free");
        assert_eq!(c.stats().bytes, 100);
        assert!(c.has(&key(1, 0), 1));
    }

    #[test]
    fn a_lower_budget_evicts_at_once_and_removing_a_slide_frees_its_tiles() {
        let none = HashSet::new();
        let mut c = TileCache::new(1000);
        for i in 0..5 {
            c.insert(key(1, i), img(100), 0, Priority::Normal, &none);
        }
        c.insert(key(2, 0), img(100), 0, Priority::Normal, &none);
        assert_eq!(c.set_budget(300, &none).len(), 3);
        assert_eq!(c.stats().bytes, 300);
        assert_eq!(c.remove_slide(1).len(), 2);
        assert_eq!(c.stats().bytes, 100);
        assert!(c.get(&key(2, 0)).is_some());
    }
}
