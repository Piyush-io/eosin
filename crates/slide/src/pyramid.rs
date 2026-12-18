//! The virtual pyramid every slide is viewed through: level `k` is the slide at downsample `2^k`,
//! cut into [`TILE`]-pixel tiles, down to the level that fits one tile.
//!
//! Vendors' own pyramids step by 4 (Aperio: 1, 4, 16, 64) or not at all (a single-level TIFF);
//! viewing through uniform 2x levels means a tile is never drawn below half its size, so the GPU's
//! bilinear filter never aliases and no screen ever needs more than about 4x its pixels decoded.

use serde::Serialize;

/// Tile side in pixels at every level.
pub const TILE: u32 = 512;

/// One tile of the virtual pyramid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct TileCoord {
    pub level: u8,
    pub col: u32,
    pub row: u32,
}

impl TileCoord {
    pub const fn new(level: u8, col: u32, row: u32) -> Self {
        Self { level, col, row }
    }
}

/// The geometry of a slide's virtual pyramid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Pyramid {
    /// Level 0 size in pixels.
    pub width: u64,
    pub height: u64,
    /// Number of levels: level `levels - 1` fits one tile.
    pub levels: u8,
}

impl Pyramid {
    pub fn new(width: u64, height: u64) -> Self {
        let mut levels = 1u8;
        let (mut w, mut h) = (width.max(1), height.max(1));
        while w > TILE as u64 || h > TILE as u64 {
            w = w.div_ceil(2);
            h = h.div_ceil(2);
            levels += 1;
        }
        Self { width, height, levels }
    }

    /// The downsample of level `k` relative to level 0.
    pub fn downsample(&self, level: u8) -> f64 {
        (1u64 << level) as f64
    }

    /// Level `k`'s size in pixels: level 0 halved `k` times, rounding up (each level is the one
    /// below box-filtered by 2, a partial edge pixel kept).
    pub fn level_size(&self, level: u8) -> (u64, u64) {
        let (mut w, mut h) = (self.width, self.height);
        for _ in 0..level {
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }
        (w, h)
    }

    /// Columns and rows of tiles at level `k`.
    pub fn tiles(&self, level: u8) -> (u32, u32) {
        let (w, h) = self.level_size(level);
        (w.div_ceil(TILE as u64) as u32, h.div_ceil(TILE as u64) as u32)
    }

    pub fn tile_count(&self, level: u8) -> u64 {
        let (c, r) = self.tiles(level);
        c as u64 * r as u64
    }

    /// A tile's rectangle in its level's pixels: `(x, y, w, h)`, `w` and `h` short at the right
    /// and bottom edges.
    pub fn tile_rect(&self, t: TileCoord) -> (u64, u64, u32, u32) {
        let (lw, lh) = self.level_size(t.level);
        let x = t.col as u64 * TILE as u64;
        let y = t.row as u64 * TILE as u64;
        let w = (lw.saturating_sub(x)).min(TILE as u64) as u32;
        let h = (lh.saturating_sub(y)).min(TILE as u64) as u32;
        (x, y, w, h)
    }

    pub fn contains(&self, t: TileCoord) -> bool {
        let (c, r) = self.tiles(t.level);
        t.level < self.levels && t.col < c && t.row < r
    }

    /// The coarsest level whose longer side is at most `max_side` pixels: the overview a
    /// thumbnail, the minimap and the always-drawn backdrop come from.
    pub fn level_fitting(&self, max_side: u64) -> u8 {
        (0..self.levels).find(|&k| {
            let (w, h) = self.level_size(k);
            w.max(h) <= max_side
        }).unwrap_or(self.levels - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_halve_until_one_tile() {
        let p = Pyramid::new(104_000, 89_000);
        assert_eq!(p.level_size(0), (104_000, 89_000));
        assert_eq!(p.level_size(1), (52_000, 44_500));
        assert_eq!(p.level_size(3), (13_000, 11_125));
        let top = p.levels - 1;
        let (w, h) = p.level_size(top);
        assert!(w <= TILE as u64 && h <= TILE as u64);
        let (w, h) = p.level_size(top - 1);
        assert!(w > TILE as u64 || h > TILE as u64);
        assert_eq!(p.tiles(top), (1, 1));
    }

    #[test]
    fn odd_sizes_round_up() {
        let p = Pyramid::new(1025, 3);
        assert_eq!(p.level_size(1), (513, 2));
        assert_eq!(p.level_size(2), (257, 1));
        assert_eq!(p.levels, 3);
    }

    #[test]
    fn edge_tiles_are_short() {
        let p = Pyramid::new(1300, 700);
        assert_eq!(p.tiles(0), (3, 2));
        assert_eq!(p.tile_rect(TileCoord::new(0, 2, 1)), (1024, 512, 276, 188));
        assert_eq!(p.tile_rect(TileCoord::new(0, 0, 0)), (0, 0, 512, 512));
        assert!(!p.contains(TileCoord::new(0, 3, 0)));
    }

    #[test]
    fn overview_level_fits_its_bound() {
        let p = Pyramid::new(100_000, 50_000);
        let k = p.level_fitting(2048);
        let (w, h) = p.level_size(k);
        assert!(w.max(h) <= 2048);
        let (w, h) = p.level_size(k - 1);
        assert!(w.max(h) > 2048);
    }

    #[test]
    fn a_one_pixel_slide_has_one_level() {
        let p = Pyramid::new(1, 1);
        assert_eq!(p.levels, 1);
        assert_eq!(p.tiles(0), (1, 1));
    }
}
