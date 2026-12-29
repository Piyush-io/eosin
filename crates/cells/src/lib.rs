//! Counts cells in a stained region: how many nuclei, and on a DAB slide (Ki-67 and other
//! nuclear markers) how many are positive. For research use only.
//!
//! A classical method, no trained model: split the dyes ([`stain`]), find the nuclei
//! ([`nuclei`]), and call one positive by its mean DAB. `examples/ki67.rs` checks the counts
//! against labelled images.

mod nuclei;
mod outline;
mod stain;

pub use outline::Outline;
pub use stain::{Stain, guess};

use wsi_image::RgbaImage;

/// The pixel size regions are counted at, in microns (20x).
pub const UM_PER_PX: f64 = 0.5;
/// How far past a region its image should reach, in microns, so a nucleus on the region's edge
/// is seen whole. More than the largest nucleus is across.
pub const MARGIN_UM: f64 = 30.0;

/// What a nucleus looks like, in microns and optical density. The defaults are tuned on the
/// training images of the DeepLIIF breast Ki-67 set;
/// [`Settings::of`] has the H&E's.
#[derive(Clone, Debug)]
pub struct Settings {
    pub sigma_um: f64,
    pub full: f32,
    pub density: f32,
    pub response: f32,
    pub dip: f32,
    pub min_area_um2: f64,
    pub max_area_um2: f64,
    /// The least mean hematoxylin density of a nucleus that isn't positive: brown background
    /// has texture of a nucleus's size, but it isn't blue.
    pub blue: f32,
    /// Mean DAB density from which a nucleus is positive.
    pub positive: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { sigma_um: 1.2, full: 0.6, density: 0.1, response: 0.01, dip: 0.2, min_area_um2: 10.0, max_area_um2: 400.0, blue: 0.06, positive: 0.4 }
    }
}

impl Settings {
    /// The settings for a stain. H&E has more texture between its nuclei, so there a nucleus must
    /// stand out more (tuned on half the patients of the Curie TNBC and brain set, Zenodo 3552674).
    pub fn of(stain: Stain) -> Self {
        match stain {
            Stain::Dab => Settings::default(),
            Stain::He => Settings { response: 0.03, ..Settings::default() },
        }
    }
}

/// A counted nucleus: its centre in the image's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub center: [f32; 2],
    pub positive: bool,
}

/// What a region holds.
#[derive(Clone, Debug)]
pub struct Count {
    pub stain: Stain,
    pub cells: Vec<Cell>,
    /// Pixels on a counted nucleus's outline, as `(pixel index, positive)`.
    pub outlines: Vec<(u32, bool)>,
    /// Each cell's outline, in the order of `cells`.
    pub shapes: Vec<Outline>,
}

impl Count {
    pub fn total(&self) -> usize {
        self.cells.len()
    }

    pub fn positive(&self) -> usize {
        self.cells.iter().filter(|c| c.positive).count()
    }

    /// The share of nuclei that are positive, in percent; none on H&E or with no nucleus.
    pub fn positive_percent(&self) -> Option<f64> {
        (self.stain == Stain::Dab && !self.cells.is_empty()).then(|| self.positive() as f64 * 100.0 / self.total() as f64)
    }
}

/// The part of an image to count, `[x0, y0, x1, y1]` in its pixels.
pub type Area = [u32; 4];

/// The smoothing under a nucleus's edge, in pixels: enough to lose the grain of its texture.
const EDGE_SIGMA_PX: f32 = 1.0;

/// Side of the blocks an area is counted in, each on a thread.
const BLOCK: u32 = 1024;

/// Counts the nuclei whose centre lies in `area` of `img`, which is at [`UM_PER_PX`] and reaches
/// [`MARGIN_UM`] past the area where the slide does.
pub fn count(img: &RgbaImage, area: Area, stain: Stain, settings: &Settings) -> Count {
    let [x0, y0, x1, y1] = [area[0], area[1], area[2].min(img.width), area[3].min(img.height)];
    let blocks: Vec<Area> = (y0..y1).step_by(BLOCK as usize).flat_map(|y| (x0..x1).step_by(BLOCK as usize).map(move |x| [x, y, (x + BLOCK).min(x1), (y + BLOCK).min(y1)])).collect();
    let mut all = Count { stain, cells: Vec::new(), outlines: Vec::new(), shapes: Vec::new() };
    for part in each(&blocks, |block| count_block(img, *block, stain, settings)) {
        all.cells.extend(part.cells);
        all.outlines.extend(part.outlines);
        all.shapes.extend(part.shapes);
    }
    all
}

