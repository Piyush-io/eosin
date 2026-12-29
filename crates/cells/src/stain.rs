//! Stains as optical density: what each pixel absorbs, and how much of that is each dye.

use wsi_image::RgbaImage;

/// What a region is stained with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stain {
    /// Hematoxylin and eosin: blue nuclei on pink. Nuclei are counted, none is "positive".
    He,
    /// Hematoxylin and DAB (Ki-67 and other nuclear markers): blue nuclei, brown when positive.
    Dab,
}

/// Each dye's absorbance in red, green and blue (unit vectors; Ruifrok and Johnston 2001).
const HEMATOXYLIN: [f32; 3] = [0.651, 0.701, 0.290];
const EOSIN: [f32; 3] = [0.216, 0.801, 0.558];
const DAB: [f32; 3] = [0.269, 0.568, 0.778];

/// Under this density (summed over the channels) a pixel is glass.
const GLASS: f32 = 0.15;
/// The share of the tissue that must be pink before a region with less brown is H&E.
const PINK_SHARE: f32 = 0.01;

/// One value a pixel, rows top first.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

/// The optical density of each 8-bit value (white is 0).
fn density_table() -> [f32; 256] {
    std::array::from_fn(|v| -((v.max(1) as f32) / 255.0).log10())
}

/// How the dyes of `stain` read from a pixel's densities: the rows of the inverse of the matrix
/// whose columns are hematoxylin, the counterstain, and what neither explains.
fn unmix(stain: Stain) -> [[f32; 3]; 2] {
    let (a, b) = (HEMATOXYLIN, if stain == Stain::He { EOSIN } else { DAB });
    let c = normal(cross(a, b));
    let det = dot(a, cross(b, c));
    let row = |v: [f32; 3]| v.map(|x| x / det);
    [row(cross(b, c)), row(cross(c, a))]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normal(a: [f32; 3]) -> [f32; 3] {
    let n = dot(a, a).sqrt();
    a.map(|x| x / n)
}

/// What nuclei are found on, and the marker's density (all zero for H&E).
pub struct Densities {
    pub nuclei: Plane,
    pub marker: Plane,
}

/// Splits `img` into its dyes. Nuclei show as hematoxylin on H&E (eosin stains everything
/// else), and as hematoxylin or DAB on a DAB slide: a strongly positive nucleus hides its blue.
pub fn split(img: &RgbaImage, stain: Stain) -> Densities {
    let table = density_table();
    let [hema, other] = unmix(stain);
    let (w, h) = (img.width as usize, img.height as usize);
    let mut nuclei = Vec::with_capacity(w * h);
    let mut marker = Vec::with_capacity(w * h);
    for px in img.data.as_chunks::<4>().0 {
        let od = [table[px[0] as usize], table[px[1] as usize], table[px[2] as usize]];
        let (a, b) = (dot(hema, od).max(0.0), dot(other, od).max(0.0));
        match stain {
            Stain::He => {
                nuclei.push(a);
                marker.push(0.0);
            }
            Stain::Dab => {
                nuclei.push(a + b);
                marker.push(b);
            }
        }
    }
    Densities { nuclei: Plane { w, h, v: nuclei }, marker: Plane { w, h, v: marker } }
}

/// Tells H&E from DAB by colour: eosin takes green most and red least; DAB takes blue most.
/// A DAB region with no positive cell has neither, and reads as DAB.
pub fn guess(img: &RgbaImage) -> Stain {
    let table = density_table();
    let (mut tissue, mut pink, mut brown) = (0u32, 0u32, 0u32);
    for px in img.data.as_chunks::<4>().0 {
        let [r, g, b] = [table[px[0] as usize], table[px[1] as usize], table[px[2] as usize]];
        if r + g + b < GLASS {
            continue;
        }
        tissue += 1;
        if b > g * 1.05 {
            brown += 1;
        } else if g > r * 1.6 {
            pink += 1;
        }
    }
    if pink > brown && pink as f32 > tissue as f32 * PINK_SHARE { Stain::He } else { Stain::Dab }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colour `amount` of a dye leaves of white light.
    fn dyed(dye: [f32; 3], amount: f32) -> [u8; 4] {
        let c = dye.map(|d| (255.0 * 10f32.powf(-d * amount)).round() as u8);
        [c[0], c[1], c[2], 255]
    }

    #[test]
    fn each_dye_reads_back_as_itself() {
        let blue = split(&RgbaImage::filled(1, 1, dyed(HEMATOXYLIN, 0.8)), Stain::Dab);
        assert!((blue.nuclei.v[0] - 0.8).abs() < 0.03 && blue.marker.v[0] < 0.03, "{:?}", (blue.nuclei.v, blue.marker.v));
        let brown = split(&RgbaImage::filled(1, 1, dyed(DAB, 0.8)), Stain::Dab);
        assert!((brown.marker.v[0] - 0.8).abs() < 0.03);
        let pink = split(&RgbaImage::filled(1, 1, dyed(EOSIN, 0.8)), Stain::He);
        assert!(pink.nuclei.v[0] < 0.03, "eosin isn't nucleus");
    }

    #[test]
    fn a_region_is_told_by_its_colours() {
        let region = |dyes: &[[u8; 4]]| RgbaImage { width: dyes.len() as u32, height: 1, data: dyes.concat() };
        let (blue, pink, brown, glass) = (dyed(HEMATOXYLIN, 0.6), dyed(EOSIN, 0.4), dyed(DAB, 0.6), [255; 4]);
        assert_eq!(guess(&region(&[blue, pink, pink, glass])), Stain::He);
        assert_eq!(guess(&region(&[blue, blue, brown, glass])), Stain::Dab);
        assert_eq!(guess(&region(&[blue, blue, glass])), Stain::Dab, "a Ki-67 field with nothing positive");
        assert_eq!(guess(&region(&[glass])), Stain::Dab);
    }
}
