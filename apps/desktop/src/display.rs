//! The tiles on screen as Rune images, with each slide's display adjustment (brightness,
//! contrast, gamma, saturation) applied. Rune's colour filters skip raster images, so an adjusted
//! tile is a copy made here; an unadjusted one shares the decoded cache's pixels. A texture is
//! kept from frame to frame while its tile and adjustment stay the same, and the copies a change
//! needs are made across the cores at once.

use rune::Pixels;
use std::collections::HashMap;
use std::sync::Arc;
use wsi_render::{Adjust, TileImage, TileKey};

/// A tile's texture, and what it was made from (the decoded image's address and the adjustment).
pub struct Texture {
    image: usize,
    adjust: Adjust,
    pub pixels: Pixels,
}

/// One tile to show: its key, its decoded image, and its slide's adjustment.
pub struct Want<'a> {
    pub key: TileKey,
    pub image: &'a Arc<TileImage>,
    pub adjust: Adjust,
}

/// The textures for `wants`, reusing those in `old` that still match (the rest of `old` goes),
/// and whether any is new: the view shows new images only when rebuilt.
pub fn textures(old: &mut HashMap<TileKey, Texture>, wants: &[Want]) -> (HashMap<TileKey, Texture>, bool) {
    let mut out = HashMap::with_capacity(wants.len());
    let mut copies: Vec<&Want> = Vec::new();
    let mut fresh = false;
    for w in wants {
        let image = Arc::as_ptr(w.image) as usize;
        match old.remove(&w.key) {
            Some(t) if t.image == image && t.adjust == w.adjust => {
                out.insert(w.key, t);
            }
            _ if w.adjust.is_none() => {
                let pixels = Pixels::from_shared(w.image.width, w.image.height, w.image.pixels.clone());
                out.insert(w.key, Texture { image, adjust: w.adjust, pixels });
                fresh = true;
            }
            _ => copies.push(w),
        }
    }
    fresh |= !copies.is_empty();
    for (w, data) in copies.iter().zip(adjusted(&copies)) {
        let pixels = Pixels::from_shared(w.image.width, w.image.height, Arc::from(data));
        out.insert(w.key, Texture { image: Arc::as_ptr(w.image) as usize, adjust: w.adjust, pixels });
    }
    (out, fresh)
}

/// The adjusted pixels of each of `wants`, in order, made on as many threads as help.
fn adjusted(wants: &[&Want]) -> Vec<Vec<u8>> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(wants.len());
    if threads <= 1 {
        return wants.iter().map(|w| w.adjust.applied(&w.image.pixels)).collect();
    }
    let per = wants.len().div_ceil(threads);
    std::thread::scope(|scope| {
        let parts: Vec<_> = wants.chunks(per).map(|chunk| scope.spawn(move || chunk.iter().map(|w| w.adjust.applied(&w.image.pixels)).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|h| h.join().expect("an adjust thread")).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wsi_slide::TileCoord;

    fn tile(v: u8) -> Arc<TileImage> {
        Arc::new(TileImage { width: 2, height: 1, pixels: Arc::from(vec![v, v, v, 255, v, v, v, 255]) })
    }

    fn key(col: u32) -> TileKey {
        TileKey { slide: 1, coord: TileCoord { level: 0, col, row: 0 } }
    }

    #[test]
    fn keeps_matching_textures_and_remakes_changed_ones() {
        let imgs: Vec<_> = (0..6).map(|i| tile(i * 10)).collect();
        let none: Vec<Want> = imgs.iter().enumerate().map(|(i, image)| Want { key: key(i as u32), image, adjust: Adjust::NONE }).collect();
        let mut old = HashMap::new();
        let (first, fresh) = textures(&mut old, &none);
        assert!(fresh);
        assert_eq!(first.len(), 6);
        let mut old = first;
        // The same again: nothing new.
        let (same, fresh) = textures(&mut old, &none);
        assert!(!fresh);
        let mut old = same;
        let darker = Adjust { brightness: -0.1, ..Adjust::NONE };
        let wants: Vec<Want> = imgs.iter().enumerate().map(|(i, image)| Want { key: key(i as u32), image, adjust: if i < 3 { Adjust::NONE } else { darker } }).collect();
        let (second, fresh) = textures(&mut old, &wants);
        assert!(fresh);
        assert!(old.is_empty());
        assert_eq!(second.len(), 6);
        for (i, w) in wants.iter().enumerate() {
            let t = &second[&w.key];
            assert_eq!(t.adjust, w.adjust, "tile {i}");
        }
    }
}