/// `f` of each item, in their order, on this machine's threads.
#[cfg(not(target_arch = "wasm32"))]
fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1).min(items.len());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((i, item)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, items.get(i)?))) {
                    let r = f(item);
                    done.lock().unwrap_or_else(|e| e.into_inner()).push((i, r));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// `f` of each item, in their order. WebAssembly has no threads to start.
#[cfg(target_arch = "wasm32")]
fn each<T, R>(items: &[T], f: impl Fn(&T) -> R) -> Vec<R> {
    items.iter().map(f).collect()
}

/// Counts one block, seen with a margin so that each nucleus is whole in the block its centre
/// is in, and counted only there.
fn count_block(img: &RgbaImage, block: Area, stain: Stain, settings: &Settings) -> Count {
    let margin = (MARGIN_UM / UM_PER_PX) as u32;
    let (ox, oy) = (block[0].saturating_sub(margin), block[1].saturating_sub(margin));
    let seen = img.crop(ox, oy, block[2] + margin - ox, block[3] + margin - oy);
    let (w, h) = (seen.width as usize, seen.height as usize);
    let densities = stain::split(&seen, stain);
    let px_area = (UM_PER_PX * UM_PER_PX) as f32;
    let shape = nuclei::Shape {
        sigma: (settings.sigma_um / UM_PER_PX) as f32,
        full: settings.full,
        density: settings.density,
        response: settings.response,
        dip: settings.dip,
        area: settings.min_area_um2 as f32 / px_area..=settings.max_area_um2 as f32 / px_area,
    };
    let found = nuclei::find(&densities.nuclei, &shape);

    let mut marker = vec![0f32; found.nuclei.len()];
    for (&l, &m) in found.labels.iter().zip(&densities.marker.v).filter(|(l, _)| **l > 0) {
        marker[l as usize - 1] += m;
    }
    // Each nucleus's cell, for the ones counted here.
    let cells: Vec<Option<Cell>> = found
        .nuclei
        .iter()
        .zip(&marker)
        .map(|(n, m)| {
            let center = [n.center[0] + ox as f32, n.center[1] + oy as f32];
            let inside = |v: f32, from: u32, to: u32| v >= from as f32 && v < to as f32;
            let mine = inside(center[0], block[0], block[2]) && inside(center[1], block[1], block[3]);
            let marked = m / n.area as f32;
            let positive = stain == Stain::Dab && marked >= settings.positive;
            (mine && (positive || n.density - marked >= settings.blue)).then_some(Cell { center, positive })
        })
        .collect();

    let mut outlines = Vec::new();
    for (i, &l) in found.labels.iter().enumerate().filter(|(_, l)| **l > 0) {
        let Some(cell) = cells[l as usize - 1] else { continue };
        let (x, y) = (i % w, i / w);
        let other = |x: usize, y: usize| found.labels[y * w + x] != l;
        let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h || other(x - 1, y) || other(x + 1, y) || other(x, y - 1) || other(x, y + 1);
        if edge {
            outlines.push(((y as u32 + oy) * img.width + x as u32 + ox, cell.positive));
        }
    }
    let soft = nuclei::blur(&densities.nuclei, EDGE_SIGMA_PX);
    let shapes = outline::outlines(&found.labels, &soft, cells.len()).into_iter().zip(&cells).filter(|(_, c)| c.is_some());
    let shapes = shapes.map(|(o, _)| Outline { points: o.points.iter().map(|p| [p[0] + ox as f32, p[1] + oy as f32]).collect(), ..o }).collect();
    Count { stain, cells: cells.into_iter().flatten().collect(), outlines, shapes }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLUE: [u8; 4] = [90, 90, 170, 255];
    const BROWN: [u8; 4] = [120, 70, 40, 255];

    fn field(w: u32, h: u32, nuclei: &[([f32; 2], [u8; 4])]) -> RgbaImage {
        let mut img = RgbaImage::filled(w, h, [240, 240, 245, 255]);
        for (i, px) in img.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
            if let Some((_, c)) = nuclei.iter().find(|(c, _)| (x - c[0]).hypot(y - c[1]) <= 7.0) {
                *px = *c;
            }
        }
        img
    }

    #[test]
    fn counts_blue_and_brown() {
        let img = field(200, 200, &[([50.0, 50.0], BLUE), ([100.0, 60.0], BROWN), ([150.0, 150.0], BLUE), ([60.0, 140.0], BLUE)]);
        let c = count(&img, [0, 0, 200, 200], Stain::Dab, &Settings::default());
        assert_eq!((c.total(), c.positive()), (4, 1));
        assert_eq!(c.positive_percent(), Some(25.0));
        assert!(!c.outlines.is_empty());
        assert_eq!(c.shapes.len(), c.cells.len());
        for (cell, p) in c.cells.iter().zip(&c.shapes) {
            assert!(p.rounded && p.points.iter().all(|p| (p[0] - cell.center[0]).hypot(p[1] - cell.center[1]) < 12.0), "each cell has its own outline");
        }
    }

    #[test]
    fn he_has_a_count_and_no_percent() {
        let img = field(200, 200, &[([50.0, 50.0], BLUE)]);
        let c = count(&img, [0, 0, 200, 200], Stain::He, &Settings::of(Stain::He));
        assert_eq!((c.total(), c.positive_percent()), (1, None));
        let none = count(&field(100, 100, &[]), [0, 0, 100, 100], Stain::Dab, &Settings::default());
        assert_eq!((none.total(), none.positive_percent()), (0, None), "no share of nothing");
    }

    #[test]
    fn a_nucleus_counts_once_across_blocks_and_only_by_its_centre() {
        // One on the seam of two blocks, one just outside the area, one just inside.
        let img = field(1300, 200, &[([1026.0, 100.0], BLUE), ([97.0, 100.0], BLUE), ([104.0, 40.0], BLUE)]);
        let c = count(&img, [100, 0, 1300, 200], Stain::Dab, &Settings::default());
        // Blocks start at 100, so also check a seam at 1124.
        assert_eq!(c.total(), 2);
        let seam = field(1300, 200, &[([1124.0, 100.0], BLUE)]);
        assert_eq!(count(&seam, [100, 0, 1300, 200], Stain::Dab, &Settings::default()).total(), 1);
    }
}
