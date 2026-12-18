//! The focused slide's facts, and its label and macro images.

use crate::app::App;
use crate::pane::{Pane, format_mag};
use crate::theme::{self, INFO_W, INSET};
use rune::{El, SurfaceFit, col, el, row, text};
use rune_kit::Kit;

fn fact(k: &Kit, name: &str, value: String, help: Option<String>) -> El {
    let c = &k.c;
    let r = row().w_full().min_h(26.0).items_center().gap(10.0).child(text(name.to_string()).font(k.ty.small).color(c.text_faint).w(88.0)).child(theme::tnum(text(value).font(k.ty.small).color(c.text_base)).grow(1.0).min_w(0.0).wrap_anywhere());
    match help {
        Some(h) => r.help(h),
        None => r,
    }
}

/// The Info panel's content: the slide's facts, then its label and macro.
pub fn body(s: &App, k: &Kit, p: &Pane) -> El {
    let c = &k.c;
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
            facts.push(fact(k, "File", format!("{:.2} GB", meta.len() as f64 / 1e9), Some(p.path.display().to_string())));
        }
    }
    let images: Vec<El> = s
        .associated
        .get(&p.path)
        .map(|imgs| {
            imgs.iter()
                .map(|(name, px)| {
                    let (w, h) = px.size();
                    let width = INFO_W - 2.0 * INSET - 24.0;
                    let height = (width * h as f32 / w.max(1) as f32).min(320.0);
                    col().gap(6.0).child(text(capitalise(name)).font(k.ty.small).color(c.text_faint)).child(el().w(width).h(height).radius(6.0).fill(theme::canvas(k.dark)).pixels_fit(px, SurfaceFit::Fit))
                })
                .collect()
        })
        .unwrap_or_default();
    col().w_full().gap(18.0).child(col().w_full().children(facts)).children(images)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
