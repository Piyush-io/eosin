//! Checks the counts against labelled Ki-67 images: the breast set of DeepLIIF (Ghahremani et
//! al.; CC BY 4.0, https://zenodo.org/records/4751737). Each PNG holds six 512-pixel panels at
//! 0.25 µm a pixel: the slide first, the labels last (red positive, blue negative, green edges).
//!
//! `cargo run --release -p wsi-cells --example ki67 -- FOLDER [sigma=1.5 full=.. density=.. response=.. dip=.. blue=.. positive=.. out=FOLDER]`

use std::path::{Path, PathBuf};
use wsi_cells::{Cell, Settings, Stain, UM_PER_PX, count, guess};
use wsi_slide::RgbaImage;

const PANEL: u32 = 512;
/// A found nucleus and a labelled one are the same within this distance, in microns.
const SAME_UM: f32 = 5.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("a folder of labelled images");
    let mut set = Settings::default();
    let mut out: Option<PathBuf> = None;
    for a in args {
        let (key, v) = a.split_once('=').expect("key=value");
        if key == "out" {
            out = Some(v.into());
            continue;
        }
        let v: f64 = v.parse().expect("a number");
        match key {
            "sigma" => set.sigma_um = v,
            "full" => set.full = v as f32,
            "density" => set.density = v as f32,
            "response" => set.response = v as f32,
            "dip" => set.dip = v as f32,
            "blue" => set.blue = v as f32,
            "positive" => set.positive = v as f32,
            "min" => set.min_area_um2 = v,
            _ => panic!("no setting {key}"),
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).expect("read the folder").map(|e| e.expect("an entry").path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    files.sort();

    let (mut truth, mut found, mut matched, mut agree) = ([0usize; 2], [0usize; 2], 0usize, 0usize);
    let (mut count_off, mut share_off, mut shares, mut images, mut he) = (Vec::new(), Vec::new(), Vec::new(), 0, 0);
    for f in &files {
        let img = read(f);
        if img.height != PANEL || img.width != PANEL * 6 {
            continue;
        }
        images += 1;
        let slide = img.crop(0, 0, PANEL, PANEL).downsample(2);
        he += (guess(&slide) == Stain::He) as usize;
        let labels = labelled(&img.crop(PANEL * 5, 0, PANEL, PANEL));
        let c = count(&slide, [0, 0, slide.width, slide.height], Stain::Dab, &set);
        if let Some(out) = &out {
            show(&out.join(f.file_name().expect("a name")), &slide, &labels, &c.cells);
            let labelled = labels.iter().filter(|c| c.positive).count();
            println!("{}: {} of {} positive, labelled {labelled} of {}", f.display(), c.positive(), c.total(), labels.len());
        }
        let positive = labels.iter().filter(|c| c.positive).count();
        truth = [truth[0] + labels.len(), truth[1] + positive];
        found = [found[0] + c.total(), found[1] + c.positive()];
        let (m, a) = pair(&labels, &c.cells);
        matched += m;
        agree += a;
        if labels.len() >= 20 {
            count_off.push((c.total() as f64 - labels.len() as f64).abs() * 100.0 / labels.len() as f64);
            let share = positive as f64 * 100.0 / labels.len() as f64;
            share_off.push((c.positive_percent().unwrap_or(0.0) - share).abs());
            shares.push((share, c.positive_percent().unwrap_or(0.0)));
        }
    }
    let (p, r) = (matched as f64 / found[0].max(1) as f64, matched as f64 / truth[0].max(1) as f64);
    println!(
        "{images} images | nuclei {} of {} labelled | found F1 {:.3} (precision {p:.3}, recall {r:.3}) | positive {:.1}% vs {:.1}% | call agrees {:.1}%",
        found[0],
        truth[0],
        2.0 * p * r / (p + r).max(1e-9),
        found[1] as f64 * 100.0 / found[0].max(1) as f64,
        truth[1] as f64 * 100.0 / truth[0].max(1) as f64,
        agree as f64 * 100.0 / matched.max(1) as f64,
    );
    println!("  per image ({}): count off by {:.1}% (median), positive share off by {:.1} points (median), {:.1} (90th percentile), r {:.3} | read as H&E: {he}", count_off.len(), nth(&mut count_off, 0.5), nth(&mut share_off.clone(), 0.5), nth(&mut share_off, 0.9), correlation(&shares));
}

fn nth(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or(f64::NAN)
}

fn correlation(v: &[(f64, f64)]) -> f64 {
    let n = v.len() as f64;
    let (a, b) = (v.iter().map(|x| x.0).sum::<f64>() / n, v.iter().map(|x| x.1).sum::<f64>() / n);
    let of = |f: fn(f64, f64) -> f64| v.iter().map(|x| f(x.0 - a, x.1 - b)).sum::<f64>();
    of(|x, y| x * y) / (of(|x, _| x * x) * of(|_, y| y * y)).sqrt()
}

fn read(path: &Path) -> RgbaImage {
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).expect("open")));
    dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = dec.read_info().expect("a PNG");
    let mut data = vec![0; r.output_buffer_size().expect("a size")];
    let i = r.next_frame(&mut data).expect("pixels");
    assert_eq!(i.color_type, png::ColorType::Rgba, "{}", path.display());
    RgbaImage { width: i.width, height: i.height, data }
}

