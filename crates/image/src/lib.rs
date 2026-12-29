//! A plain straight-alpha RGBA8 image, and the resampling the pyramid needs.
//!
//! Everything here is opaque in practice: slide pixels are composited over the slide background
//! ([`BACKGROUND`]) as they are read, so resampling never has to weigh alpha.

/// What a slide shows where nothing was scanned (OpenSlide returns transparent pixels there):
/// the white of the glass, as every slide viewer shows it.
pub const BACKGROUND: [u8; 3] = [255, 255, 255];

/// Straight-alpha RGBA8, rows top first, `width * height * 4` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaImage {
    /// An image of one colour.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..(width as usize * height as usize) {
            data.extend_from_slice(&rgba);
        }
        Self { width, height, data }
    }

    pub fn byte_len(&self) -> usize {
        self.data.len()
    }

    /// Converts OpenSlide's premultiplied ARGB (one native-endian `u32` a pixel, so `B, G, R, A`
    /// bytes on little-endian) to opaque RGBA over [`BACKGROUND`], in place.
    pub fn from_premultiplied_bgra(width: u32, height: u32, mut data: Vec<u8>) -> Self {
        debug_assert_eq!(data.len(), width as usize * height as usize * 4);
        let [br, bg, bb] = BACKGROUND;
        for px in data.as_chunks_mut::<4>().0 {
            let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
            if a == 255 {
                px[0] = r;
                px[1] = g;
                px[2] = b;
            } else {
                // Premultiplied over the background: c + bg * (1 - a).
                let inv = 255 - a as u32;
                px[0] = (r as u32 + (br as u32 * inv + 127) / 255).min(255) as u8;
                px[1] = (g as u32 + (bg as u32 * inv + 127) / 255).min(255) as u8;
                px[2] = (b as u32 + (bb as u32 * inv + 127) / 255).min(255) as u8;
                px[3] = 255;
            }
        }
        Self { width, height, data }
    }

    /// Copies `src` into this image with its top-left at `(x, y)`, clipped to this image.
    pub fn blit(&mut self, src: &RgbaImage, x: u32, y: u32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let w = src.width.min(self.width - x) as usize;
        let h = src.height.min(self.height - y) as usize;
        let dst_stride = self.width as usize * 4;
        let src_stride = src.width as usize * 4;
        for row in 0..h {
            let d = (y as usize + row) * dst_stride + x as usize * 4;
            let s = row * src_stride;
            self.data[d..d + w * 4].copy_from_slice(&src.data[s..s + w * 4]);
        }
    }

    /// The `w` x `h` region at `(x, y)`, clipped to the image.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> RgbaImage {
        let w = w.min(self.width.saturating_sub(x));
        let h = h.min(self.height.saturating_sub(y));
        let mut data = Vec::with_capacity(w as usize * h as usize * 4);
        let stride = self.width as usize * 4;
        for row in 0..h as usize {
            let s = (y as usize + row) * stride + x as usize * 4;
            data.extend_from_slice(&self.data[s..s + w as usize * 4]);
        }
        RgbaImage { width: w, height: h, data }
    }

    /// Box-filters by an integer `factor` (2 or 4 in the pyramid): each output pixel averages the
    /// `factor` x `factor` block under it, a partial block at the right or bottom edge averaging
    /// only the pixels it has. The output is `ceil(width / factor)` x `ceil(height / factor)`.
    pub fn downsample(&self, factor: u32) -> RgbaImage {
        assert!(factor >= 1);
        if factor == 1 {
            return self.clone();
        }
        let ow = self.width.div_ceil(factor);
        let oh = self.height.div_ceil(factor);
        let mut out = vec![0u8; ow as usize * oh as usize * 4];
        let stride = self.width as usize * 4;
        let f = factor as usize;
        // One row of column sums per output row, reused.
        let mut sums = vec![0u32; ow as usize * 4];
        let mut counts = vec![0u32; ow as usize];
        for oy in 0..oh as usize {
            sums.iter_mut().for_each(|v| *v = 0);
            counts.iter_mut().for_each(|v| *v = 0);
            let y0 = oy * f;
            let y1 = (y0 + f).min(self.height as usize);
            for y in y0..y1 {
                let row = &self.data[y * stride..(y + 1) * stride];
                for (ox, chunk) in row.chunks(f * 4).enumerate() {
                    let acc = &mut sums[ox * 4..ox * 4 + 4];
                    for px in chunk.as_chunks::<4>().0 {
                        acc[0] += px[0] as u32;
                        acc[1] += px[1] as u32;
                        acc[2] += px[2] as u32;
                        acc[3] += px[3] as u32;
                    }
                    counts[ox] += (chunk.len() / 4) as u32;
                }
            }
            let dst = &mut out[oy * ow as usize * 4..(oy + 1) * ow as usize * 4];
            for ox in 0..ow as usize {
                let n = counts[ox].max(1);
                for c in 0..4 {
                    dst[ox * 4 + c] = ((sums[ox * 4 + c] + n / 2) / n) as u8;
                }
            }
        }
        RgbaImage { width: ow, height: oh, data: out }
    }

    /// Resamples to `w` x `h` by area averaging (each output pixel the mean of the source area it
    /// covers, fractional pixels weighted), the right filter for shrinking by a non-integer
    /// factor such as a native level's 4.0003. Growing falls back to the nearest source pixel;
    /// the pyramid only grows by a pixel or two of rounding.
    pub fn resize_area(&self, w: u32, h: u32) -> RgbaImage {
        if w == self.width && h == self.height {
            return self.clone();
        }
        if w == 0 || h == 0 || self.width == 0 || self.height == 0 {
            return RgbaImage { width: w, height: h, data: vec![0; w as usize * h as usize * 4] };
        }
        let horizontal = area_weights(self.width, w);
        let vertical = area_weights(self.height, h);
        // Horizontal pass into f32 rows, then vertical.
        let mut tmp = vec![0f32; w as usize * self.height as usize * 4];
        let stride = self.width as usize * 4;
        for y in 0..self.height as usize {
            let row = &self.data[y * stride..(y + 1) * stride];
            let out = &mut tmp[y * w as usize * 4..(y + 1) * w as usize * 4];
            for (ox, taps) in horizontal.iter().enumerate() {
                let mut acc = [0f32; 4];
                for &(sx, wt) in taps {
                    let p = &row[sx as usize * 4..sx as usize * 4 + 4];
                    for c in 0..4 {
                        acc[c] += p[c] as f32 * wt;
                    }
                }
                out[ox * 4..ox * 4 + 4].copy_from_slice(&acc);
            }
        }
        let mut data = vec![0u8; w as usize * h as usize * 4];
        let tstride = w as usize * 4;
        for (oy, taps) in vertical.iter().enumerate() {
            let out = &mut data[oy * tstride..(oy + 1) * tstride];
            for x in 0..tstride {
                let mut acc = 0f32;
                for &(sy, wt) in taps {
                    acc += tmp[sy as usize * tstride + x] * wt;
                }
                out[x] = acc.round().clamp(0.0, 255.0) as u8;
            }
        }
        RgbaImage { width: w, height: h, data }
    }

    /// Bilinear sample at a fractional source position (pixel centres at `+0.5`), clamped at the
    /// edges: what the region renderer composes views with.
    #[inline]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> [u8; 4] {
        let fx = (x - 0.5).clamp(0.0, (self.width - 1) as f32);
        let fy = (y - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width as usize - 1);
        let y1 = (y0 + 1).min(self.height as usize - 1);
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let w = self.width as usize;
        let p = |x: usize, y: usize| &self.data[(y * w + x) * 4..(y * w + x) * 4 + 4];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        let mut out = [0u8; 4];
        for i in 0..4 {
            let top = a[i] as f32 + (b[i] as f32 - a[i] as f32) * tx;
            let bottom = c[i] as f32 + (d[i] as f32 - c[i] as f32) * tx;
            out[i] = (top + (bottom - top) * ty).round() as u8;
        }
        out
    }
}

