//! A viewer without a window, held by the MCP server: it answers the viewer's own commands
//! (`wsi_control::COMMANDS`) for the slides an agent opens while the Eosin app is closed. Views
//! move, link and export by the same rules as the app's (`wsi_render`, `wsi_count`).
//!
//! What only means something on a screen (the pointer's tool, how the slide was read) needs the
//! app.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use wsi_control::{err, ok};
use wsi_count::{Job, Region, Sheet, Tally};
use wsi_library::Library;
use wsi_render::export::{render_view, write_image};
use wsi_render::link::{FIT_MARGIN, Facts, follow, matched_zoom};
use wsi_render::tissue::{aligned_center, tissue_box};
use wsi_render::viewport::{digital_zoom, magnification, zoom_for_magnification};
use wsi_render::{Adjust, Camera};
use wsi_slide::{RgbaImage, Slide, TileError, TileSource};

/// A view's height, and the width a single pane has and compared ones share, in pixels: as
/// small as an agent still reads well, since it pays for an image by its area.
const HEIGHT: u32 = 768;
const ALONE: u32 = 1024;
const SHARED: u32 = 1280;
/// Between two panes, and its colour.
const GAP: u32 = 4;
const GAP_COLOR: [u8; 4] = [24, 24, 24, 255];
/// A view point is one pixel here.
const SCALE: f64 = 1.0;
const MAX_PANES: usize = 4;
/// The thumbnail the tissue is found in.
const THUMB_SIDE: u32 = 480;
/// How often a wait looks at the builds.
const LOOK_EVERY: Duration = Duration::from_millis(100);

type Reply = Result<Value, String>;

#[derive(Default)]
pub struct Desk {
    cache_root: PathBuf,
    library: Option<Library>,
    tabs: Vec<Tab>,
    /// The tab in front.
    front: usize,
    /// Open slides, for as long as a pane or a build holds them.
    slides: HashMap<PathBuf, Arc<Slide>>,
    adjust: HashMap<PathBuf, Adjust>,
    /// Each slide's tissue box, once its overview could be read.
    tissue: HashMap<PathBuf, Option<[f64; 4]>>,
}

struct Tab {
    panes: Vec<Pane>,
    linked: bool,
    focus: usize,
}

struct Pane {
    path: PathBuf,
    slide: Arc<Slide>,
    camera: Camera,
    view: [f64; 2],
    ruler: Option<[[f64; 2]; 2]>,
    cells: Option<(Region, Tally, Vec<Sheet<RgbaImage>>)>,
}

/// Where a new pane looks.
#[derive(Clone, Copy)]
enum Start {
    Fit,
    /// A magnification about a point given as a fraction of the slide.
    Mag { mag: f64, at: [f64; 2] },
    /// A magnification about a point in level-0 pixels.
    Point { mag: f64, center: [f64; 2] },
}

/// What the app needs to show a tab as it is here: an `open` command.
pub struct Handover {
    pub library: Option<PathBuf>,
    pub tabs: Vec<Value>,
    /// The tab in front, from 1.
    pub front: usize,
}

impl Pane {
    fn size(&self) -> (u64, u64) {
        (self.slide.info().width, self.slide.info().height)
    }

    fn facts(&self) -> Facts {
        let i = self.slide.info();
        Facts { size: self.size(), mpp: i.mpp_mean(), objective: i.effective_objective() }
    }

    fn middle(&self) -> [f64; 2] {
        [self.view[0] * 0.5, self.view[1] * 0.5]
    }

    fn clamp(&mut self, anchor: [f64; 2]) {
        self.camera.clamp(self.size(), self.view, SCALE, anchor);
    }

    fn fit(&mut self) {
        self.camera = Camera::fit(self.size(), self.view, FIT_MARGIN);
    }

    /// Zooms about `anchor` within the slide's limits; the factor applied.
    fn zoom(&mut self, factor: f64, anchor: [f64; 2]) -> f64 {
        let before = self.camera.zoom;
        self.camera.zoom_about(factor, anchor, self.view);
        self.clamp(anchor);
        self.camera.zoom / before
    }

    fn pan(&mut self, delta: [f64; 2]) {
        self.camera.pan(delta);
        self.clamp(self.middle());
    }

    fn magnification(&self) -> Option<f64> {
        Some(magnification(self.camera.zoom, SCALE, self.facts().objective?))
    }

    /// Not zoomed in past the whole slide.
    fn at_overview(&self) -> bool {
        self.camera.zoom <= Camera::fit(self.size(), self.view, 1.0).zoom * 1.05
    }

    /// How far the slide's pyramid build has got; none when it has none to build.
    fn building(&self) -> Option<f32> {
        if self.failure().is_some() { None } else { self.slide.build_progress().map(|b| b.fraction()) }
    }

    /// Why the slide's pyramid couldn't be built.
    fn failure(&self) -> Option<String> {
        self.slide.cached()?.failure()
    }

