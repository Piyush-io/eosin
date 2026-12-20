//! Vendor files through OpenSlide (Aperio SVS, generic TIFF, NDPI, MRXS, ...).
//!
//! A native library behind the [`TileSource`] trait: OpenSlide reads every vendor format a lab
//! sends, which no Rust crate does. Its handle is thread-safe (all calls but close), so the tile
//! workers share one.

use crate::image::RgbaImage;
use crate::pyramid::{Pyramid, TileCoord};
use crate::source::{AssociatedImage, MetaSource, NativeLevel, SlideError, SlideInfo, TileError, TileSource};
use openslide_rs::{Address, OpenSlide, Region, Size};
use std::collections::BTreeMap;
use std::path::Path;

/// OpenSlide's own cache of decoded native tiles, per open slide. Ours ([`wsi-render`]) holds
/// what the view shows; this only saves re-decoding a native tile two of our tiles share.
const NATIVE_CACHE_BYTES: usize = 16 << 20;

/// Reading a tile may decode at most this many times its own pixels for it to count as cheap
/// (`is_ready`): a level read from the native level one 2x step finer costs 4.
const CHEAP_READ_FACTOR: f64 = 4.0 + 1e-6;

pub struct OpenSlideSource {
    osr: OpenSlide,
    info: SlideInfo,
}

fn os_err(e: openslide_rs::errors::OpenSlideError) -> SlideError {
    SlideError::Read(e.to_string())
}

/// What a scanner wrote into the TIFF's description where OpenSlide reads no calibration: Motic and
/// other generic-TIFF writers put Aperio-style `key = value` fields there, separated by `|`
/// (`...|AppMag = 40|MPP = 0.241158`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Described {
    pub mpp: Option<f64>,
    pub magnification: Option<f64>,
}

pub fn described(description: &str) -> Described {
    let mut out = Described::default();
    for field in description.split(['|', '\n', '\r']) {
        let Some((key, value)) = field.split_once('=') else { continue };
        let Ok(v) = value.trim().parse::<f64>() else { continue };
        if !(v.is_finite() && v > 0.0) {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "mpp" if plausible_mpp(v) => out.mpp = Some(v),
            "appmag" if v <= 200.0 => out.magnification = Some(v),
            _ => {}
        }
    }
    out
}

/// A pixel size a slide scanner can produce, in µm: from about 100x (0.05) down to a 1x overview
/// (10). Outside it the number is not a calibration: generic TIFFs carry a resolution tag that is
/// often a page size in inches or a default (CMU-1.tiff reads 1000 µm/px), not a scan.
fn plausible_mpp(mpp: f64) -> bool {
    (0.05..=10.0).contains(&mpp)
}

/// The slide's pixel size and where it came from. The scanner's own description wins over
/// OpenSlide's value (for generic TIFFs that value is the TIFF resolution tag); a value that isn't
/// [`plausible_mpp`] counts as no calibration at all, so the slide reads as uncalibrated rather
/// than at a wrong scale.
fn calibration(openslide_x: Option<f64>, openslide_y: Option<f64>, described: Option<f64>) -> (Option<(f64, f64)>, Option<MetaSource>) {
    if let Some(m) = described.filter(|m| plausible_mpp(*m)) {
        return (Some((m, m)), Some(MetaSource::Description));
    }
    let (x, y) = (openslide_x.filter(|v| plausible_mpp(*v)), openslide_y.filter(|v| plausible_mpp(*v)));
    match (x, y) {
        (Some(x), Some(y)) => (Some((x, y)), Some(MetaSource::OpenSlide)),
        (Some(m), None) | (None, Some(m)) => (Some((m, m)), Some(MetaSource::OpenSlide)),
        (None, None) => (None, None),
    }
}

