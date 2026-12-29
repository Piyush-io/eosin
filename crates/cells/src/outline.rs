//! A nucleus's outline as a polygon, from the pixels labelled as its own.

use crate::stain::Plane;

/// How far the polygon may run from the pixels' own edge, in pixels.
const TOLERANCE: f32 = 0.5;

/// How far down from a nucleus's dark middle to its pale rim the edge is drawn, as a share.
const EDGE: f32 = 0.6;

/// A nucleus fills at least this share of the smallest notchless shape around it, and is at most
/// this many times as long as it is wide. Folds and threads of tissue are neither.
const FILLS: f32 = 0.7;
const LONG: f32 = 3.0;

/// The outline of one nucleus.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// A polygon without notches, in the image's pixels.
    pub points: Vec<[f32; 2]>,
    /// Whether the shape is one a nucleus has. The count takes in every shape; a list of
    /// outlines for someone to keep is better without the others.
    pub rounded: bool,
}

impl Outline {
    fn new(traced: &[[f32; 2]]) -> Self {
        let points = hull(traced);
        let (width, length) = spans(&points);
        Outline { rounded: area(traced) >= FILLS * area(&points) && length <= LONG * width, points }
    }
}

/// Draws each nucleus's outline: `labels` as [`crate::nuclei::find`] gives them, `density` a little
/// smoothed. A label reaches out into the pale rim around its nucleus, which is right for telling
/// neighbours apart but too wide for an edge, so each is first cut back to its own dark part.
/// One for each of the `n` labels, in the plane's pixels.
pub fn outlines(labels: &[u32], density: &Plane, n: usize) -> Vec<Outline> {
    let w = density.w;
    let mut pixels = vec![Vec::new(); n];
    for (i, &l) in labels.iter().enumerate().filter(|(_, l)| **l > 0) {
        pixels[l as usize - 1].push(i);
    }
    let mut tight = vec![0u32; labels.len()];
    let polygon = |(own, pixels): (usize, Vec<usize>)| {
        let mut values: Vec<f32> = pixels.iter().map(|&i| density.v[i]).collect();
        values.sort_unstable_by(f32::total_cmp);
        let at = |q: f32| values[((values.len() - 1) as f32 * q) as usize];
        let edge = at(0.9) - (at(0.9) - at(0.05)) * EDGE;
        let label = own as u32 + 1;
        let dark = |i: usize| labels[i] == label && density.v[i] >= edge;
        // The largest dark patch; `tight` holds each patch's pixels as they are reached.
        let (mut best, mut stack) = (Vec::new(), Vec::new());
        for &start in pixels.iter().filter(|&&i| dark(i)) {
            if tight[start] != 0 {
                continue;
            }
            let mut patch = Vec::new();
            tight[start] = label;
            stack.push(start);
            while let Some(i) = stack.pop() {
                patch.push(i);
                let (x, y) = (i % w, i / w);
                for ny in y.saturating_sub(1)..=(y + 1).min(density.h - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let j = ny * w + nx;
                        if tight[j] == 0 && dark(j) {
                            tight[j] = label;
                            stack.push(j);
                        }
                    }
                }
            }
            if patch.len() > best.len() {
                best = patch;
            }
        }
        // Patches never touch, so walking round one never strays onto another.
        Outline::new(&best.iter().min().map(|&start| trace(&tight, w, start)).unwrap_or_default())
    };
    pixels.into_iter().enumerate().map(polygon).collect()
}

/// Walks round the outside of the label of pixel `start`, which must be its first in reading
/// order, and gives the outline as a polygon in the plane's pixels. The label's pixels may touch
/// by a corner. Holes are ignored.
fn trace(labels: &[u32], w: usize, start: usize) -> Vec<[f32; 2]> {
    let label = labels[start];
    let h = labels.len() / w;
    let own = |x: i32, y: i32| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && labels[y as usize * w + x as usize] == label;
    // Along the pixels' edges, the label always on the right: from the corner `at`, heading `to`.
    let first = ([(start % w) as i32, (start / w) as i32], [1, 0]);
    let (mut at, mut to) = first;
    let mut points = Vec::new();
    loop {
        // Each edge gives its middle, which cuts the corners of the pixel stairs.
        points.push([at[0] as f32 + to[0] as f32 * 0.5, at[1] as f32 + to[1] as f32 * 0.5]);
        at = [at[0] + to[0], at[1] + to[1]];
        let right = [-to[1], to[0]];
        // The pixels ahead, on either side of the way on.
        let ahead = |side: [i32; 2]| own(at[0] + (to[0] + side[0] - 1) / 2, at[1] + (to[1] + side[1] - 1) / 2);
        if ahead([-right[0], -right[1]]) {
            to = [-right[0], -right[1]];
        } else if !ahead(right) {
            to = right;
        }
        if (at, to) == first {
            return simplify(&points);
        }
    }
}