    /// The view as an image, `k` of its size.
    fn render(&self, k: f64, adjust: Adjust) -> Result<RgbaImage, String> {
        let px = |v: f64| ((v * k).round() as u32).max(1);
        let camera = Camera { center: self.camera.center, zoom: self.camera.zoom * k };
        let mut img = render_view(self.slide.as_ref(), camera, px(self.view[0]), px(self.view[1])).map_err(|e| match (e, self.failure()) {
            (TileError::Pending, Some(why)) => format!("the slide's zoomed-out levels couldn't be built: {why}"),
            (TileError::Pending, None) => "the slide's zoomed-out levels are still being built; call wait_until_drawn, or zoom in".into(),
            (TileError::Failed(e), _) => e,
        })?;
        adjust.apply(&mut img.data);
        Ok(img)
    }

    /// Draws the counted nuclei's outlines over `img`, the view at its own size.
    fn outline(&self, img: &mut RgbaImage) {
        let Some((_, _, sheets)) = &self.cells else { return };
        for s in sheets {
            let side = s.rect[2] / s.image.width as f64;
            for (i, px) in s.image.data.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 0) {
                let (col, row) = (i as u32 % s.image.width, i as u32 / s.image.width);
                let at = |c: u32, r: u32| self.camera.slide_to_screen(self.view, [s.rect[0] + c as f64 * side, s.rect[1] + r as f64 * side]);
                let (a, b) = (at(col, row), at(col + 1, row + 1));
                // At least a pixel each, so a thin outline survives zooming out.
                let span = |from: f64, to: f64, end: u32| (from.round().max(0.0) as u32)..(to.round().max(from.round() + 1.0).clamp(0.0, end as f64) as u32);
                for y in span(a[1], b[1], img.height) {
                    for x in span(a[0], b[0], img.width) {
                        let o = (y as usize * img.width as usize + x as usize) * 4;
                        img.data[o..o + 4].copy_from_slice(px);
                    }
                }
            }
        }
    }
}

impl Tab {
    /// The panes' width together, gaps and all.
    fn width(&self) -> u32 {
        if self.panes.len() > 1 { SHARED } else { ALONE }
    }

    /// Gives each pane its share of the width, keeping its place.
    fn lay_out(&mut self) {
        let n = self.panes.len() as u32;
        let width = (self.width() - GAP * (n - 1)) / n;
        for p in &mut self.panes {
            let whole = p.at_overview();
            p.view = [width as f64, HEIGHT as f64];
            if whole { p.fit() } else { p.clamp(p.middle()) }
        }
    }

    /// The panes a move of pane `i` moves.
    fn moved_by(&self, i: usize, alone: bool) -> Vec<usize> {
        if self.linked && !alone { (0..self.panes.len()).collect() } else { vec![i] }
    }

    /// Zooms pane `i`; linked panes take its microns a point.
    fn zoom(&mut self, i: usize, factor: f64, anchor: [f64; 2], alone: bool) {
        let applied = self.panes[i].zoom(factor, anchor);
        let (z, src) = (self.panes[i].camera.zoom, self.panes[i].facts());
        for j in self.moved_by(i, alone).into_iter().filter(|j| *j != i) {
            let p = &mut self.panes[j];
            let to = p.facts();
            let factor = matched_zoom(z, &src, &to).map_or(applied, |m| follow(m, to.size, p.view) / p.camera.zoom);
            p.zoom(factor, anchor);
        }
    }
}

impl Desk {
    pub fn new(cache_root: PathBuf) -> Desk {
        Desk { cache_root, ..Desk::default() }
    }

    /// Whether an agent has anything open here.
    pub fn in_use(&self) -> bool {
        self.library.is_some() || !self.tabs.is_empty()
    }

    /// The disk-cache entries of the open slides: never to be removed.
    pub fn cache_keys(&self) -> HashSet<String> {
        self.slides.values().filter(|s| Arc::strong_count(s) > 1).filter_map(|s| Some(s.cached()?.cache_dir().file_name()?.to_string_lossy().into_owned())).collect()
    }

    /// What is open here, for the app to open.
    pub fn handover(&self) -> Handover {
        let tab = |t: &Tab| {
            let p = &t.panes[t.focus];
            let mut open = json!({ "cmd": "open", "paths": t.panes.iter().map(|p| &p.path).collect::<Vec<_>>() });
            if let Some(mag) = p.magnification().filter(|_| !p.at_overview()) {
                open["mag"] = json!(mag);
                open["x"] = json!(p.camera.center[0]);
                open["y"] = json!(p.camera.center[1]);
            }
            open
        };
        Handover { library: self.library.as_ref().map(|l| l.root.clone()), tabs: self.tabs.iter().map(tab).collect(), front: self.front + 1 }
    }

    /// Answers one viewer command.
    pub fn handle(&mut self, req: &Value) -> Value {
        let done = match req.get("cmd").and_then(Value::as_str).unwrap_or("") {
            "state" => Ok(self.state()),
            "library" => self.open_library(req),
            "open" => self.open(req),
            "zoom" => self.zoom(req),
            "pan" => self.pan(req),
            "view" => self.place(req),
            "fit" => self.fit(),
            "switch" => self.switch(req),
            "add_pane" => self.add_pane(req),
            "close_pane" => self.close_pane(req),
            "link" => self.link(req),
            "adjust" => self.adjust(req),
            "measure" => self.measure(req),
            "count_cells" => self.count_cells(req),
            "export" => self.export(req),
            "screenshot" => self.screenshot(req),
            "wait" => Ok(self.wait(req)),
            "close" => self.close(req),
            other => Err(format!("{other} needs the Eosin window; call launch_viewer first")),
        };
        done.map_or_else(err, ok)
    }

