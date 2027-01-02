//! Rendering a view to an image without a window: the app's Export view as PNG and the CLI's
//! thumbnails and regions.

use crate::viewport::{Camera, level_for};
use std::io::BufWriter;
use std::path::Path;
use wsi_slide::{RgbaImage, TileError, TileSource};

/// The view `camera` shows of `source` in a `width` x `height` pixel image (one pixel a view
/// point: pass the device size and the zoom times the scale for a sharp export), read from the
/// pyramid level that view draws, resampled exactly to the output.
pub fn render_view(source: &dyn TileSource, camera: Camera, width: u32, height: u32) -> Result<RgbaImage, TileError> {
    let p = source.pyramid();
    let view = [width as f64, height as f64];
    let level = level_for(camera.zoom, 1.0, p.levels);
    let f = (1u64 << level) as f64;
    let vis = camera.visible(view);
    // The level's pixels under the view (whole pixels, one extra all round for the filter).
    let (lw, lh) = p.level_size(level);
    let x0 = (vis[0] / f).floor().max(0.0) as u64;
    let y0 = (vis[1] / f).floor().max(0.0) as u64;
    let x1 = ((vis[2] / f).ceil() as u64 + 1).min(lw);
    let y1 = ((vis[3] / f).ceil() as u64 + 1).min(lh);
    let mut out = RgbaImage::filled(width, height, [255, 255, 255, 255]);
    if x1 <= x0 || y1 <= y0 {
        return Ok(out);
    }
    let src = source.read_region(level, x0, y0, (x1 - x0) as u32, (y1 - y0) as u32)?;
    // Output pixel centre -> level pixel, sampled bilinearly (the level is at most 2x the output,
    // where bilinear holds up; finer is never read).
    let k = 1.0 / (camera.zoom * f);
    for oy in 0..height {
        let sy = vis[1] / f + (oy as f64 + 0.5) * k - y0 as f64;
        for ox in 0..width {
            let sx = vis[0] / f + (ox as f64 + 0.5) * k - x0 as f64;
            let inside = sx >= -(x0 as f64) && sy >= -(y0 as f64) && (sx + x0 as f64) < lw as f64 && (sy + y0 as f64) < lh as f64;
            if inside {
                let px = src.sample_bilinear(sx as f32, sy as f32);
                let i = (oy as usize * width as usize + ox as usize) * 4;
                out.data[i..i + 4].copy_from_slice(&px);
            }
        }
    }
    Ok(out)
}

/// Writes `img` as `path`'s name asks: a JPEG for `.jpg` or `.jpeg`, else a PNG.
pub fn write_image(path: &Path, img: &RgbaImage) -> std::io::Result<()> {
    let jpeg = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    if jpeg { std::fs::write(path, wsi_slide::jpeg::encode(img).map_err(std::io::Error::other)?) } else { write_png(path, img) }
}

/// Writes `img` as an 8-bit RGBA PNG.
fn write_png(path: &Path, img: &RgbaImage) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(std::io::Error::other)?;
    w.write_image_data(&img.data).map_err(std::io::Error::other)?;
    w.finish().map_err(std::io::Error::other)?;
    Ok(())
}