/// Writes the slide with a dot at each nucleus, twice: as labelled, and as found.
fn show(path: &Path, slide: &RgbaImage, labels: &[Cell], found: &[Cell]) {
    let (w, h) = (slide.width as usize, slide.height as usize);
    let mut both = vec![0u8; w * h * 8];
    for (side, cells) in [labels, found].into_iter().enumerate() {
        for y in 0..h {
            both[(y * 2 + side) * w * 4..][..w * 4].copy_from_slice(&slide.data[y * w * 4..][..w * 4]);
        }
        for c in cells {
            let color = if c.positive { [255, 0, 0, 255] } else { [0, 160, 255, 255] };
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, y) = ((c.center[0] as usize + dx).min(w - 1), (c.center[1] as usize + dy).min(h - 1));
                both[((y * 2 + side) * w + x) * 4..][..4].copy_from_slice(&color);
            }
        }
    }
    let mut enc = png::Encoder::new(std::fs::File::create(path).expect("create"), 2 * w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().and_then(|mut e| e.write_image_data(&both)).expect("write");
}

/// The labelled nuclei: each connected red or blue patch, in the slide's counted pixels.
fn labelled(img: &RgbaImage) -> Vec<Cell> {
    let (w, h) = (img.width as usize, img.height as usize);
    let kind: Vec<u8> = img.data.as_chunks::<4>().0.iter().map(|p| if p[0] > 127 { 2 } else if p[2] > 127 { 1 } else { 0 }).collect();
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if kind[start] == 0 || seen[start] {
            continue;
        }
        let (mut stack, mut n, mut sum) = (vec![start], 0usize, [0usize; 2]);
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            n += 1;
            sum = [sum[0] + x, sum[1] + y];
            let near = [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), (y > 0).then(|| i - w), (y + 1 < h).then_some(i + w)];
            for j in near.into_iter().flatten() {
                if !seen[j] && kind[j] == kind[start] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        // Slivers are drawing noise.
        if n >= 12 {
            out.push(Cell { center: [sum[0] as f32 / n as f32 / 2.0, sum[1] as f32 / n as f32 / 2.0], positive: kind[start] == 2 });
        }
    }
    out
}

/// Pairs labels with found nuclei, nearest first: how many pair, and on how many the call agrees.
fn pair(labels: &[Cell], found: &[Cell]) -> (usize, usize) {
    let near = SAME_UM / UM_PER_PX as f32;
    let mut all: Vec<(f32, usize, usize)> = Vec::new();
    for (i, a) in labels.iter().enumerate() {
        for (j, b) in found.iter().enumerate() {
            let d = (a.center[0] - b.center[0]).hypot(a.center[1] - b.center[1]);
            if d <= near {
                all.push((d, i, j));
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut a, mut b) = (vec![false; labels.len()], vec![false; found.len()]);
    let (mut n, mut agree) = (0, 0);
    for (_, i, j) in all {
        if !a[i] && !b[j] {
            (a[i], b[j]) = (true, true);
            n += 1;
            agree += (labels[i].positive == found[j].positive) as usize;
        }
    }
    (n, agree)
}