    // ---- Slides --------------------------------------------------------------------------------

    fn slide(&mut self, path: &Path) -> Result<Arc<Slide>, String> {
        self.slides.retain(|_, s| Arc::strong_count(s) > 1);
        if let Some(s) = self.slides.get(path) {
            return Ok(s.clone());
        }
        let slide = Arc::new(Slide::open(path, &self.cache_root).map_err(|e| format!("{}: {e}", path.display()))?);
        if let Some(c) = slide.cached() {
            c.record_open();
        }
        self.slides.insert(path.to_path_buf(), slide.clone());
        if slide.needs_build() {
            self.make_room();
            let slide = slide.clone();
            // The slide keeps how it went: its progress, or why it failed.
            let build = move || drop(slide.build(wsi_render::loader::default_threads(), &AtomicBool::new(false)));
            std::thread::Builder::new().name("eosin-build".into()).spawn(build).map_err(|e| format!("couldn't start the build: {e}"))?;
        }
        Ok(slide)
    }

    /// The viewer's own housekeeping, before the disk cache grows.
    fn make_room(&self) {
        if let Err(e) = crate::cache_cmd::prune(&self.cache_root, &Default::default(), &self.cache_keys()) {
            eprintln!("eosin: cache housekeeping: {e}");
        }
    }

    /// A slide by path, or by file name in the library.
    fn find(&self, name: &str) -> Result<PathBuf, String> {
        let p = PathBuf::from(name);
        if p.is_file() {
            return Ok(p);
        }
        let named = self.library.as_ref().and_then(|l| l.slides().find(|e| e.stem.eq_ignore_ascii_case(name)));
        named.map(|e| e.path.clone()).ok_or_else(|| format!("no slide {name:?}"))
    }

    /// Where a slide is in the library: case and slide index.
    fn locate(&self, path: &Path) -> Option<(usize, usize)> {
        let cases = &self.library.as_ref()?.cases;
        cases.iter().enumerate().find_map(|(c, case)| Some((c, case.slides.iter().position(|e| e.path == path)?)))
    }

    fn open_library(&mut self, req: &Value) -> Reply {
        let root = text(req, "path").ok_or("library needs {path}")?;
        let lib = wsi_library::scan(Path::new(root)).map_err(|e| format!("couldn't read {root}: {e}"))?;
        if lib.slide_count() == 0 {
            return Err(format!("no slides in {root}"));
        }
        let counts = json!({ "cases": lib.cases.len(), "slides": lib.slide_count() });
        self.library = Some(lib);
        Ok(counts)
    }

    fn new_pane(&mut self, path: PathBuf, start: Start) -> Result<Pane, String> {
        let slide = self.slide(&path)?;
        let view = [ALONE as f64, HEIGHT as f64];
        let mut p = Pane { path, slide, camera: Camera { center: [0.0; 2], zoom: 1.0 }, view, ruler: None, cells: None };
        let (w, h) = p.size();
        let zoom = |mag| zoom_for_magnification(mag, SCALE, p.facts().objective.unwrap_or(40.0));
        match start {
            Start::Fit => p.fit(),
            Start::Mag { mag, at } => p.camera = Camera { center: [w as f64 * at[0], h as f64 * at[1]], zoom: zoom(mag) },
            Start::Point { mag, center } => p.camera = Camera { center, zoom: zoom(mag) },
        }
        p.clamp(p.middle());
        Ok(p)
    }

    /// Where a slide that joins or replaces pane `p` looks: the same place, as magnified.
    fn beside(p: &Pane) -> Start {
        let (w, h) = p.size();
        match p.magnification() {
            Some(mag) if !p.at_overview() => Start::Mag { mag, at: [p.camera.center[0] / w as f64, p.camera.center[1] / h as f64] },
            _ => Start::Fit,
        }
    }

    // ---- Tabs and panes ------------------------------------------------------------------------

    fn tab(&mut self) -> Result<&mut Tab, String> {
        self.tabs.get_mut(self.front).ok_or_else(|| "no slide is open; call open_slides first".into())
    }

    /// The front tab and the pane a request names, else the focused one.
    fn pane(&mut self, req: &Value) -> Result<(&mut Tab, usize), String> {
        let t = self.tab()?;
        let i = req.get("pane").and_then(Value::as_u64).map_or(t.focus, |p| p as usize);
        if i < t.panes.len() { Ok((t, i)) } else { Err(format!("no pane {i}: the tab has {}", t.panes.len())) }
    }

    fn open(&mut self, req: &Value) -> Reply {
        let names: Vec<&str> = match req.get("paths").or_else(|| req.get("path")) {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            Some(Value::String(p)) => vec![p],
            _ => Vec::new(),
        };
        if names.is_empty() {
            return Err("open needs {paths: [..]}".into());
        }
        if names.len() > MAX_PANES {
            return Err(format!("a tab compares {MAX_PANES} slides at most"));
        }
        let start = match (number(req, "mag"), number(req, "x"), number(req, "y")) {
            (Some(mag), Some(x), Some(y)) => Start::Point { mag, center: [x, y] },
            (Some(mag), _, _) => Start::Mag { mag, at: [0.5, 0.5] },
            _ => Start::Fit,
        };
        let paths = names.into_iter().map(|n| self.find(n)).collect::<Result<Vec<_>, _>>()?;
        let panes = paths.into_iter().map(|p| self.new_pane(p, start)).collect::<Result<Vec<_>, _>>()?;
        let mut tab = Tab { linked: panes.len() > 1, panes, focus: 0 };
        tab.lay_out();
        let panes = tab.panes.len();
        self.tabs.push(tab);
        self.front = self.tabs.len() - 1;
        self.align();
        Ok(json!({ "tab": self.tabs.len(), "panes": panes }))
    }

