//! The focused slide's facts, and its label and macro images.

use super::{capitalise, panel::CONTENT_W};
use crate::app::App;
use crate::pane::{Pane, format_mag};
use crate::theme;
use rune::{El, Pixels, SurfaceFit, col, el, row, text};
use rune_kit::Kit;

fn fact(k: &Kit, name: &str, value: String, help: Option<String>) -> El {
    let value = theme::tnum(text(value).font(k.ty.ui).color(k.c.text_base)).min_w(0.0).wrap_anywhere();
    let r = row().w_full().min_h(28.0).items_center().justify_between().gap(16.0).child(text(name.to_string()).font(k.ty.ui).color(k.c.text_muted)).child(value);
    match help {
        Some(h) => r.help(h),
        None => r,
    }
}

/// The Info panel's content: the slide's facts, then its label and macro.
pub fn body(s: &App, k: &Kit, p: &Pane) -> El {
    let mut facts: Vec<El> = Vec::new();
    let entry = s.locate(&p.path).and_then(|at| s.entry(at));
    if let Some(e) = entry {
        facts.push(fact(k, "Stain", e.name.label(), None));
        if let Some(b) = &e.name.block {
            facts.push(fact(k, "Block", b.clone(), None));
        }
        if let Some(case) = &e.name.case {
            facts.push(fact(k, "Case", case.clone(), None));
        }
    }
    if let Some(o) = &p.slide {
        let i = o.slide_info();
        facts.push(fact(k, "Vendor", i.vendor.clone(), None));
        facts.push(fact(k, "Dimensions", format!("{} × {} px", i.width, i.height), Some(format!("{:.2} gigapixels", (i.width * i.height) as f64 / 1e9))));
        let levels: Vec<String> = i.native_levels.iter().map(|l| format!("{:.0}x", l.downsample)).collect();
        facts.push(fact(k, "Levels", format!("{} in file ({})", i.native_levels.len(), levels.join(", ")), Some(format!("{} in the viewer's pyramid", i.pyramid.levels))));
        match (i.mpp, i.mpp_source) {
            (Some((x, y)), src) => facts.push(fact(k, "Pixel size", format!("{x:.4} × {y:.4} µm"), src.map(|s| format!("From the {}", s.label())))),
            (None, _) => facts.push(fact(k, "Pixel size", "uncalibrated".into(), None)),
        }
        match (i.objective, i.objective_source) {
            (Some(o), src) => facts.push(fact(k, "Objective", format_mag(o), src.map(|s| format!("From the {}", s.label())))),
            (None, _) => facts.push(fact(k, "Objective", i.effective_objective().map_or("unknown".into(), |o| format!("{} (from pixel size)", format_mag(o))), None)),
        }
        let pyramid = match o.slide.cached() {
            Some(cs) if cs.is_complete() => "built (disk cache)".to_string(),
            Some(_) => "building".to_string(),
            None => "in file".to_string(),
        };
        facts.push(fact(k, "Pyramid", pyramid, o.slide.cached().map(|cs| cs.cache_dir().display().to_string())));
        if let Ok(meta) = std::fs::metadata(&p.path) {
            facts.push(fact(k, "File", super::library::human_bytes(meta.len()), Some(p.path.display().to_string())));
        }
    }
    let images = s.associated.get(&p.path).filter(|i| !i.is_empty()).map(|images| associated(k, images));
    col().w_full().gap(20.0).child(col().w_full().children(facts)).children(images)
}

/// The label and macro, each as wide as the panel's content: a label is there to be read.
fn associated(k: &Kit, images: &[(String, Pixels)]) -> El {
    const MAX_H: f32 = 320.0;
    col().w_full().gap(16.0).children(images.iter().map(|(name, px)| {
        let aspect = px.size().0 as f32 / px.size().1.max(1) as f32;
        let w = CONTENT_W.min(MAX_H * aspect);
        col()
            .gap(6.0)
            .child(text(capitalise(name)).font(k.ty.small).color(k.c.text_faint))
            .child(el().size(w, w / aspect.max(0.01)).radius(6.0).clip_rounded(6.0).fill(theme::canvas(k.dark)).pixels_fit(px, SurfaceFit::Fit))
    }))
}
