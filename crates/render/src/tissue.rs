//! Where the tissue is on a slide, from its thumbnail, and how linked panes line up by it.
//!
//! Scanners place the scanned area differently (a Motic and an Aperio scan of serial sections put
//! the tissue at different level-0 offsets), so linked panes that keep the same slide position
//! can show glass in one and tissue in the other. Linked panes are lined up by the tissue
//! instead: each pane looks at the same place relative to its own tissue's bounding box.

/// A pixel is tissue when it is coloured (stain) and not near white (glass). Grey and black
/// (slide edges, shadows, the label's ink) are left out by the colour test.
const MIN_CHROMA: u8 = 18;
const MAX_BRIGHT: u8 = 235;
/// The share of tissue pixels cut from each side before the box is taken: dust and specks far
/// from the section don't stretch it.
const TRIM: f64 = 0.005;
/// Fewer tissue pixels than this share of the image: no tissue found.
const MIN_SHARE: f64 = 0.001;

/// The tissue's bounding box in an RGBA thumbnail `width` x `height`, as fractions of the image
/// (`[x0, y0, x1, y1]`); none when it holds (almost) no tissue.
pub fn tissue_box(rgba: &[u8], width: u32, height: u32) -> Option<[f64; 4]> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut cols = vec![0u32; w];
    let mut rows = vec![0u32; h];
    let mut total = 0u64;
    for (row, line) in rows.iter_mut().zip(rgba.chunks_exact(w * 4)) {
        for (col, &[r, g, b, a]) in cols.iter_mut().zip(line.as_chunks::<4>().0) {
            if a > 0 && stained(r, g, b) {
                *col += 1;
                *row += 1;
                total += 1;
            }
        }
    }
    if (total as f64) < MIN_SHARE * (w * h) as f64 {
        return None;
    }
    let (x0, x1) = trimmed_span(&cols, total);
    let (y0, y1) = trimmed_span(&rows, total);
    Some([x0 as f64 / w as f64, y0 as f64 / h as f64, (x1 + 1) as f64 / w as f64, (y1 + 1) as f64 / h as f64])
}

fn stained(r: u8, g: u8, b: u8) -> bool {
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    hi - lo >= MIN_CHROMA && lo <= MAX_BRIGHT
}

/// The square of `side` pixels (or the image's shorter side) with the most stain in it, by its
/// top-left corner: what a small picture of the slide shows. The middle with no stain at all.
pub fn densest_square(rgba: &[u8], width: u32, height: u32, side: u32) -> [u32; 2] {
    let (w, h) = (width as usize, height as usize);
    let side = (side as usize).min(w).min(h);
    let middle = [(w - side) / 2, (h - side) / 2];
    // The stain above and left of each pixel: any square's is four look-ups.
    let mut sums = vec![0u64; (w + 1) * (h + 1)];
    for (y, line) in rgba.chunks_exact(w.max(1) * 4).take(h).enumerate() {
        let mut row = 0;
        for (x, &[r, g, b, a]) in line.as_chunks::<4>().0.iter().enumerate() {
            if a > 0 && stained(r, g, b) {
                row += u64::from(255 - g);
            }
            sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
        }
    }
    let at = |x: usize, y: usize| sums[y * (w + 1) + x];
    let stain = |[x, y]: [usize; 2]| at(x + side, y + side) + at(x, y) - at(x + side, y) - at(x, y + side);
    let mut best = (stain(middle), middle);
    for y in 0..=h - side {
        for x in 0..=w - side {
            let s = stain([x, y]);
            if s > best.0 {
                best = (s, [x, y]);
            }
        }
    }
    best.1.map(|v| v as u32)
}

/// The first and last index of `counts` once `TRIM` of `total` is cut from each end.
fn trimmed_span(counts: &[u32], total: u64) -> (usize, usize) {
    let cut = (total as f64 * TRIM) as u64;
    let first = index_past(counts.iter().copied().enumerate(), cut).unwrap_or(0);
    let last = index_past(counts.iter().copied().enumerate().rev(), cut).unwrap_or(counts.len() - 1);
    (first, last.max(first))
}