fn area(p: &[[f32; 2]]) -> f32 {
    p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f32>().abs() / 2.0
}

/// The smallest shape without notches that holds the points (Andrew's monotone chain).
fn hull(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut sorted = points.to_vec();
    sorted.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |points: &mut dyn Iterator<Item = &[f32; 2]>| {
        let mut side: Vec<[f32; 2]> = Vec::new();
        for &p in points {
            while let [.., a, b] = side[..]
                && (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) <= 0.0
            {
                side.pop();
            }
            side.push(p);
        }
        side.pop(); // The other side starts with it.
        side
    };
    let mut around = half(&mut sorted.iter());
    around.extend(half(&mut sorted.iter().rev()));
    around
}

/// How wide a notchless shape is where it is narrowest, and how long across that.
fn spans(hull: &[[f32; 2]]) -> (f32, f32) {
    let across = |d: [f32; 2]| {
        let (low, high) = hull.iter().map(|p| p[0] * d[0] + p[1] * d[1]).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        high - low
    };
    let sides = hull.iter().zip(hull.iter().cycle().skip(1)).map(|(a, b)| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = dx.hypot(dy).max(f32::EPSILON);
        [dx / length, dy / length]
    });
    sides.map(|d| (across([-d[1], d[0]]), across(d))).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, 0.0))
}

/// Fewer points for the same shape (Douglas and Peucker), for a closed line.
fn simplify(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let apart = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let far = (0..points.len()).max_by(|&a, &b| apart(points[0], points[a]).total_cmp(&apart(points[0], points[b]))).unwrap_or(0);
    let mut keep = vec![false; points.len() + 1];
    keep[0] = true;
    keep[far] = true;
    let closed: Vec<_> = points.iter().chain(points.first()).copied().collect();
    let mut spans = vec![(0, far), (far, points.len())];
    while let Some((a, b)) = spans.pop() {
        let (p, q) = (closed[a], closed[b]);
        let length = apart(p, q).max(f32::EPSILON);
        let off = |c: [f32; 2]| ((q[0] - p[0]) * (c[1] - p[1]) - (q[1] - p[1]) * (c[0] - p[0])).abs() / length;
        let Some(i) = (a + 1..b).max_by(|&i, &j| off(closed[i]).total_cmp(&off(closed[j]))) else { continue };
        if off(closed[i]) > TOLERANCE {
            keep[i] = true;
            spans.extend([(a, i), (i, b)]);
        }
    }
    points.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disc_is_a_short_polygon_of_its_own_size() {
        let (w, r) = (40, 9.0f32);
        let labels: Vec<u32> = (0..w * w).map(|i| ((i % w) as f32 - 19.5).hypot((i / w) as f32 - 19.5) <= r).map(|inside| if inside { 7 } else { 0 }).collect();
        let pixels = labels.iter().filter(|l| **l == 7).count() as f32;
        let p = trace(&labels, w, labels.iter().position(|l| *l == 7).unwrap());
        assert!((8..=24).contains(&p.len()), "{} points", p.len());
        assert!((area(&p) - pixels).abs() / pixels < 0.05, "{} of {pixels}", area(&p));
    }

    #[test]
    fn a_nucleus_is_rounded_and_a_thread_is_not() {
        let ring = |rx: f32, ry: f32| (0..24).map(|i| i as f32 * std::f32::consts::TAU / 24.0).map(|a| [rx * a.cos(), ry * a.sin()]).collect::<Vec<_>>();
        assert!(Outline::new(&ring(8.0, 6.0)).rounded);
        assert!(!Outline::new(&ring(30.0, 4.0)).rounded, "a thread");
        let corner = [[0.0, 0.0], [20.0, 0.0], [20.0, 3.0], [3.0, 3.0], [3.0, 20.0], [0.0, 20.0]];
        let o = Outline::new(&corner);
        assert!(!o.rounded, "a corner of tissue");
        assert!(!o.points.contains(&[3.0, 3.0]), "the notch is gone: {:?}", o.points);
    }

    #[test]
    fn follows_a_label_that_touches_itself_by_a_corner_and_the_images_edge() {
        // Two blocks of 4 x 4 that meet at one corner, the first in the image's own corner.
        let labels: Vec<u32> = (0..64).map(|i| (i % 8 < 4) == (i / 8 < 4)).map(u32::from).collect();
        let p = trace(&labels, 8, 0);
        assert!(p.iter().any(|c| c[0] > 7.0 && c[1] > 7.0), "reaches the second block: {p:?}");
    }
}
