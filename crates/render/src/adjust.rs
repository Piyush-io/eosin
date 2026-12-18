//! Display adjustments a pathologist makes to a slide: brightness, contrast, gamma and
//! saturation. Pure pixel maths over straight sRGB RGBA8, shared by what the viewer draws and
//! what it exports, so an exported view looks like the screen.
//!
//! Tone (gamma, then contrast about mid-grey, then brightness) is one 256-entry table per call;
//! saturation mixes each pixel with its Rec. 709 luma. Alpha is left alone.

/// How a slide is shown. [`Adjust::NONE`] leaves pixels unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adjust {
    /// Added after contrast, as a fraction of full scale (`-1.0..=1.0`; `0.0` is none).
    pub brightness: f32,
    /// Slope about mid-grey (`0.0..`; `1.0` is none).
    pub contrast: f32,
    /// Display gamma: above `1.0` lifts the mid-tones, below darkens them (`1.0` is none).
    pub gamma: f32,
    /// `0.0` is grey, `1.0` is none, above `1.0` richer.
    pub saturation: f32,
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust::NONE
    }
}

impl Adjust {
    pub const NONE: Adjust = Adjust { brightness: 0.0, contrast: 1.0, gamma: 1.0, saturation: 1.0 };

    /// The ranges the controls offer.
    pub const BRIGHTNESS: (f32, f32) = (-0.5, 0.5);
    pub const CONTRAST: (f32, f32) = (0.5, 2.0);
    pub const GAMMA: (f32, f32) = (0.4, 2.5);
    pub const SATURATION: (f32, f32) = (0.0, 2.0);

    /// Within a hair of no change on every control.
    pub fn is_none(&self) -> bool {
        (self.brightness).abs() < 1e-3 && (self.contrast - 1.0).abs() < 1e-3 && (self.gamma - 1.0).abs() < 1e-3 && (self.saturation - 1.0).abs() < 1e-3
    }

    /// The same adjustment with every control inside its range (non-finite values reset).
    pub fn clamped(self) -> Adjust {
        let c = |v: f32, (lo, hi): (f32, f32), none: f32| if v.is_finite() { v.clamp(lo, hi) } else { none };
        Adjust {
            brightness: c(self.brightness, Self::BRIGHTNESS, 0.0),
            contrast: c(self.contrast, Self::CONTRAST, 1.0),
            gamma: c(self.gamma, Self::GAMMA, 1.0),
            saturation: c(self.saturation, Self::SATURATION, 1.0),
        }
    }

    /// The tone curve as a table: input level to output level.
    pub fn tone_table(&self) -> [u8; 256] {
        let mut t = [0u8; 256];
        let inv_gamma = 1.0 / self.gamma.max(1e-3);
        for (i, v) in t.iter_mut().enumerate() {
            let x = (i as f32 / 255.0).powf(inv_gamma);
            let x = (x - 0.5) * self.contrast + 0.5 + self.brightness;
            *v = (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        t
    }

    /// Adjusts RGBA8 `pixels` in place.
    pub fn apply(&self, pixels: &mut [u8]) {
        if self.is_none() {
            return;
        }
        let table = self.tone_table();
        let tone = !table.iter().enumerate().all(|(i, v)| *v as usize == i);
        // Saturation in 8.8 fixed point; luma weights (Rec. 709) sum to 256.
        let sat = (self.saturation * 256.0).round() as i32;
        let saturate = sat != 256;
        for px in pixels.as_chunks_mut::<4>().0 {
            let (mut r, mut g, mut b) = (px[0], px[1], px[2]);
            if tone {
                (r, g, b) = (table[r as usize], table[g as usize], table[b as usize]);
            }
            if saturate {
                let y = (54 * r as i32 + 183 * g as i32 + 19 * b as i32) >> 8;
                let mix = |c: u8| (y + (((c as i32 - y) * sat) >> 8)).clamp(0, 255) as u8;
                (r, g, b) = (mix(r), mix(g), mix(b));
            }
            px[0] = r;
            px[1] = g;
            px[2] = b;
        }
    }

    /// An adjusted copy of `pixels`.
    pub fn applied(&self, pixels: &[u8]) -> Vec<u8> {
        let mut out = pixels.to_vec();
        self.apply(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_is_identity() {
        let px: Vec<u8> = (0..=255u8).flat_map(|v| [v, 255 - v, v / 2, 200]).collect();
        assert_eq!(Adjust::NONE.applied(&px), px);
        assert!(Adjust::NONE.is_none());
        let t = Adjust::NONE.tone_table();
        assert!(t.iter().enumerate().all(|(i, v)| *v as usize == i));
    }

    #[test]
    fn brightness_and_contrast_move_levels_as_expected() {
        let up = Adjust { brightness: 0.2, ..Adjust::NONE }.tone_table();
        assert_eq!(up[0], 51);
        assert_eq!(up[255], 255);
        let steep = Adjust { contrast: 2.0, ..Adjust::NONE }.tone_table();
        assert_eq!(steep[63], 0);
        assert_eq!(steep[192], 255);
        // Mid-grey holds still under contrast.
        assert!((steep[128] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn gamma_lifts_mid_tones_and_keeps_ends() {
        let t = Adjust { gamma: 2.0, ..Adjust::NONE }.tone_table();
        assert_eq!((t[0], t[255]), (0, 255));
        assert!(t[64] > 64 && t[128] > 128);
    }

    #[test]
    fn saturation_zero_is_grey_and_alpha_is_kept() {
        let mut px = vec![200, 40, 120, 77, 10, 220, 30, 255];
        Adjust { saturation: 0.0, ..Adjust::NONE }.apply(&mut px);
        assert_eq!((px[0], px[1], px[2], px[3]), (px[0], px[0], px[0], 77));
        assert_eq!((px[4], px[5], px[6], px[7]), (px[4], px[4], px[4], 255));
    }

    #[test]
    fn clamped_keeps_controls_in_range() {
        let a = Adjust { brightness: 9.0, contrast: f32::NAN, gamma: 0.0, saturation: -1.0 }.clamped();
        assert_eq!(a, Adjust { brightness: 0.5, contrast: 1.0, gamma: 0.4, saturation: 0.0 });
    }
}
