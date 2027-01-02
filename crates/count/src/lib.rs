//! The cells in a box of an open slide: reads the box, counts its nuclei with `wsi-cells` and
//! outlines them. The viewer and the agents' server count with this, so they agree. For
//! research use only.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use wsi_cells::{MARGIN_UM, Settings, Stain, UM_PER_PX};
use wsi_render::Camera;
use wsi_slide::{RgbaImage, TileError, TileSource};

/// A coarser scan than this (microns a pixel) shows too little of a nucleus to count.
const COARSEST_UM: f64 = 0.75;
/// The largest area counted at once.
const MAX_UM2: f64 = 4e6;
/// Rows of the counted image read at a time, each strip on a thread.
const STRIP: u32 = 256;
/// Side of the images the outlines are drawn in.
const SHEET: u32 = 1024;

/// The outlines' colours: positive and negative nuclei of a brown stain.
const POSITIVE: [u8; 3] = [0xff, 0x2d, 0x20];
const NEGATIVE: [u8; 3] = [0x00, 0xa8, 0xff];
/// On H&E, whose own blue and red would hide those.
const ON_HE: [u8; 3] = [0x3d, 0xff, 0x7a];

/// A box on a slide, `[x0, y0, x1, y1]` in level-0 pixels.
pub type Region = [f64; 4];

/// What a region holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tally {
    pub stain: Stain,
    pub total: usize,
    pub positive: usize,
    pub percent: Option<f64>,
    pub um2: f64,
}

/// Outlines of the counted nuclei over part of the slide: an image, clear but for them, and the
/// rectangle it covers (`[x, y, w, h]` in level-0 pixels).
pub struct Sheet<I> {
    pub rect: Region,
    pub image: I,
}

impl Tally {
    /// The count in a line: `1,234 cells · 23.4% positive`.
    pub fn line(&self) -> String {
        let cells = match self.total {
            0 => return "No cells found".into(),
            1 => "1 cell".into(),
            n => format!("{} cells", grouped(n as u64)),
        };
        match self.percent {
            Some(p) => format!("{cells} · {p:.1}% positive"),
            None => cells,
        }
    }

    /// The figures behind the line.
    pub fn detail(&self) -> String {
        let per_mm2 = grouped((self.total as f64 * 1e6 / self.um2).round() as u64);
        let split = match self.percent {
            Some(_) => format!("{} positive, {} negative, ", grouped(self.positive as u64), grouped((self.total - self.positive) as u64)),
            None => String::new(),
        };
        format!("{split}{} counted, {per_mm2} cells per mm²", format_um2(self.um2))
    }

    /// The tally for an agent.
    pub fn json(&self) -> Value {
        let stain = match self.stain {
            Stain::He => "H&E",
            Stain::Dab => "DAB",
        };
        json!({ "stain": stain, "total": self.total, "positive": self.percent.map(|_| self.positive), "positive_percent": self.percent, "area_um2": self.um2 })
    }
}

/// A region to count: whole nuclei need the image to reach past it.
pub struct Job {
    source: Arc<dyn TileSource>,
    region: Region,
    um_per_px: f64,
    /// Level-0 pixel at the image's corner, and the image's size at [`UM_PER_PX`].
    origin: [f64; 2],
    size: [u32; 2],
}

const CLEARED: &str = "the count was cleared";

impl Job {
    /// What is counted: the box as asked for, cut to the slide.
    pub fn region(&self) -> Region {
        self.region
    }

    /// The part of `r` on the slide, if its cells can be counted.
    pub fn new(source: Arc<dyn TileSource>, r: Region) -> Result<Job, String> {
        if source.build_progress().is_some() {
            return Err("The slide is still being prepared".into());
        }
        let info = source.info();
        let Some(um) = info.mpp_mean() else { return Err("No pixel size, so cells can't be counted".into()) };
        if um > COARSEST_UM {
            return Err(format!("Scan too coarse to count cells ({um:.2} µm a pixel)"));
        }
        let (w, h) = (info.width as f64, info.height as f64);
        let region = [r[0].clamp(0.0, w), r[1].clamp(0.0, h), r[2].clamp(0.0, w), r[3].clamp(0.0, h)];
        let um2 = (region[2] - region[0]) * (region[3] - region[1]) * um * um;
        if um2 <= 0.0 {
            return Err("The box is off the slide".into());
        }
        if um2 > MAX_UM2 {
            return Err(format!("{} is too large. Count up to {} at a time", format_um2(um2), format_um2(MAX_UM2)));
        }
        let margin = MARGIN_UM / um;
        let origin = [(region[0] - margin).max(0.0).floor(), (region[1] - margin).max(0.0).floor()];
        let end = [(region[2] + margin).min(w), (region[3] + margin).min(h)];
        let px = |from: f64, to: f64| ((to - from) * um / UM_PER_PX).ceil() as u32;
        Ok(Job { source, region, um_per_px: um, origin, size: [px(origin[0], end[0]), px(origin[1], end[1])] })
    }