fn index_past(it: impl Iterator<Item = (usize, u32)>, cut: u64) -> Option<usize> {
    let mut seen = 0u64;
    for (i, c) in it {
        seen += c as u64;
        if seen > cut {
            return Some(i);
        }
    }
    None
}

/// Where a pane on slide `to` (level-0 size `to_size`, tissue box `to_box`) looks when it lines
/// up with a pane looking at `from_center` on a slide of `from_size` with tissue box `from_box`:
/// the same place relative to each slide's tissue. Boxes are fractions of their slides.
pub fn aligned_center(from_center: [f64; 2], from_size: (u64, u64), from_box: [f64; 4], to_size: (u64, u64), to_box: [f64; 4]) -> [f64; 2] {
    let rel = |v: f64, size: u64, lo: f64, hi: f64| (v / size.max(1) as f64 - lo) / (hi - lo).max(f64::EPSILON);
    let abs = |r: f64, size: u64, lo: f64, hi: f64| (lo + r * (hi - lo)) * size as f64;
    let rx = rel(from_center[0], from_size.0, from_box[0], from_box[2]);
    let ry = rel(from_center[1], from_size.1, from_box[1], from_box[3]);
    [abs(rx, to_size.0, to_box[0], to_box[2]), abs(ry, to_size.1, to_box[1], to_box[3])]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glass-white image with a stained rectangle (and a few specks of dust).
    fn slide(w: u32, h: u32, rect: [u32; 4]) -> Vec<u8> {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3];
                let c = if inside { [200, 120, 170, 255] } else { [242, 242, 244, 255] };
                px[i..i + 4].copy_from_slice(&c);
            }
        }
        // Dust: one stained pixel in a far corner.
        let i = (((h - 2) * w + (w - 2)) * 4) as usize;
        px[i..i + 4].copy_from_slice(&[150, 90, 120, 255]);
        px
    }

    #[test]
    fn finds_the_stained_area_and_ignores_glass_and_dust() {
        let px = slide(400, 200, [100, 50, 300, 150]);
        let b = tissue_box(&px, 400, 200).unwrap();
        let want = [0.25, 0.25, 0.75, 0.75];
        for (got, want) in b.iter().zip(want) {
            assert!((got - want).abs() < 0.01, "{b:?}");
        }
    }

    #[test]
    fn the_densest_square_holds_the_stain() {
        let px = slide(400, 200, [300, 20, 360, 80]);
        assert_eq!(densest_square(&px, 400, 200, 60), [300, 20]);
        // Bare glass: the middle. A square larger than the image: all of its height.
        let glass = vec![242u8; 400 * 200 * 4];
        assert_eq!(densest_square(&glass, 400, 200, 60), [170, 70]);
        assert_eq!(densest_square(&glass, 400, 200, 900), [100, 0]);
    }

    #[test]
    fn grey_and_black_are_not_tissue() {
        let mut px = slide(100, 100, [0, 0, 0, 0]);
        for p in px.chunks_mut(4).take(3000) {
            p.copy_from_slice(&[20, 20, 22, 255]);
        }
        assert_eq!(tissue_box(&px, 100, 100), None);
    }

    #[test]
    fn linked_panes_line_up_by_their_tissue() {
        // Slide A: tissue in its left half. Slide B (another scanner): tissue in its right third.
        let (a, b) = ((100_000, 50_000), (80_000, 40_000));
        let (a_box, b_box) = ([0.1, 0.2, 0.5, 0.8], [0.6, 0.1, 0.9, 0.7]);
        // A looks at the middle of its tissue: B looks at the middle of its own.
        let centre = aligned_center([30_000.0, 25_000.0], a, a_box, b, b_box);
        assert!((centre[0] - 0.75 * 80_000.0).abs() < 1e-6 && (centre[1] - 0.4 * 40_000.0).abs() < 1e-6, "{centre:?}");
        // A at its tissue's top-left corner: B at its own.
        let corner = aligned_center([10_000.0, 10_000.0], a, a_box, b, b_box);
        assert!((corner[0] - 48_000.0).abs() < 1e-6 && (corner[1] - 4_000.0).abs() < 1e-6, "{corner:?}");
    }
}