    fn close(&mut self, req: &Value) -> Reply {
        let i = match req.get("tab").and_then(Value::as_u64) {
            Some(t) => (t as usize).checked_sub(1).ok_or("no such tab")?,
            None => self.front,
        };
        if i >= self.tabs.len() {
            return Err("no such tab".into());
        }
        self.tabs.remove(i);
        if self.front > i || self.front == self.tabs.len() {
            self.front = self.front.saturating_sub(1);
        }
        Ok(json!({}))
    }

    fn add_pane(&mut self, req: &Value) -> Reply {
        let t = self.tab()?;
        if t.panes.len() >= MAX_PANES {
            return Err(format!("a tab compares {MAX_PANES} slides at most"));
        }
        let (start, beside) = (Self::beside(&t.panes[t.focus]), t.panes[t.focus].path.clone());
        let shown: HashSet<PathBuf> = t.panes.iter().map(|p| p.path.clone()).collect();
        let path = match text(req, "name").or_else(|| text(req, "path")) {
            Some(n) => self.find(n)?,
            None => {
                let (c, i) = self.locate(&beside).ok_or("name a slide: the one in front isn't in an open library")?;
                let slides = &self.library.as_ref().expect("located in it").cases[c].slides;
                let next = (1..slides.len()).map(|k| &slides[(i + k) % slides.len()].path).find(|p| !shown.contains(*p));
                next.cloned().ok_or("the case has no other slide")?
            }
        };
        let pane = self.new_pane(path, start)?;
        let t = self.tab()?;
        t.panes.push(pane);
        t.focus = t.panes.len() - 1;
        t.linked = true;
        t.lay_out();
        let panes = t.panes.len();
        self.align();
        Ok(json!({ "panes": panes }))
    }

    fn close_pane(&mut self, req: &Value) -> Reply {
        let (t, i) = self.pane(req)?;
        if t.panes.len() > 1 {
            t.panes.remove(i);
            t.focus = t.focus.min(t.panes.len() - 1);
            t.lay_out();
        }
        Ok(json!({ "panes": t.panes.len() }))
    }

    /// Shows slide `path` in the focused pane, at the same place.
    fn swap(&mut self, path: PathBuf) -> Result<(), String> {
        let t = self.tab()?;
        let old = &t.panes[t.focus];
        if old.path == path {
            return Ok(());
        }
        let start = Self::beside(old);
        let pane = self.new_pane(path, start)?;
        let t = self.tab()?;
        t.panes[t.focus] = pane;
        t.lay_out();
        self.align();
        Ok(())
    }

    fn switch(&mut self, req: &Value) -> Reply {
        if let Some(name) = text(req, "name") {
            if self.tabs.is_empty() {
                self.open(&json!({ "paths": [name] }))?;
            } else {
                let path = self.find(name)?;
                self.swap(path)?;
            }
            return Ok(self.state());
        }
        if let Some(t) = req.get("tab").and_then(Value::as_u64) {
            if t == 0 || t as usize > self.tabs.len() {
                return Err(format!("no such tab: {} are open", self.tabs.len()));
            }
            self.front = t as usize - 1;
            return Ok(json!({ "front": t }));
        }
        let by = |k: &str| req.get(k).and_then(Value::as_i64).unwrap_or(0) as isize;
        let (slides, cases) = (by("slide"), by("case"));
        if slides == 0 && cases == 0 {
            return Err("switch needs {name}, {tab}, {slide: ±n} or {case: ±n}".into());
        }
        let t = self.tab()?;
        let path = t.panes[t.focus].path.clone();
        let (c, i) = self.locate(&path).ok_or("the slide isn't in an open library; call open_library first")?;
        let all = &self.library.as_ref().expect("located in it").cases;
        let step = |at: usize, by: isize, n: usize| at.saturating_add_signed(by).min(n - 1);
        let to = step(c, cases, all.len());
        let i = if cases == 0 { i } else { 0 };
        let next = all[to].slides[step(i, slides, all[to].slides.len())].path.clone();
        self.swap(next)?;
        Ok(self.state())
    }

    // ---- Views ---------------------------------------------------------------------------------

    fn tissue(&mut self, path: &Path, slide: &Slide) -> Option<[f64; 4]> {
        if let Some(b) = self.tissue.get(path) {
            return *b;
        }
        // None while the overview isn't built: asked again later.
        let img = slide.thumbnail(THUMB_SIDE).ok()??;
        let b = tissue_box(&img.data, img.width, img.height);
        self.tissue.insert(path.to_path_buf(), b);
        b
    }