    /// Image pixels a level-0 pixel.
    fn zoom(&self) -> f64 {
        self.um_per_px / UM_PER_PX
    }

    /// Counts; stops early once `asked` is dropped.
    pub fn run(&self, asked: &Weak<()>) -> Result<(Tally, Vec<Sheet<RgbaImage>>), String> {
        let img = self.read(asked)?;
        let at = |v: f64, axis: usize| ((v - self.origin[axis]) * self.zoom()).round() as u32;
        let area = [at(self.region[0], 0), at(self.region[1], 1), at(self.region[2], 0), at(self.region[3], 1)];
        let stain = wsi_cells::guess(&img.crop(area[0], area[1], area[2] - area[0], area[3] - area[1]));
        let c = wsi_cells::count(&img, area, stain, &Settings::of(stain));
        let [x0, y0, x1, y1] = self.region;
        let um2 = (x1 - x0) * (y1 - y0) * self.um_per_px * self.um_per_px;
        let tally = Tally { stain: c.stain, total: c.total(), positive: c.positive(), percent: c.positive_percent(), um2 };
        Ok((tally, self.sheets(&c.outlines, c.stain)))
    }

    /// The region at [`UM_PER_PX`], read in strips side by side.
    fn read(&self, asked: &Weak<()>) -> Result<RgbaImage, String> {
        let [w, h] = self.size;
        let zoom = self.zoom();
        let strips = h.div_ceil(STRIP);
        let next = AtomicU32::new(0);
        let done: Mutex<Vec<(u32, Result<RgbaImage, String>)>> = Mutex::default();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get() as u32).saturating_sub(2).clamp(1, strips);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= strips {
                            return;
                        }
                        let rows = STRIP.min(h - i * STRIP);
                        let strip = if asked.strong_count() == 0 {
                            Err(CLEARED.into())
                        } else {
                            let center = [self.origin[0] + w as f64 / 2.0 / zoom, self.origin[1] + ((i * STRIP) as f64 + rows as f64 / 2.0) / zoom];
                            wsi_render::export::render_view(self.source.as_ref(), Camera { center, zoom }, w, rows).map_err(|e| match e {
                                TileError::Pending => "The slide is still being prepared".into(),
                                TileError::Failed(e) => format!("Couldn't read the slide: {e}"),
                            })
                        };
                        done.lock().unwrap_or_else(|e| e.into_inner()).push((i, strip));
                    }
                });
            }
        });
        let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
        done.sort_unstable_by_key(|(i, _)| *i);
        let mut data = Vec::with_capacity(w as usize * h as usize * 4);
        for (_, strip) in done {
            data.extend(strip?.data);
        }
        Ok(RgbaImage { width: w, height: h, data })
    }

    /// The outlines as images: only the parts that hold any.
    fn sheets(&self, outlines: &[(u32, bool)], stain: Stain) -> Vec<Sheet<RgbaImage>> {
        let [w, h] = self.size;
        let mut sheets = std::collections::BTreeMap::new();
        for &(at, positive) in outlines {
            let (x, y) = (at % w, at / w);
            let (col, row) = (x / SHEET, y / SHEET);
            let img: &mut RgbaImage = sheets.entry((row, col)).or_insert_with(|| RgbaImage::filled(SHEET.min(w - col * SHEET), SHEET.min(h - row * SHEET), [0; 4]));
            let i = ((y - row * SHEET) * img.width + x - col * SHEET) as usize * 4;
            let [r, g, b] = match (stain, positive) {
                (Stain::He, _) => ON_HE,
                (Stain::Dab, true) => POSITIVE,
                (Stain::Dab, false) => NEGATIVE,
            };
            img.data[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
        let k = 1.0 / self.zoom();
        sheets
            .into_iter()
            .map(|((row, col), image)| Sheet { rect: [self.origin[0] + (col * SHEET) as f64 * k, self.origin[1] + (row * SHEET) as f64 * k, image.width as f64 * k, image.height as f64 * k], image })
            .collect()
    }
}

/// An area given in µm², as pathology reports write it: mm² from 0.1 mm², else whole µm² with
/// thousands grouped (`62,689 µm²`).
pub fn format_um2(um2: f64) -> String {
    let mm2 = um2 / 1e6;
    if mm2 >= 0.1 {
        return format!("{mm2:.2} mm²");
    }
    format!("{} µm²", grouped(um2.max(0.0).round() as u64))
}

/// A whole number with its thousands grouped: `62,689`.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wsi_slide::{Pyramid, SlideError, SlideInfo, TileCoord};

    /// A white slide at 0.25 µm a pixel with dots a nucleus across, blue and brown.
    struct Dots(SlideInfo);

    const BLUE: [u8; 4] = [90, 90, 170, 255];
    const BROWN: [u8; 4] = [120, 70, 40, 255];
    const DOTS: [([f64; 2], [u8; 4]); 4] = [([2000.0, 2000.0], BLUE), ([2200.0, 2050.0], BROWN), ([2400.0, 2300.0], BLUE), ([3500.0, 2000.0], BROWN)];

    impl TileSource for Dots {
        fn info(&self) -> &SlideInfo {
            &self.0
        }
        fn read_tile(&self, t: TileCoord) -> Result<RgbaImage, TileError> {
            let (x, y, w, h) = self.pyramid().tile_rect(t);
            let k = (1u64 << t.level) as f64;
            let mut img = RgbaImage::filled(w, h, [240, 240, 245, 255]);
            for (i, px) in img.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let at = [(x as f64 + (i as u32 % w) as f64 + 0.5) * k, (y as f64 + (i as u32 / w) as f64 + 0.5) * k];
                if let Some((_, c)) = DOTS.iter().find(|(c, _)| (at[0] - c[0]).hypot(at[1] - c[1]) <= 14.0) {
                    *px = *c;
                }
            }
            Ok(img)
        }
        fn associated_image(&self, name: &str) -> Result<RgbaImage, SlideError> {
            Err(SlideError::NoAssociated(name.into()))
        }
    }

    const SIZE: (u64, u64) = (6000, 5000);

    fn job(um: Option<f64>, region: Region) -> Result<Job, String> {
        let info = SlideInfo {
            path: "AB-1001-Ki67.svs".into(),
            vendor: "test".into(),
            width: SIZE.0,
            height: SIZE.1,
            native_levels: Vec::new(),
            mpp: um.map(|m| (m, m)),
            mpp_source: None,
            objective: None,
            objective_source: None,
            associated: Vec::new(),
            properties: Default::default(),
            pyramid: Pyramid::new(SIZE.0, SIZE.1),
        };
        Job::new(Arc::new(Dots(info)), region)
    }

    #[test]
    fn counts_the_cells_of_a_box_and_outlines_them_in_place() {
        let asked = Arc::new(());
        let j = job(Some(0.25), [1900.0, 1900.0, 2500.0, 2400.0]).unwrap();
        let (tally, sheets) = j.run(&Arc::downgrade(&asked)).unwrap();
        assert_eq!((tally.stain, tally.total, tally.positive), (Stain::Dab, 3, 1));
        assert_eq!(tally.um2, 150.0 * 125.0);
        assert_eq!(tally.line(), "3 cells · 33.3% positive");
        // Every red outline pixel lies around the one brown dot in the box.
        let mut red = 0;
        for s in &sheets {
            let k = s.rect[2] / s.image.width as f64;
            for (i, px) in s.image.data.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 0 && px[..3] == POSITIVE) {
                let at = [s.rect[0] + ((i as u32 % s.image.width) as f64 + 0.5) * k, s.rect[1] + ((i as u32 / s.image.width) as f64 + 0.5) * k];
                assert!((at[0] - 2200.0).hypot(at[1] - 2050.0) < 24.0, "{at:?} {px:?}");
                red += 1;
            }
        }
        assert!(red > 10, "{red}");
    }

    #[test]
    fn a_box_reaching_past_the_slide_counts_the_part_on_it() {
        let j = job(Some(0.25), [-500.0, -500.0, 2100.0, 2100.0]).unwrap();
        assert_eq!(j.region, [0.0, 0.0, 2100.0, 2100.0]);
        let asked = Arc::new(());
        assert_eq!(j.run(&Arc::downgrade(&asked)).unwrap().0.total, 1);
        assert!(job(Some(0.25), [-500.0, 0.0, -10.0, 100.0]).is_err());
    }

    #[test]
    fn what_cant_be_counted_says_why() {
        let r = [0.0, 0.0, 1000.0, 1000.0];
        assert!(job(None, r).err().unwrap().contains("pixel size"));
        assert!(job(Some(1.0), r).err().unwrap().contains("coarse"));
        assert!(job(Some(0.5), [0.0, 0.0, 6000.0, 5000.0]).err().unwrap().contains("too large"));
    }

    #[test]
    fn a_cleared_count_stops() {
        let j = job(Some(0.25), [0.0, 0.0, 2000.0, 2000.0]).unwrap();
        assert_eq!(j.run(&Weak::new()).err().as_deref(), Some(CLEARED));
    }

    #[test]
    fn a_count_reads_as_people_write_it() {
        let t = |total, positive, percent| Tally { stain: Stain::Dab, total, positive, percent, um2: 500_000.0 };
        assert_eq!(t(1234, 289, Some(23.42)).line(), "1,234 cells · 23.4% positive");
        assert_eq!(t(1234, 289, Some(23.42)).detail(), "289 positive, 945 negative, 0.50 mm² counted, 2,468 cells per mm²");
        assert_eq!(t(1, 0, None).line(), "1 cell");
        assert_eq!(t(0, 0, None).line(), "No cells found");
    }

    #[test]
    fn areas_read_as_reports_write_them() {
        assert_eq!(format_um2(62_689.4), "62,689 µm²");
        assert_eq!(format_um2(950.0), "950 µm²");
        assert_eq!(format_um2(250_000.0), "0.25 mm²");
    }
}
