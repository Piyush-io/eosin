//! Export view as PNG: the focused pane's view at the screen's full resolution, rendered from the
//! slide (not read back from the screen, so no chips over it), off the UI thread.

use crate::app::App;
use crate::services::Landed;
use rune::Tx;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use wsi_render::Camera;

/// What to render: the source, the camera in output pixels, and the size.
pub struct ExportJob {
    pub source: std::sync::Arc<dyn wsi_slide::TileSource>,
    pub camera: Camera,
    pub width: u32,
    pub height: u32,
    pub suggested: String,
    /// The slide's display adjustment, so the file looks like the screen.
    pub adjust: wsi_render::Adjust,
}

/// Pane `i`'s view, as a job.
pub fn job(s: &App, i: usize) -> Option<ExportJob> {
    let p = s.tab()?.panes.get(i)?;
    let (o, c) = (p.slide.as_ref()?, p.camera?);
    let scale = s.scale;
    let (width, height) = ((p.view[0] * scale).round() as u32, (p.view[1] * scale).round() as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let stem = p.path.file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "view".into());
    let mag = p.magnification(scale).map(|m| format!("-{}", crate::pane::format_mag(m))).unwrap_or_default();
    let suggested = format!("{stem}-x{:.0}-y{:.0}{mag}.png", c.center[0], c.center[1]);
    Some(ExportJob { source: o.source(), camera: Camera { center: c.center, zoom: c.zoom * scale }, width, height, suggested, adjust: s.adjustment(&p.path) })
}

/// Renders `job` to `path` on a thread of its own; the result lands in the inbox, or goes to
/// `reply` (an agent's request).
pub fn render_to(s: &App, job: ExportJob, path: PathBuf, reply: Option<Sender<Value>>) {
    let inbox = s.services.inbox.clone();
    std::thread::Builder::new()
        .name("wsi-export".into())
        .spawn(move || {
            let result = wsi_render::export::render_view(job.source.as_ref(), job.camera, job.width, job.height)
                .map_err(|e| e.to_string())
                .and_then(|mut img| {
                    job.adjust.apply(&mut img.data);
                    wsi_render::export::write_image(&path, &img).map_err(|e| e.to_string())
                });
            if let Some(r) = &reply {
                let _ = r.send(match &result {
                    Ok(()) => wsi_control::ok(serde_json::json!({ "path": path, "width": job.width, "height": job.height })),
                    Err(e) => wsi_control::err(e),
                });
            }
            inbox.push(Landed::Exported { path, result, quiet: reply.is_some() });
        })
        .expect("spawn the export thread");
}

/// Asks where to save, then renders there.
pub fn export_dialog(s: &mut App, tx: &mut Tx) {
    let Some(focus) = s.tab().map(|t| t.focus) else { return };
    let Some(job) = job(s, focus) else { return };
    let directory = wsi_places::pictures();
    let opts = rune::FileDialogOptions { title: "Export view as PNG".into(), file_name: Some(job.suggested.clone()), directory, ..Default::default() }.filter("PNG image", &["png"]);
    tx.save_file(opts, move |s: &mut App, r: rune::FileDialogResult, _tx: &mut Tx| match r {
        Ok(Some(path)) => {
            s.notify("Exporting…");
            render_to(s, job, path, None);
        }
        Ok(None) => {}
        Err(e) => s.notify(format!("Couldn't export: {e:?}")),
    });
}

/// Captures the window as it is on screen (chips, marks and all) to `path`, answering the reply
/// held in `App::pending` as `id` unless it has timed out.
pub fn screenshot(tx: &mut Tx, path: PathBuf, max_side: Option<u32>, id: u64) {
    tx.capture_frame(move |s: &mut App, r: Result<rune::FramePixels, rune::CaptureError>, _tx: &mut Tx| {
        let Some(reply) = s.pending.take(id) else { return };
        match r {
        Ok(frame) => {
            let _ = std::thread::Builder::new().name("wsi-screenshot".into()).spawn(move || {
                let img = shrink(wsi_slide::RgbaImage { width: frame.width, height: frame.height, data: frame.rgba.to_vec() }, max_side);
                let _ = reply.send(match wsi_render::export::write_image(&path, &img) {
                    Ok(()) => wsi_control::ok(serde_json::json!({ "path": path, "width": img.width, "height": img.height, "window_scale": frame.scale })),
                    Err(e) => wsi_control::err(e),
                });
            });
        }
        Err(e) => {
            let _ = reply.send(wsi_control::err(e.to_string()));
        }
        }
    });
}

/// `img` with its longer side at most `max_side`, area-averaged.
fn shrink(img: wsi_slide::RgbaImage, max_side: Option<u32>) -> wsi_slide::RgbaImage {
    match max_side {
        Some(m) if m > 0 && img.width.max(img.height) > m => {
            let k = m as f64 / img.width.max(img.height) as f64;
            let (w, h) = (((img.width as f64 * k).round() as u32).max(1), ((img.height as f64 * k).round() as u32).max(1));
            img.resize_area(w, h)
        }
        _ => img,
    }
}

impl ExportJob {
    /// The same view at most `max_side` pixels on its longer side.
    pub fn at_most(mut self, max_side: Option<u32>) -> ExportJob {
        if let Some(m) = max_side.filter(|m| *m > 0 && self.width.max(self.height) > *m) {
            let k = m as f64 / self.width.max(self.height) as f64;
            self.width = ((self.width as f64 * k).round() as u32).max(1);
            self.height = ((self.height as f64 * k).round() as u32).max(1);
            self.camera.zoom *= k;
        }
        self
    }
}