impl OpenSlideSource {
    pub fn open(path: &Path) -> Result<Self, SlideError> {
        if !path.is_file() {
            return Err(SlideError::NotFound(path.to_path_buf()));
        }
        let osr = OpenSlide::new_with_cache(path, NATIVE_CACHE_BYTES).map_err(|e| SlideError::Unsupported(e.to_string()))?;
        let mut properties = BTreeMap::new();
        for name in osr.property_names().map_err(os_err)? {
            if let Ok(v) = osr.property_value(&name) {
                properties.insert(name, v);
            }
        }
        let num = |k: &str| properties.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0);
        let described = properties.get("openslide.comment").or_else(|| properties.get("tiff.ImageDescription")).map(|d| described(d)).unwrap_or_default();
        let (mpp, mpp_source) = calibration(num("openslide.mpp-x"), num("openslide.mpp-y"), described.mpp);
        let (objective, objective_source) = match num("openslide.objective-power") {
            Some(o) => (Some(o), Some(MetaSource::OpenSlide)),
            None => (described.magnification, described.magnification.map(|_| MetaSource::Description)),
        };
        let vendor = properties.get("openslide.vendor").cloned().unwrap_or_else(|| "unknown".into());
        let native_levels: Vec<NativeLevel> = osr
            .all_level_dimensions()
            .iter()
            .zip(osr.all_level_downsamples())
            .map(|(s, d)| NativeLevel { width: s.w as u64, height: s.h as u64, downsample: *d })
            .collect();
        let Some(base) = native_levels.first() else {
            return Err(SlideError::Unsupported("the file has no image levels".into()));
        };
        let (width, height) = (base.width, base.height);
        let mut associated = Vec::new();
        for name in osr.associated_image_names().unwrap_or_default() {
            if let Ok(s) = osr.associated_image_dimensions(&name) {
                associated.push(AssociatedImage { name, width: s.w, height: s.h });
            }
        }
        let info = SlideInfo {
            path: path.to_path_buf(),
            vendor,
            width,
            height,
            native_levels,
            mpp,
            mpp_source,
            objective,
            objective_source,
            associated,
            properties,
            pyramid: Pyramid::new(width, height),
        };
        Ok(Self { osr, info })
    }

    /// The native level to read virtual level `level` from: the coarsest at or finer than it.
    fn native_for(&self, level: u8) -> usize {
        let want = (1u64 << level) as f64 * (1.0 + 1e-3);
        self.info.native_levels.iter().rposition(|l| l.downsample <= want).unwrap_or(0)
    }

    /// How many native pixels reading one pixel of `level` decodes.
    pub fn read_cost(&self, level: u8) -> f64 {
        let ds = self.info.native_levels[self.native_for(level)].downsample;
        let f = (1u64 << level) as f64 / ds;
        f * f
    }

    /// The coarsest virtual level that reads cheaply from a native level (`CHEAP_READ_FACTOR`) and
    /// fits in `max_side` pixels, if any: whether the file's own pyramid reaches an overview.
    pub fn cheap_overview_level(&self, max_side: u64) -> Option<u8> {
        let k = self.info.pyramid.level_fitting(max_side);
        (self.read_cost(k) <= CHEAP_READ_FACTOR).then_some(k)
    }

    /// Level-0 pixels `(x, y, w, h)` as opaque RGBA: what the pyramid builder streams.
    pub fn read_level0(&self, x: u64, y: u64, w: u32, h: u32) -> Result<RgbaImage, TileError> {
        self.read_native(0, x, y, w, h)
    }

    /// `w` x `h` pixels of native level `level`, with the top-left at level-0 `(x, y)`.
    fn read_native(&self, level: usize, x: u64, y: u64, w: u32, h: u32) -> Result<RgbaImage, TileError> {
        let region = Region {
            address: Address {
                x: u32::try_from(x).map_err(|_| TileError::Failed("region beyond 4 G pixels".into()))?,
                y: u32::try_from(y).map_err(|_| TileError::Failed("region beyond 4 G pixels".into()))?,
            },
            level: level as u32,
            size: Size { w, h },
        };
        let buf = self.osr.read_region(&region).map_err(|e| TileError::Failed(e.to_string()))?;
        Ok(RgbaImage::from_premultiplied_bgra(w, h, buf))
    }
}

