//! Finds nuclei in a plane of stain density: blobs about a nucleus across, touching ones split.
//!
//! The plane is smoothed to a nucleus's scale and its Laplacian taken, which is high inside a
//! blob, below zero between blobs, and blind to an even background. Pixels are then taken
//! highest first: one that touches no nucleus starts one, one that touches a nucleus joins it,
//! and two nuclei that meet with hardly a dip between them are the same one (a watershed that
//! merges shallow basins).

use crate::stain::Plane;

/// The second scale nuclei are looked for at, over the first: the small one parts neighbours,
/// the large one holds a big nucleus together.
const WIDE: f32 = 2.0;

/// What counts as a nucleus, in pixels of the plane.
pub struct Shape {
    /// The smoothing's sigma: about half the radius of the smallest nucleus to find.
    pub sigma: f32,
    /// The density at which a nucleus is as good as solid. Above it more dye adds little, so a
    /// dark nucleus isn't split by its own texture and a pale one beside it isn't drowned.
    pub full: f32,
    /// The least density, and the least blob response at the peak.
    pub density: f32,
    pub response: f32,
    /// Two peaks are one nucleus when the dip between them is under this share of the lower.
    pub dip: f32,
    /// The areas a nucleus may have.
    pub area: std::ops::RangeInclusive<f32>,
}

/// One nucleus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nucleus {
    /// The centre of its pixels.
    pub center: [f32; 2],
    pub area: u32,
    /// Its mean density.
    pub density: f32,
}

/// The nuclei, and for each pixel the nucleus it is in (its index + 1; 0 is none).
pub struct Found {
    pub nuclei: Vec<Nucleus>,
    pub labels: Vec<u32>,
}

pub fn find(plane: &Plane, shape: &Shape) -> Found {
    let (w, h) = (plane.w, plane.h);
    let even = Plane { w, h, v: plane.v.iter().map(|v| shape.full * (1.0 - (-v / shape.full).exp())).collect() };
    let smooth = blur(&even, shape.sigma);
    let mut blob = blobness(&smooth, shape.sigma);
    // Blurs add up as squares, so the second is made from the first.
    let wide = shape.sigma * WIDE;
    let wider = blur(&smooth, (wide * wide - shape.sigma * shape.sigma).sqrt());
    for (b, w) in blob.iter_mut().zip(blobness(&wider, wide)) {
        *b = (*b + w) * 0.5;
    }
    let mut order: Vec<u32> = (0..(w * h) as u32).filter(|&i| blob[i as usize] > 0.0 && smooth.v[i as usize] >= shape.density).collect();
    // Ties go by place, so the same pixels always give the same count.
    order.sort_unstable_by(|&a, &b| blob[b as usize].total_cmp(&blob[a as usize]).then(a.cmp(&b)));

    let mut basins = Basins::default();
    let mut labels = vec![0u32; w * h];
    for &i in &order {
        let i = i as usize;
        let (x, y, level) = (i % w, i / w, blob[i]);
        let mut mine = 0;
        for dy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for dx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let l = labels[dy * w + dx];
                if l == 0 {
                    continue;
                }
                let l = basins.root(l);
                mine = if mine == 0 { l } else { basins.meet(mine, l, level, shape.dip) };
            }
        }
        labels[i] = if mine == 0 { basins.start(level) } else { mine };
    }
    settle(&mut labels, &mut basins, plane, shape)
}

/// Gathers each basin's pixels, drops the ones that aren't nuclei, and numbers the rest.
fn settle(labels: &mut [u32], basins: &mut Basins, plane: &Plane, shape: &Shape) -> Found {
    let n = basins.parent.len();
    let w = plane.w;
    let (mut area, mut sum) = (vec![0u32; n], vec![[0f64; 3]; n]);
    for (i, l) in labels.iter_mut().enumerate().filter(|(_, l)| **l > 0) {
        *l = basins.root(*l);
        let b = *l as usize - 1;
        area[b] += 1;
        sum[b][0] += (i % w) as f64 + 0.5;
        sum[b][1] += (i / w) as f64 + 0.5;
        sum[b][2] += plane.v[i] as f64;
    }
    let mut nuclei = Vec::new();
    let mut renumber = vec![0u32; n];
    for b in 0..n {
        if area[b] > 0 && basins.peak[b] >= shape.response && shape.area.contains(&(area[b] as f32)) {
            let k = area[b] as f64;
            nuclei.push(Nucleus { center: [(sum[b][0] / k) as f32, (sum[b][1] / k) as f32], area: area[b], density: (sum[b][2] / k) as f32 });
            renumber[b] = nuclei.len() as u32;
        }
    }
    for l in labels.iter_mut().filter(|l| **l > 0) {
        *l = renumber[*l as usize - 1];
    }
    Found { nuclei, labels: labels.to_vec() }
}

/// The nuclei being grown: who each merged into, and each one's highest response.
#[derive(Default)]
struct Basins {
    parent: Vec<u32>,
    peak: Vec<f32>,
}