    /// Lines linked panes up by their tissue while the focused one shows its whole slide
    /// (scanners put the tissue at different offsets).
    fn align(&mut self) {
        let Some(t) = self.tabs.get(self.front).filter(|t| t.linked && t.panes[t.focus].at_overview()) else { return };
        let (focus, slides) = (t.focus, t.panes.iter().map(|p| (p.path.clone(), p.slide.clone())).collect::<Vec<_>>());
        let boxes: Vec<_> = slides.iter().map(|(path, slide)| self.tissue(path, slide)).collect();
        let t = &mut self.tabs[self.front];
        let (center, size) = (t.panes[focus].camera.center, t.panes[focus].size());
        let Some(from) = boxes[focus] else { return };
        for (j, p) in t.panes.iter_mut().enumerate().filter(|(j, _)| *j != focus) {
            if let Some(to) = boxes[j] {
                p.camera.center = aligned_center(center, size, from, p.size(), to);
                p.clamp(p.middle());
            }
        }
    }

    fn zoom(&mut self, req: &Value) -> Reply {
        if number(req, "mag").is_some() {
            return self.place(req);
        }
        let factor = number(req, "factor").filter(|f| f.is_finite() && *f > 0.0).ok_or("zoom needs {factor} (2 zooms in, 0.5 out) or {mag}")?;
        self.align();
        let (t, i) = self.pane(req)?;
        let p = &t.panes[i];
        let anchor = match (number(req, "x"), number(req, "y")) {
            (Some(x), Some(y)) => p.camera.slide_to_screen(p.view, [x, y]),
            _ => p.middle(),
        };
        t.zoom(i, factor, anchor, flag(req, "alone"));
        self.moved(i)
    }

    fn pan(&mut self, req: &Value) -> Reply {
        self.align();
        let (t, i) = self.pane(req)?;
        let view = t.panes[i].view;
        let by = |points: &str, part: &str, side: f64| number(req, points).or_else(|| number(req, part).map(|f| f * side)).unwrap_or(0.0);
        let delta = [by("dx", "fx", view[0]), by("dy", "fy", view[1])];
        for j in t.moved_by(i, flag(req, "alone")) {
            t.panes[j].pan(delta);
        }
        self.moved(i)
    }

    /// Centres a pane on a slide point and sets its magnification; linked panes follow.
    fn place(&mut self, req: &Value) -> Reply {
        if flag(req, "fit") {
            self.fit()?;
        }
        self.align();
        let (t, i) = self.pane(req)?;
        let alone = flag(req, "alone");
        // The magnification first: then one move on screen is the same distance on every slide.
        if let Some(mag) = number(req, "mag") {
            if !(mag.is_finite() && mag > 0.0) {
                return Err("mag must be more than 0".into());
            }
            let p = &t.panes[i];
            let objective = p.facts().objective.ok_or("the slide's objective is unknown")?;
            let (factor, middle) = (zoom_for_magnification(mag, SCALE, objective) / p.camera.zoom, p.middle());
            t.zoom(i, factor, middle, alone);
        }
        if let (Some(x), Some(y)) = (number(req, "x"), number(req, "y")) {
            let c = t.panes[i].camera;
            let delta = [(c.center[0] - x) * c.zoom, (c.center[1] - y) * c.zoom];
            for j in t.moved_by(i, alone) {
                t.panes[j].pan(delta);
            }
        }
        self.moved(i)
    }

    fn fit(&mut self) -> Reply {
        self.tab()?.panes.iter_mut().for_each(Pane::fit);
        self.align();
        Ok(json!({}))
    }

    fn link(&mut self, req: &Value) -> Reply {
        let t = self.tab()?;
        let on = req.get("on").and_then(Value::as_bool).unwrap_or(!t.linked);
        if on && !t.linked {
            t.linked = true;
            // A zoom by nothing brings the others to this pane's magnification.
            let (focus, middle) = (t.focus, t.panes[t.focus].middle());
            t.zoom(focus, 1.0, middle, false);
            self.align();
        } else {
            t.linked = on;
        }
        Ok(json!({ "linked": on }))
    }

    /// The reply to a move of pane `i` of the front tab.
    fn moved(&self, i: usize) -> Reply {
        Ok(json!({ "pane": self.pane_json(&self.tabs[self.front].panes[i]) }))
    }

    fn adjustment(&self, path: &Path) -> Adjust {
        self.adjust.get(path).copied().unwrap_or_default()
    }

    fn adjust(&mut self, req: &Value) -> Reply {
        let (t, i) = self.pane(req)?;
        let path = t.panes[i].path.clone();
        let mut a = if flag(req, "reset") { Adjust::NONE } else { self.adjustment(&path) };
        for (key, field) in [("brightness", &mut a.brightness), ("contrast", &mut a.contrast), ("gamma", &mut a.gamma), ("saturation", &mut a.saturation)] {
            if let Some(v) = number(req, key) {
                *field = v as f32;
            }
        }
        let a = a.clamped();
        let case = self.locate(&path).filter(|_| flag(req, "case"));
        let slides = match case {
            Some((c, _)) => self.library.as_ref().expect("located in it").cases[c].slides.iter().map(|e| e.path.clone()).collect(),
            None => vec![path],
        };
        let n = slides.len();
        self.adjust.extend(slides.into_iter().map(|p| (p, a)));
        Ok(json!({ "adjust": adjust_json(a), "slides": n }))
    }