impl TileSource for OpenSlideSource {
    fn info(&self) -> &SlideInfo {
        &self.info
    }

    fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError> {
        let p = self.info.pyramid;
        if !p.contains(t) {
            return Err(TileError::Failed(format!("no tile {t:?}")));
        }
        let (x, y, w, h) = p.tile_rect(t);
        let ds = (1u64 << t.level) as f64;
        let (x0, y0) = (x << t.level, y << t.level);
        let native = self.native_for(t.level);
        let nl = &self.info.native_levels[native];
        // The tile's extent in native pixels, clipped to the native level (its edges round).
        let nx = (x0 as f64 / nl.downsample).floor() as u64;
        let ny = (y0 as f64 / nl.downsample).floor() as u64;
        let nw = ((w as f64 * ds / nl.downsample).round() as u64).clamp(1, nl.width.saturating_sub(nx).max(1)) as u32;
        let nh = ((h as f64 * ds / nl.downsample).round() as u64).clamp(1, nl.height.saturating_sub(ny).max(1)) as u32;
        let img = self.read_native(native, x0, y0, nw, nh)?;
        Ok(fit(img, w, h))
    }

    fn is_ready(&self, t: TileCoord) -> bool {
        self.read_cost(t.level) <= CHEAP_READ_FACTOR
    }

    fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError> {
        if !self.info.has_associated(name) {
            return Err(SlideError::NoAssociated(name.into()));
        }
        let (size, buf) = self.osr.read_associated_buffer(name).map_err(os_err)?;
        Ok(RgbaImage::from_premultiplied_bgra(size.w, size.h, buf))
    }
}

/// Brings a native read to the tile's size: a power-of-two box filter when it is exactly that
/// much larger (the usual case: a 2x step), else area resampling (a native downsample of 4.0003).
pub(crate) fn fit(img: RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.width == w && img.height == h {
        return img;
    }
    for f in [2u32, 4, 8, 16] {
        if img.width.div_ceil(f) == w && img.height.div_ceil(f) == h && img.width > w {
            return img.downsample(f);
        }
    }
    img.resize_area(w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_motic_description() {
        let d = described("Motic Digital Slide|AppMag = 40|MPP = 0.241158");
        assert_eq!(d, Described { mpp: Some(0.241158), magnification: Some(40.0) });
    }

    #[test]
    fn ignores_what_is_not_a_calibration() {
        assert_eq!(described("Aperio Image Library|1024x768 -> 512x384"), Described::default());
        assert_eq!(described("MPP = nan|AppMag = -3|MPP = 1000"), Described::default());
    }

    #[test]
    fn a_tiff_resolution_tag_that_is_not_a_scan_reads_as_uncalibrated() {
        // CMU-1.tiff: OpenSlide derives 1000 µm/px from the TIFF resolution tag.
        assert_eq!(calibration(Some(1000.0), Some(1000.0), None), (None, None));
        assert_eq!(calibration(Some(0.01), None, None), (None, None));
        assert_eq!(calibration(Some(25.4), Some(0.25), None), (Some((0.25, 0.25)), Some(MetaSource::OpenSlide)));
    }

    #[test]
    fn the_scanners_description_wins_over_the_tiff_tag() {
        assert_eq!(calibration(Some(1000.0), Some(1000.0), Some(0.241158)), (Some((0.241158, 0.241158)), Some(MetaSource::Description)));
        assert_eq!(calibration(Some(0.25), Some(0.25), Some(0.241158)), (Some((0.241158, 0.241158)), Some(MetaSource::Description)));
    }

    #[test]
    fn a_plain_openslide_calibration_is_kept() {
        assert_eq!(calibration(Some(0.499), Some(0.4991), None), (Some((0.499, 0.4991)), Some(MetaSource::OpenSlide)));
        assert_eq!(calibration(None, None, None), (None, None));
    }
}