impl Basins {
    fn start(&mut self, peak: f32) -> u32 {
        self.peak.push(peak);
        self.parent.push(self.peak.len() as u32);
        self.peak.len() as u32
    }

    fn root(&mut self, mut l: u32) -> u32 {
        while self.parent[l as usize - 1] != l {
            let up = self.parent[l as usize - 1];
            self.parent[l as usize - 1] = self.parent[up as usize - 1];
            l = up;
        }
        l
    }

    /// Basins `a` and `b` touch at `level`: one nucleus if the dip there is slight. The basin
    /// the pixel goes to (the higher).
    fn meet(&mut self, a: u32, b: u32, level: f32, dip: f32) -> u32 {
        if a == b {
            return a;
        }
        let (pa, pb) = (self.peak[a as usize - 1], self.peak[b as usize - 1]);
        let (high, low, low_peak) = if pa >= pb { (a, b, pb) } else { (b, a, pa) };
        if low_peak - level < dip * low_peak {
            self.parent[low as usize - 1] = high;
        }
        high
    }
}

/// A Gaussian blur, edges repeated.
pub fn blur(p: &Plane, sigma: f32) -> Plane {
    let r = (sigma * 3.0).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=2 * r).map(|i| (-((i as f32 - r as f32) / sigma).powi(2) * 0.5).exp()).collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    let (w, h) = (p.w, p.h);
    let mut across = vec![0f32; w * h];
    let mut padded = vec![0f32; w + 2 * r];
    for (row, out) in p.v.chunks_exact(w).zip(across.chunks_exact_mut(w)) {
        padded[..r].fill(row[0]);
        padded[r..r + w].copy_from_slice(row);
        padded[r + w..].fill(row[w - 1]);
        for (o, win) in out.iter_mut().zip(padded.windows(2 * r + 1)) {
            *o = win.iter().zip(&kernel).map(|(a, k)| a * k).sum();
        }
    }
    // Down: whole rows at a time, which stays in the cache.
    let mut v = vec![0f32; w * h];
    for (y, out) in v.chunks_exact_mut(w).enumerate() {
        for (i, k) in kernel.iter().enumerate() {
            let from = (y + i).saturating_sub(r).min(h - 1);
            for (o, a) in out.iter_mut().zip(&across[from * w..(from + 1) * w]) {
                *o += a * k;
            }
        }
    }
    Plane { w, h, v }
}

/// How much each place stands out as a blob of this scale: the smoothed plane's Laplacian,
/// negated and scaled so the figure doesn't depend on `sigma`.
fn blobness(p: &Plane, sigma: f32) -> Vec<f32> {
    let (w, h) = (p.w, p.h);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (up, down) = (y.saturating_sub(1) * w, (y + 1).min(h - 1) * w);
        for x in 0..w {
            let c = p.v[y * w + x];
            let around = p.v[up + x] + p.v[down + x] + p.v[y * w + x.saturating_sub(1)] + p.v[y * w + (x + 1).min(w - 1)];
            out.push((4.0 * c - around) * sigma * sigma);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Shape = Shape { sigma: 3.0, full: 0.5, density: 0.1, response: 0.05, dip: 0.1, area: 40.0..=1600.0 };

    /// Round nuclei of density 0.6 on an even background.
    fn plane(w: usize, h: usize, background: f32, at: &[([f32; 2], f32)]) -> Plane {
        let v = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                let inside = at.iter().any(|(c, r)| (x - c[0]).hypot(y - c[1]) <= *r);
                background + if inside { 0.6 } else { 0.0 }
            })
            .collect();
        Plane { w, h, v }
    }

    #[test]
    fn finds_each_nucleus_where_it_is() {
        let found = find(&plane(100, 80, 0.0, &[([25.0, 30.0], 7.0), ([70.0, 50.0], 8.0)]), &SHAPE);
        assert_eq!(found.nuclei.len(), 2);
        let c = found.nuclei[0].center;
        assert!((c[0] - 25.0).abs() < 0.5 && (c[1] - 30.0).abs() < 0.5, "{c:?}");
        assert_eq!(found.labels[30 * 100 + 25], 1);
        assert_eq!(found.labels[0], 0);
    }

    #[test]
    fn splits_two_that_touch() {
        let found = find(&plane(100, 60, 0.0, &[([40.0, 30.0], 8.0), ([55.0, 30.0], 8.0)]), &SHAPE);
        assert_eq!(found.nuclei.len(), 2);
    }

    #[test]
    fn an_even_background_and_specks_are_not_nuclei() {
        assert!(find(&plane(60, 60, 0.5, &[]), &SHAPE).nuclei.is_empty());
        assert!(find(&plane(60, 60, 0.0, &[([30.0, 30.0], 1.0)]), &SHAPE).nuclei.is_empty());
        assert_eq!(find(&plane(60, 60, 0.3, &[([30.0, 30.0], 7.0)]), &SHAPE).nuclei.len(), 1, "a stained background hides none");
    }
}