    // ---- Figures -------------------------------------------------------------------------------

    fn measure(&mut self, req: &Value) -> Reply {
        let (t, i) = self.pane(req)?;
        let (a, b) = ends(req).ok_or("measure needs {from: [x, y], to: [x, y]}")?;
        t.panes[i].ruler = Some([a, b]);
        let (um, px) = length(&t.panes[i], [a, b]);
        Ok(json!({ "microns": um, "pixels": px, "calibrated": um.is_some() }))
    }

    fn count_cells(&mut self, req: &Value) -> Reply {
        let (t, i) = self.pane(req)?;
        let (a, b) = ends(req).ok_or("count_cells needs {from: [x, y], to: [x, y]}")?;
        let p = &mut t.panes[i];
        let job = Job::new(p.slide.clone(), [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])])?;
        let asked = Arc::new(());
        let (tally, outlines) = job.run(&Arc::downgrade(&asked))?;
        p.cells = Some((job.region(), tally, outlines));
        Ok(json!({ "cells": tally.json(), "region": job.region() }))
    }

    // ---- Images --------------------------------------------------------------------------------

    fn export(&mut self, req: &Value) -> Reply {
        let path = text(req, "path").ok_or("export needs {path}")?;
        let (_, i) = self.pane(req)?;
        let p = &self.tabs[self.front].panes[i];
        let side = p.view[0].max(p.view[1]);
        let k = number(req, "max_side").filter(|m| *m > 0.0).map_or(1.0, |m| (m / side).min(1.0));
        save(Path::new(path), &p.render(k, self.adjustment(&p.path))?)
    }

    /// The front tab's panes side by side, with the counted cells outlined.
    fn screenshot(&mut self, req: &Value) -> Reply {
        let path = text(req, "path").ok_or("screenshot needs {path}")?;
        let width = self.tab()?.width();
        let mut img = RgbaImage::filled(width, HEIGHT, GAP_COLOR);
        let mut x = 0;
        for p in &self.tabs[self.front].panes {
            let mut view = p.render(1.0, self.adjustment(&p.path))?;
            p.outline(&mut view);
            img.blit(&view, x, 0);
            x += view.width + GAP;
        }
        if let Some(k) = number(req, "max_side").filter(|m| *m > 0.0).map(|m| m / width as f64).filter(|k| *k < 1.0) {
            let px = |v: u32| ((v as f64 * k).round() as u32).max(1);
            img = img.resize_area(px(width), px(HEIGHT));
        }
        save(Path::new(path), &img)
    }

    /// Waits for the front tab's slides to have all their levels.
    fn wait(&mut self, req: &Value) -> Value {
        let due = Instant::now() + Duration::from_millis(req.get("timeout_ms").and_then(Value::as_u64).unwrap_or(30_000));
        loop {
            let panes = || self.tabs.get(self.front).into_iter().flat_map(|t| &t.panes);
            let building: Vec<String> = panes().filter_map(|p| Some(format!("{} {:.0}%", file_name(&p.path), p.building()? * 100.0))).collect();
            let failed: Vec<String> = panes().filter_map(|p| Some(format!("{}: {}", file_name(&p.path), p.failure()?))).collect();
            if building.is_empty() || Instant::now() >= due {
                self.align();
                let reason = if !building.is_empty() {
                    Some(format!("building the zoomed-out levels of {} (first open of a single-level slide); full resolution is readable now, wait again for the overview", building.join(", ")))
                } else if !failed.is_empty() {
                    Some(format!("the zoomed-out levels couldn't be built: {}", failed.join("; ")))
                } else {
                    None
                };
                return json!({ "settled": reason.is_none(), "reason": reason, "state": self.state() });
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }

    // ---- State ---------------------------------------------------------------------------------

    fn state(&self) -> Value {
        let slide = |e: &wsi_library::SlideEntry| json!({ "path": e.path, "stain": e.name.stain, "note": e.name.note, "block": e.name.block });
        let library = self.library.as_ref().map(|l| {
            let cases: Vec<Value> = l.cases.iter().map(|c| json!({ "name": c.name, "slides": c.slides.iter().map(slide).collect::<Vec<_>>() })).collect();
            json!({ "root": l.root, "cases": cases })
        });
        let tab = |(i, t): (usize, &Tab)| json!({ "tab": i + 1, "linked": t.linked, "focus": t.focus, "panes": t.panes.iter().map(|p| self.pane_json(p)).collect::<Vec<_>>() });
        json!({
            "window": false,
            "front": if self.tabs.is_empty() { 0 } else { self.front + 1 },
            "library": library,
            "tabs": self.tabs.iter().enumerate().map(tab).collect::<Vec<_>>(),
        })
    }

    fn pane_json(&self, p: &Pane) -> Value {
        let entry = self.locate(&p.path).map(|(c, i)| &self.library.as_ref().expect("located in it").cases[c].slides[i]);
        let (w, h) = p.size();
        json!({
            "path": p.path,
            "stain": entry.map(|e| &e.name.stain),
            "note": entry.and_then(|e| e.name.note.as_ref()),
            "case": entry.and_then(|e| e.name.case.as_ref()),
            "size": [w, h],
            "center": p.camera.center,
            "visible": p.camera.visible(p.view),
            "zoom": p.camera.zoom,
            "magnification": p.magnification(),
            "digital_zoom": digital_zoom(p.camera.zoom, SCALE),
            "um_per_px": p.facts().mpp,
            "view": p.view,
            "building": p.building(),
            "error": p.failure(),
            "ruler_um": p.ruler.and_then(|r| length(p, r).0),
            "cells": p.cells.as_ref().map(|(region, tally, _)| { let mut v = tally.json(); v["region"] = json!(region); v }),
            "adjust": adjust_json(self.adjustment(&p.path)),
        })
    }
}

/// A line's length in microns (none when uncalibrated) and in slide pixels.
fn length(p: &Pane, [a, b]: [[f64; 2]; 2]) -> (Option<f64>, f64) {
    let px = (b[0] - a[0]).hypot(b[1] - a[1]);
    (p.facts().mpp.map(|m| px * m), px)
}

fn save(path: &Path, img: &RgbaImage) -> Reply {
    write_image(path, img).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({ "path": path, "width": img.width, "height": img.height }))
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

fn adjust_json(a: Adjust) -> Value {
    json!({ "brightness": a.brightness, "contrast": a.contrast, "gamma": a.gamma, "saturation": a.saturation })
}

fn text<'a>(req: &'a Value, key: &str) -> Option<&'a str> {
    req.get(key).and_then(Value::as_str)
}