/// For each of `dst` output pixels, the source pixels it covers and their weights (summing to
/// one) when `src` pixels are spread over `dst`.
fn area_weights(src: u32, dst: u32) -> Vec<Vec<(u32, f32)>> {
    let scale = src as f64 / dst as f64;
    (0..dst)
        .map(|o| {
            if scale <= 1.0 {
                // Growing: nearest.
                let s = (((o as f64 + 0.5) * scale) as u32).min(src - 1);
                return vec![(s, 1.0)];
            }
            let a = o as f64 * scale;
            let b = ((o + 1) as f64 * scale).min(src as f64);
            let mut taps = Vec::with_capacity(scale.ceil() as usize + 1);
            let mut s = a.floor() as u32;
            while (s as f64) < b && s < src {
                let lo = (s as f64).max(a);
                let hi = ((s + 1) as f64).min(b);
                if hi > lo {
                    taps.push((s, ((hi - lo) / (b - a)) as f32));
                }
                s += 1;
            }
            taps
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> RgbaImage {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[(x * 4) as u8, (y * 4) as u8, 7, 255]);
            }
        }
        RgbaImage { width: w, height: h, data }
    }

    #[test]
    fn downsample_averages_blocks_and_keeps_partial_edges() {
        let img = gradient(5, 3);
        let d = img.downsample(2);
        assert_eq!((d.width, d.height), (3, 2));
        // First block: x 0,1 (0,4), y 0,1 (0,4) -> mean r 2, g 2.
        assert_eq!(&d.data[0..4], &[2, 2, 7, 255]);
        // Right edge column holds one source column (x=4 -> r 16).
        assert_eq!(d.data[2 * 4], 16);
    }

    #[test]
    fn area_resize_of_an_integer_factor_matches_the_box_filter() {
        let img = gradient(16, 8);
        assert_eq!(img.resize_area(4, 2), img.downsample(4));
    }

    #[test]
    fn premultiplied_transparent_pixels_become_background() {
        let img = RgbaImage::from_premultiplied_bgra(2, 1, vec![0, 0, 0, 0, 10, 20, 30, 255]);
        assert_eq!(img.data, vec![255, 255, 255, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn crop_and_blit_round_trip() {
        let img = gradient(8, 8);
        let part = img.crop(2, 3, 4, 2);
        let mut canvas = RgbaImage::filled(8, 8, [0, 0, 0, 0]);
        canvas.blit(&part, 2, 3);
        assert_eq!(canvas.crop(2, 3, 4, 2), part);
    }
}