fn number(req: &Value, key: &str) -> Option<f64> {
    req.get(key).and_then(Value::as_f64)
}

fn flag(req: &Value, key: &str) -> bool {
    req.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `from` and `to`, each `[x, y]`.
fn ends(req: &Value) -> Option<([f64; 2], [f64; 2])> {
    let at = |key: &str| {
        let a = req.get(key)?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
    };
    Some((at("from")?, at("to")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single-level TIFF slide of `w` x `h` tiles of 256 pixels at 0.25 µm a pixel, white with
    /// dark tissue on the tiles of `tissue` (`[x0, y0, x1, y1)`). Two tiles hold all its pixels.
    fn slide(path: &Path, w: u32, h: u32, tissue: [u32; 4]) {
        let n = w * h;
        let tile = 256 * 256 * 3u32;
        let (pixels, offsets) = (8u32, 8 + 2 * tile);
        let (counts, bits) = (offsets + 4 * n, offsets + 8 * n);
        let (res, ifd) = (bits + 8, bits + 16);
        let mut f = Vec::new();
        f.extend(b"II\x2a\0");
        f.extend(ifd.to_le_bytes());
        f.extend(std::iter::repeat_n(250u8, tile as usize));
        f.extend([150u8, 70, 130].repeat(256 * 256));
        for i in 0..n {
            let (x, y) = (i % w, i / w);
            let dark = (tissue[0]..tissue[2]).contains(&x) && (tissue[1]..tissue[3]).contains(&y);
            f.extend((pixels + if dark { tile } else { 0 }).to_le_bytes());
        }
        (0..n).for_each(|_| f.extend(tile.to_le_bytes()));
        [8u16, 8, 8, 0].iter().for_each(|b| f.extend(b.to_le_bytes()));
        // 40,000 pixels a centimetre.
        [40_000u32, 1].iter().for_each(|b| f.extend(b.to_le_bytes()));
        let (short, long, ratio) = (3u16, 4u16, 5u16);
        let tags = [
            (256u16, long, 1, w * 256), (257, long, 1, h * 256), (258, short, 3, bits), (259, short, 1, 1), (262, short, 1, 2), (277, short, 1, 3),
            (282, ratio, 1, res), (283, ratio, 1, res), (284, short, 1, 1), (296, short, 1, 3),
            (322, long, 1, 256), (323, long, 1, 256), (324, long, n, offsets), (325, long, n, counts),
        ];
        f.extend((tags.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in tags {
            f.extend(tag.to_le_bytes());
            f.extend(kind.to_le_bytes());
            f.extend(count.to_le_bytes());
            f.extend(value.to_le_bytes());
        }
        f.extend(0u32.to_le_bytes());
        std::fs::write(path, f).unwrap();
    }

    /// A folder of one case with two slides, the tissue of the second further right and down,
    /// and a desk on it; removed at the end.
    struct Bench {
        root: PathBuf,
        desk: Desk,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let root = std::env::temp_dir().join(format!("eosin-desk-{name}-{}", std::process::id()));
            let case = root.join("slides/AB-1001");
            std::fs::create_dir_all(&case).unwrap();
            slide(&case.join("AB-1001-HE.tiff"), 64, 48, [4, 3, 8, 6]);
            slide(&case.join("AB-1001-Ki67.tiff"), 64, 48, [6, 5, 10, 8]);
            let mut b = Bench { desk: Desk::new(root.join("cache")), root };
            b.ok(json!({ "cmd": "library", "path": b.root.join("slides") }));
            b
        }

        fn ok(&mut self, req: Value) -> Value {
            let r = self.desk.handle(&req);
            assert_eq!(r["ok"], true, "{req}: {r}");
            r
        }

        fn error(&mut self, req: Value) -> String {
            let r = self.desk.handle(&req);
            assert_eq!(r["ok"], false, "{req}: {r}");
            r["error"].as_str().unwrap().to_string()
        }

        fn open(&mut self, names: &[&str]) {
            self.ok(json!({ "cmd": "open", "paths": names }));
            let w = self.ok(json!({ "cmd": "wait" }));
            assert_eq!(w["settled"], true, "{w}");
        }

        fn panes(&mut self) -> Vec<Value> {
            let s = self.ok(json!({ "cmd": "state" }));
            s["tabs"][s["front"].as_u64().unwrap() as usize - 1]["panes"].as_array().unwrap().clone()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn near(v: &Value, want: [f64; 2]) {
        let at = [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()];
        assert!((at[0] - want[0]).abs() < 20.0 && (at[1] - want[1]).abs() < 20.0, "{at:?} is not {want:?}");
    }

    #[test]
    fn a_slide_opens_builds_and_shows_without_a_window() {
        let mut b = Bench::new("one");
        assert!(b.error(json!({ "cmd": "fit" })).contains("open_slides"));
        b.open(&["ab-1001-he"]);
        let p = &b.panes()[0];
        assert_eq!((p["size"].clone(), p["um_per_px"].as_f64()), (json!([16384, 12288]), Some(0.25)));

        let m = b.ok(json!({ "cmd": "view", "x": 1500.0, "y": 1100.0, "mag": 20.0 }));
        near(&m["pane"]["center"], [1500.0, 1100.0]);
        assert!((m["pane"]["magnification"].as_f64().unwrap() - 20.0).abs() < 1e-9);

        // The middle of the view is tissue: dark in the file it writes.
        let png = b.root.join("view.png");
        let e = b.ok(json!({ "cmd": "export", "path": png, "max_side": 512 }));
        assert_eq!((e["width"].clone(), e["height"].clone()), (json!(512), json!(384)));
        let img = b.desk.tabs[0].panes[0].render(0.5, Adjust::NONE).unwrap();
        assert_eq!(img.data[(192 * 512 + 256) * 4], 150);
        assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
        let jpg = b.root.join("view.jpg");
        b.ok(json!({ "cmd": "screenshot", "path": jpg }));
        assert!(std::fs::read(&jpg).unwrap().starts_with(&[0xff, 0xd8]));

        let m = b.ok(json!({ "cmd": "measure", "from": [0, 0], "to": [400, 300] }));
        assert_eq!(m["microns"], 125.0);
        assert_eq!(b.desk.cache_keys().len(), 1, "its cache entry is kept");
        assert!(b.error(json!({ "cmd": "tool", "tool": "ruler" })).contains("launch_viewer"));
    }

    #[test]
    fn linked_panes_line_up_by_tissue_and_move_together() {
        let mut b = Bench::new("two");
        b.open(&["AB-1001-HE", "AB-1001-Ki67"]);
        // The second slide's tissue lies 512 pixels further each way.
        b.ok(json!({ "cmd": "view", "x": 1500.0, "y": 1100.0, "mag": 20.0 }));
        let p = b.panes();
        near(&p[0]["center"], [1500.0, 1100.0]);
        near(&p[1]["center"], [2012.0, 1612.0]);
        assert_eq!(p[0]["zoom"], p[1]["zoom"]);

        b.ok(json!({ "cmd": "pan", "fx": -0.5, "pane": 1 }));
        let q = b.panes();
        let moved = |i: usize| q[i]["center"][0].as_f64().unwrap() - p[i]["center"][0].as_f64().unwrap();
        assert!(moved(0) > 100.0 && (moved(0) - moved(1)).abs() < 1e-6);

        b.ok(json!({ "cmd": "zoom", "factor": 2.0, "pane": 0, "alone": true }));
        let r = b.panes();
        assert_eq!(r[1]["zoom"], q[1]["zoom"]);
        b.ok(json!({ "cmd": "close_pane", "pane": 1 }));
        assert_eq!(b.panes()[0]["view"], json!([1024.0, 768.0]));
    }

    #[test]
    fn steps_tabs_and_handover_follow_the_library() {
        let mut b = Bench::new("steps");
        b.open(&["AB-1001-HE"]);
        b.ok(json!({ "cmd": "switch", "slide": 1 }));
        assert!(b.panes()[0]["path"].as_str().unwrap().ends_with("Ki67.tiff"));
        b.ok(json!({ "cmd": "add_pane" }));
        assert!(b.panes()[1]["path"].as_str().unwrap().ends_with("HE.tiff"));
        assert!(b.error(json!({ "cmd": "add_pane" })).contains("no other slide"));
        b.ok(json!({ "cmd": "open", "paths": ["AB-1001-HE"], "mag": 10.0, "x": 1000.0, "y": 900.0 }));

        let h = b.desk.handover();
        assert_eq!((h.tabs.len(), h.front), (2, 2));
        assert!(h.tabs[0].get("mag").is_none(), "a whole slide opens whole");
        near(&json!([h.tabs[1]["x"], h.tabs[1]["y"]]), [1000.0, 900.0]);

        b.ok(json!({ "cmd": "close", "tab": 1 }));
        b.ok(json!({ "cmd": "close" }));
        assert!(b.error(json!({ "cmd": "close" })).contains("no such tab"));
        assert!(b.desk.in_use(), "the library is still open");
        assert!(b.error(json!({ "cmd": "open", "paths": ["AB-9999"] })).contains("AB-9999"));
    }
}
