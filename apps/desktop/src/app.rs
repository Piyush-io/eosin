//! The app's state and what changes it: the library, the tabs and their panes, and the bridge
//! between the panes' cameras and the tile loader. No view code here (see `view`).

use crate::config::Config;
use crate::keymap::Command;
use crate::pane::{FLING_STOP, FLING_TAU, Pane, Start};
use crate::recent::Recent;
use crate::services::{Landed, Registry, Services};
use rune::{Pixels, Tx};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wsi_control::archive;
use wsi_library::Library;
use wsi_render::viewport::zoom_for_magnification;
use wsi_render::{Adjust, TileKey, TileLoader, ViewRequest};

/// The magnifications that have keys (1 to 5, until changed).
pub const MAG_KEYS: [f64; 5] = [2.5, 5.0, 10.0, 20.0, 40.0];
/// Panes a compare view holds at most.
pub const MAX_PANES: usize = 4;
/// The minimap's longer side, in points: a quarter of the pane's width, within these.
pub const MINIMAP_MAX: f64 = 150.0;
pub const MINIMAP_MIN: f64 = 48.0;

/// A thumbnail's state.
pub enum Thumb {
    Loading,
    Ready {
        whole: Pixels,
        /// A small square of its tissue, for the slide list.
        tile: Pixels,
    },
    /// The slide's pyramid isn't built yet: nothing cheap to show.
    Unbuilt,
    Failed(String),
}

/// What a primary drag does in a viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pan,
    Ruler,
    /// A drag draws a box, and the cells in it are counted.
    Count,
    /// A press drops a numbered mark.
    Mark,
    /// A drag draws a box.
    Box,
}

impl Tool {
    /// The tools in the toolbar's order.
    pub const ALL: [Tool; 5] = [Tool::Pan, Tool::Ruler, Tool::Count, Tool::Mark, Tool::Box];

    /// Whether this tool draws annotations (and so takes a colour).
    pub fn annotates(self) -> bool {
        matches!(self, Tool::Mark | Tool::Box)
    }

    /// Whether the tool is offered (the annotating ones go with Findings).
    pub fn available(self) -> bool {
        !self.annotates() || archive::FINDINGS
    }

    /// The tools offered, in the toolbar's order.
    pub fn shown() -> Vec<Tool> {
        Tool::ALL.into_iter().filter(|t| t.available()).collect()
    }
}

/// What the panel to the right of a viewer shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// The slide's facts, label and macro.
    Info,
    /// Brightness, contrast, gamma and saturation.
    Display,
    /// The slide's findings (marks, regions, measurements) and observations.
    Annotations,
    /// Questions about the case, answered with references (the diagnosis assistant).
    Ask,
}

impl Panel {
    pub const ALL: [Panel; 4] = [Panel::Info, Panel::Display, Panel::Annotations, Panel::Ask];

    /// Whether the panel is offered (not archived).
    pub fn available(self) -> bool {
        match self {
            Panel::Info | Panel::Display => true,
            Panel::Annotations => archive::FINDINGS,
            Panel::Ask => archive::ASK,
        }
    }

    /// The panels offered, in the tabs' order.
    pub fn shown() -> Vec<Panel> {
        Panel::ALL.into_iter().filter(|p| p.available()).collect()
    }

    pub fn title(self) -> &'static str {
        match self {
            Panel::Info => "Info",
            Panel::Display => "Display",
            Panel::Annotations => "Findings",
            Panel::Ask => "Ask",
        }
    }

    /// The command that opens it.
    pub fn command(self) -> Command {
        match self {
            Panel::Info => Command::Info,
            Panel::Display => Command::Display,
            Panel::Annotations => Command::Findings,
            Panel::Ask => Command::Ask,
        }
    }
}

/// The settings' pages, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Appearance,
    Shortcuts,
    About,
}

/// What the focused pane shows, for the capture and observations.
pub struct ViewNow {
    pub path: PathBuf,
    /// What of the slide shows, in level-0 pixels, inside the slide.
    pub viewport: wsi_capture::Viewport,
    pub mag: Option<f64>,
    /// Device pixels per level-0 pixel.
    pub zoom: f64,
    /// Where the magnification came from (`objective` or `mpp`).
    pub mag_from: Option<&'static str>,
}

pub struct ViewerTab {
    pub id: u64,
    pub panes: Vec<Pane>,
    pub focus: usize,
    /// Pan and zoom move every pane together (in microns, so slides scanned at different pixel
    /// sizes stay matched).
    pub linked: bool,
}

impl ViewerTab {
    pub fn focused(&self) -> &Pane {
        &self.panes[self.focus.min(self.panes.len() - 1)]
    }
    pub fn focused_mut(&mut self) -> &mut Pane {
        let i = self.focus.min(self.panes.len() - 1);
        &mut self.panes[i]
    }
}

/// Which tab is in front: the library, or a viewer tab by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    Library,
    Viewer(usize),
}

pub struct App {
    pub cfg: Config,
    pub library: Option<Library>,
    pub library_error: Option<String>,
    /// The library's selection: case and slide index.
    pub sel: (usize, usize),
    pub thumbs: HashMap<PathBuf, Thumb>,
    /// Each slide's tissue bounding box (fractions of the slide), from its thumbnail: linked
    /// panes line up by it.
    pub tissue: HashMap<PathBuf, [f64; 4]>,
    /// Slides ⌘-picked in the library, to compare.
    pub picked: Vec<PathBuf>,
    /// The info panel's label and macro images, by slide.
    pub associated: HashMap<PathBuf, Vec<(String, Pixels)>>,
    pub tabs: Vec<ViewerTab>,
    pub front: Front,
    pub tool: Tool,
    /// The colour new annotations take: an index into `annotations::PALETTE`.
    pub ink: usize,
    /// The panel to the right of a viewer, if open.
    pub panel: Option<Panel>,
    /// Display adjustments, by slide (absent: none).
    pub adjust: HashMap<PathBuf, Adjust>,
    pub show_rail: bool,
    pub show_debug: bool,
    /// What was chosen in the settings.
    pub prefs: crate::prefs::Store,
    /// The settings' page, while they are open (⌘,).
    pub settings: Option<SettingsPage>,
    /// What is searched for there.
    pub settings_search: rune::TextEdit,
    /// The command there that waits for new keys.
    pub rebinding: Option<crate::keys::Rebinding>,
    /// The keys that run each command.
    pub keymap: crate::keymap::Keymap,
    /// What ⌘\ hid (the slide list shown, the panel open), to bring back on the next ⌘\.
    pub hidden_sides: Option<(bool, Option<Panel>)>,
    pub loader: TileLoader,
    pub services: Services,
    /// The tiles on screen as Rune images, by key: the same handle (and GPU texture) from frame
    /// to frame while the tile stays.
    pub textures: HashMap<TileKey, crate::display::Texture>,
    /// Device pixels a point.
    pub scale: f64,
    /// Build progress last shown, in thousandths, by slide.
    pub progress: HashMap<PathBuf, u32>,
    /// A short message at the window's foot, and when it goes (`None` until shown).
    pub notice: Option<(String, Option<f64>)>,
    /// What was opened lately.
    pub recent: crate::recent::Store,
    /// Folders or slides from another app are held over the window.
    pub dropping: bool,
    /// Marks and annotations, by slide.
    pub annotations: crate::annotations::Store,
    /// What the pathologist said about each slide.
    pub observations: crate::observations::Store,
    /// The observation layer: the read's capture log and the steps made from it.
    pub layer: crate::layer::Layer,
    /// Push-to-talk through Hex.
    pub voice: crate::voice::Voice,
    pub copilot: crate::copilot::Copilot,
    /// New releases: checked, downloaded and installed on restart (`update`).
    pub updater: crate::update::Updater,
    /// The disk cache as the last housekeeping sweep left it, and what that sweep removed.
    pub disk_cache: Option<(wsi_slide::cache::Summary, wsi_slide::cache::Swept)>,
    /// The observation being typed in the Findings panel.
    pub note_draft: rune::TextEdit,
    /// Where an observation being dictated was begun: it is anchored there, not where the
    /// words arrive.
    pub dictated_at: Option<ViewNow>,
    /// Requests from agents and scripts (`control`).
    pub control: Arc<crate::services::Inbox<crate::control::Command>>,
    /// Whether agents may capture the screen, and the captures waiting for the reader to say.
    pub captures: crate::consent::Captures,
    /// `wait` requests: when they give up, and where the answer goes.
    /// Agents' `wait`s: when each runs out (wall clock), and where its answer goes.
    pub waits: Vec<(std::time::Instant, std::sync::mpsc::Sender<serde_json::Value>)>,
    /// Replies a later frame answers, with deadlines.
    pub pending: crate::control::Pending,
    next_id: u64,
    last_retry: f64,
    /// Frames drawn and when the count began, for the debug overlay's rate.
    pub frames: (u32, f64, f64),
}

impl App {
    pub fn new(cfg: Config) -> App {
        let registry = Registry::new(cfg.cache_root.clone());
        // A build takes the cores the tile workers leave; viewing stays first.
        let build_threads = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(2);
        let services = Services::new(registry, build_threads);
        let loader = TileLoader::new(cfg.threads, cfg.budget);
        let show_debug = cfg.debug;
        let mut app = App {
            cfg,
            library: None,
            library_error: None,
            sel: (0, 0),
            thumbs: HashMap::new(),
            tissue: HashMap::new(),
            picked: Vec::new(),
            associated: HashMap::new(),
            tabs: Vec::new(),
            front: Front::Library,
            tool: Tool::Pan,
            ink: 0,
            panel: None,
            adjust: HashMap::new(),
            show_rail: true,
            show_debug,
            prefs: crate::prefs::Store::open(crate::prefs::default_file()),
            settings: None,
            settings_search: rune::TextEdit::default(),
            rebinding: None,
            keymap: crate::keymap::Keymap::open(crate::keymap::default_file()),
            hidden_sides: None,
            loader,
            services,
            textures: HashMap::new(),
            scale: 2.0,
            progress: HashMap::new(),
            notice: None,
            recent: crate::recent::Store::open(crate::recent::default_file()),
            dropping: false,
            annotations: crate::annotations::Store::new(crate::annotations::default_dir()),
            observations: crate::observations::Store::new(crate::observations::default_dir()),
            layer: crate::layer::Layer::from_env(),
            voice: crate::voice::Voice::default(),
            copilot: crate::copilot::Copilot::from_env(),
            updater: crate::update::Updater::default(),
            disk_cache: None,
            note_draft: rune::TextEdit::default(),
            dictated_at: None,
            control: crate::services::Inbox::new(),
            captures: Default::default(),
            waits: Vec::new(),
            pending: Default::default(),
            next_id: 1,
            last_retry: 0.0,
            frames: (0, 0.0, 0.0),
        };
        if let Some(root) = app.cfg.library.clone() {
            app.load_library(&root);
        }
        app.want_recent_thumbs();
        app
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Shows a short message for a few seconds.
    pub fn notify(&mut self, msg: impl Into<String>) {
        self.notice = Some((msg.into(), None));
    }

    // ---- Library ---------------------------------------------------------------------------

    /// Opens a folder of cases, and keeps it in the Recent list when it has slides.
    pub fn open_library(&mut self, root: &Path) {
        self.load_library(root);
        if self.library_error.is_none() {
            self.recent.add(Recent::Folder(root.to_path_buf()));
        } else if let Some(why) = self.library_error.clone().filter(|_| !self.at_start()) {
            self.notify(why);
        }
    }

    fn load_library(&mut self, root: &Path) {
        match wsi_library::scan(root) {
            Ok(lib) => {
                self.library_error = (lib.slide_count() == 0).then(|| format!("No slides in {}", root.display()));
                self.thumbs.clear();
                for e in lib.slides() {
                    self.thumbs.insert(e.path.clone(), Thumb::Loading);
                    self.services.thumb(&e.path);
                }
                // Old cache entries of these slides get their record (in the background).
                self.services.adopt_cache(lib.slides().map(|e| e.path.clone()).collect());
                self.library = Some(lib);
                self.sel = (0, 0);
                self.front = Front::Library;
            }
            Err(e) => self.library_error = Some(format!("Couldn't read {}: {e}", root.display())),
        }
    }

    /// The library entry for a path: case and slide index.
    pub fn locate(&self, path: &Path) -> Option<(usize, usize)> {
        let lib = self.library.as_ref()?;
        lib.cases.iter().enumerate().find_map(|(c, case)| case.slides.iter().position(|e| e.path == path).map(|i| (c, i)))
    }

    pub fn entry(&self, at: (usize, usize)) -> Option<&wsi_library::SlideEntry> {
        self.library.as_ref()?.cases.get(at.0)?.slides.get(at.1)
    }

    /// Moves the library's selection by `dc` cases or `ds` slides (within the case).
    pub fn move_selection(&mut self, dc: isize, ds: isize) {
        let Some(lib) = &self.library else { return };
        if lib.cases.is_empty() {
            return;
        }
        let (mut c, mut i) = self.sel;
        if dc != 0 {
            c = (c as isize + dc).clamp(0, lib.cases.len() as isize - 1) as usize;
            i = 0;
        }
        let n = lib.cases[c].slides.len();
        if ds != 0 && n > 0 {
            i = (i as isize + ds).clamp(0, n as isize - 1) as usize;
        }
        self.sel = (c, i.min(n.saturating_sub(1)));
    }

    // ---- Tabs and panes --------------------------------------------------------------------

    pub fn tab(&self) -> Option<&ViewerTab> {
        match self.front {
            Front::Viewer(i) => self.tabs.get(i),
            Front::Library => None,
        }
    }

    pub fn tab_mut(&mut self) -> Option<&mut ViewerTab> {
        match self.front {
            Front::Viewer(i) => self.tabs.get_mut(i),
            Front::Library => None,
        }
    }

    fn new_pane(&mut self, path: &Path, start: Start) -> Pane {
        self.annotations.of(path);
        self.observations.of(path);
        let id = self.id();
        let mut p = Pane::new(id, path.to_path_buf(), start);
        match self.services.registry.get(path) {
            Some(o) => {
                p.slide = Some(o);
                p.opening = None;
            }
            None => self.services.open(path),
        }
        // A slide from outside the library (an agent's path) gets its thumbnail too: the minimap
        // and the tissue box that linked panes line up by come from it.
        self.want_thumb(path);
        p
    }

    /// Asks for a slide's thumbnail unless it was asked for before.
    pub fn want_thumb(&mut self, path: &Path) {
        if !self.thumbs.contains_key(path) {
            self.thumbs.insert(path.to_path_buf(), Thumb::Loading);
            self.services.thumb(path);
        }
    }

    /// Opens slides in a new tab: one, or several side by side, linked.
    pub fn open_tab(&mut self, paths: &[PathBuf], start: Start) {
        if paths.is_empty() {
            return;
        }
        let paths = &paths[..paths.len().min(MAX_PANES)];
        if paths.iter().all(|p| p.is_file()) {
            self.recent.add(Recent::Slides(paths.to_vec()));
        }
        let panes: Vec<Pane> = paths.iter().map(|p| self.new_pane(p, start)).collect();
        let id = self.id();
        self.tabs.push(ViewerTab { id, linked: panes.len() > 1, panes, focus: 0 });
        self.front = Front::Viewer(self.tabs.len() - 1);
        self.after_tab_change();
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        self.front = match self.front {
            Front::Viewer(f) if f > i => Front::Viewer(f - 1),
            Front::Viewer(f) if f == i => {
                if self.tabs.is_empty() {
                    Front::Library
                } else {
                    Front::Viewer(f.min(self.tabs.len() - 1))
                }
            }
            other => other,
        };
        self.after_tab_change();
    }

    /// Moves the tab at `from` to `to`; the one in front stays in front.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let front = self.tab().map(|t| t.id);
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        if let Some(i) = front.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
            self.front = Front::Viewer(i);
        }
    }

    pub fn show(&mut self, front: Front) {
        self.close_settings();
        self.front = front;
        self.after_tab_change();
    }

    fn after_tab_change(&mut self) {
        self.tool = Tool::Pan;
        if let Some(t) = self.tab() {
            let p = t.focused().path.clone();
            if let Some(at) = self.locate(&p) {
                self.sel = at;
            }
        }
        self.refresh();
        self.release_slides();
        self.queue_builds();
        self.want_associated();
        self.want_recent_thumbs();
    }

    /// Puts slide `path` in the focused pane, keeping the view where the slides line up.
    pub fn swap_slide(&mut self, path: &Path) {
        let scale = self.scale;
        let Some(t) = self.tab() else { return };
        let old = t.focused();
        if old.path == path {
            return;
        }
        // The new slide opens at the same physical place and magnification where both are
        // calibrated, else where the view sits as a fraction of the slide.
        let start = match (old.camera, old.size()) {
            (Some(c), Some(size)) => {
                let at = [c.center[0] / size.0 as f64, c.center[1] / size.1 as f64];
                match old.magnification(scale) {
                    Some(mag) => Start::Mag { mag, at },
                    None => Start::Fit,
                }
            }
            _ => Start::Fit,
        };
        let mut pane = self.new_pane(path, start);
        let t = self.tab_mut().expect("a viewer tab");
        pane.view = t.focused().view;
        *t.focused_mut() = pane;
        self.after_tab_change();
    }

    /// The focused pane's next or previous slide in its case (`ds`), or the first slide of the
    /// next or previous case (`dc`).
    pub fn step_slide(&mut self, dc: isize, ds: isize) {
        if self.select_focused() {
            self.move_selection(dc, ds);
            self.show_selection();
        }
    }

    /// Shows the first or last (`last`) slide of the focused pane's case in that pane.
    pub fn step_to_end(&mut self, last: bool) {
        if self.select_focused() {
            self.select_end(last);
            self.show_selection();
        }
    }

    /// Selects the focused pane's slide in the library; false when it isn't in it.
    fn select_focused(&mut self) -> bool {
        let Some(at) = self.tab().and_then(|t| self.locate(&t.focused().path)) else { return false };
        self.sel = at;
        true
    }

    /// Puts the selected slide in the focused pane.
    fn show_selection(&mut self) {
        if let Some(e) = self.entry(self.sel).map(|e| e.path.clone()) {
            self.swap_slide(&e);
        }
    }

    /// Selects the selected case's first or last (`last`) slide.
    pub fn select_end(&mut self, last: bool) {
        let n = self.library.as_ref().and_then(|l| l.cases.get(self.sel.0)).map_or(0, |c| c.slides.len());
        if n > 0 {
            self.sel.1 = if last { n - 1 } else { 0 };
        }
    }

    /// Opens a slide alone, or brings forward the tab that already shows just it.
    pub fn open_slide(&mut self, path: &Path) {
        match self.tabs.iter().position(|t| t.panes.len() == 1 && t.panes[0].path == path) {
            Some(i) => self.show(Front::Viewer(i)),
            None => self.open_tab(&[path.to_path_buf()], Start::Fit),
        }
    }

    /// Brings forward the tab at `place` along the strip (0 is the library), or the last tab
    /// for `None`; a place past the end does nothing.
    pub fn show_place(&mut self, place: Option<usize>) {
        let place = place.unwrap_or(self.tabs.len());
        match place {
            0 => self.show(Front::Library),
            n if n <= self.tabs.len() => self.show(Front::Viewer(n - 1)),
            _ => {}
        }
    }

    /// Brings forward the next tab along the strip, or the previous (`back`), wrapping round.
    pub fn cycle_tab(&mut self, back: bool) {
        let n = self.tabs.len() + 1;
        let at = match self.front {
            Front::Library => 0,
            Front::Viewer(i) => i + 1,
        };
        self.show_place(Some(if back { (at + n - 1) % n } else { (at + 1) % n }));
    }

    /// Adds a pane to the front tab: the next slide of the focused one's case not already shown.
    pub fn add_pane(&mut self) {
        let Some(t) = self.tab() else { return };
        if t.panes.len() >= MAX_PANES {
            return;
        }
        let shown: HashSet<PathBuf> = t.panes.iter().map(|p| p.path.clone()).collect();
        let Some((c, i)) = self.locate(&t.focused().path) else { return };
        let Some(lib) = &self.library else { return };
        let slides = &lib.cases[c].slides;
        let Some(next) = (1..slides.len()).map(|k| &slides[(i + k) % slides.len()]).find(|e| !shown.contains(&e.path)).map(|e| e.path.clone()) else { return };
        self.add_pane_with(&next);
    }

    pub fn add_pane_with(&mut self, path: &Path) {
        let scale = self.scale;
        let Some(t) = self.tab() else { return };
        if t.panes.len() >= MAX_PANES {
            return;
        }
        let f = t.focused();
        let start = match (f.camera, f.size(), f.magnification(scale)) {
            (Some(c), Some(size), Some(mag)) => Start::Mag { mag, at: [c.center[0] / size.0 as f64, c.center[1] / size.1 as f64] },
            _ => Start::Fit,
        };
        let pane = self.new_pane(path, start);
        let t = self.tab_mut().expect("a viewer tab");
        t.panes.push(pane);
        t.focus = t.panes.len() - 1;
        t.linked = true;
        // The panes share the width: each places its camera again at its new size.
        for p in &mut t.panes {
            if let Some(c) = p.camera.take() {
                p.start = Start::Camera(c);
            }
            p.view = [0.0, 0.0];
        }
        self.after_tab_change();
    }

    pub fn close_pane(&mut self, i: usize) {
        let Some(t) = self.tab_mut() else { return };
        if t.panes.len() <= 1 || i >= t.panes.len() {
            return;
        }
        t.panes.remove(i);
        t.focus = t.focus.min(t.panes.len() - 1);
        for p in &mut t.panes {
            if let Some(c) = p.camera.take() {
                p.start = Start::Camera(c);
            }
            p.view = [0.0, 0.0];
        }
        self.after_tab_change();
    }

    // ---- Cameras ---------------------------------------------------------------------------

    /// The panes a camera change on pane `i` moves: every pane when linked (unless `alone`).
    fn targets(&self, i: usize, alone: bool) -> Vec<usize> {
        match self.tab() {
            Some(t) if t.linked && !alone => (0..t.panes.len()).collect(),
            Some(_) => vec![i],
            None => Vec::new(),
        }
    }

    pub fn pan(&mut self, i: usize, delta: [f64; 2], alone: bool) {
        let scale = self.scale;
        let targets = self.targets(i, alone);
        let Some(t) = self.tab_mut() else { return };
        for j in targets {
            t.panes[j].pan(delta, scale);
        }
    }

    /// Zooms pane `i` about `anchor` (its view points); linked panes (unless `alone`) take its
    /// microns a point, each about the same point of its own view (see [`crate::link`]).
    pub fn zoom(&mut self, i: usize, factor: f64, anchor: [f64; 2], alone: bool) {
        let scale = self.scale;
        let Some(t) = self.tab_mut() else { return };
        let linked = t.linked && !alone;
        crate::link::zoom(&mut t.panes, i, factor, anchor, linked, scale, Pane::facts);
    }

    /// Matches the other panes' microns a point to pane `from`'s, when the tab is linked.
    pub fn sync_zoom(&mut self, from: usize) {
        let scale = self.scale;
        let Some(t) = self.tab_mut() else { return };
        if t.linked {
            crate::link::match_to(&mut t.panes, from, scale, Pane::facts);
        }
    }

    /// Key 1–5: a magnification on the focused pane (and the linked ones).
    pub fn magnify_to(&mut self, mag: f64) {
        let scale = self.scale;
        let Some(t) = self.tab_mut() else { return };
        let f = t.focus;
        let p = t.focused_mut();
        let Some(objective) = p.objective() else { return };
        p.set_zoom(zoom_for_magnification(mag, scale, objective), scale);
        if t.linked {
            self.sync_zoom(f);
        }
    }

    /// Centres pane `i` (and the linked panes, by the same move) on a point given as a fraction
    /// of its slide.
    pub fn center_on(&mut self, i: usize, at: [f64; 2]) {
        let Some(p) = self.tab().and_then(|t| t.panes.get(i)) else { return };
        let (Some(c), Some(size)) = (p.camera, p.size()) else { return };
        let target = [at[0] * size.0 as f64, at[1] * size.1 as f64];
        let delta = [(c.center[0] - target[0]) * c.zoom, (c.center[1] - target[1]) * c.zoom];
        self.pan(i, delta, false);
    }

    /// Fits the front tab: every pane shows its whole slide, linked or not (see
    /// [`crate::link::fit`]).
    pub fn fit(&mut self) {
        let scale = self.scale;
        let Some(t) = self.tab_mut() else { return };
        crate::link::fit(&mut t.panes, scale, Pane::facts);
    }

    /// Picks `tool`, or goes back to panning if it's already picked.
    pub fn toggle_tool(&mut self, tool: Tool) {
        if tool.available() {
            self.tool = if self.tool == tool { Tool::Pan } else { tool };
        }
    }

    /// Clears the measurement and the cell count on every pane of the front tab; whether there was
    /// one.
    pub fn clear_figures(&mut self) -> bool {
        let Some(t) = self.tab_mut() else { return false };
        let mut had = false;
        for p in &mut t.panes {
            had |= p.ruler.take().is_some() | p.cells.take().is_some();
        }
        had
    }

    /// Opens `panel`, or closes it if it's open.
    /// Hides the slide list and the panel together, leaving the slide alone in the frame. With
    /// neither shown, brings back what the last hide hid (else the slide list).
    pub fn toggle_sides(&mut self) {
        let listed = self.has_list();
        if (self.show_rail && listed) || self.panel.is_some() {
            self.hidden_sides = Some((self.show_rail, self.panel));
            self.show_rail &= !listed;
            self.panel = None;
        } else {
            let (rail, panel) = self.hidden_sides.take().unwrap_or((true, None));
            self.show_rail = rail;
            if let Some(p) = panel {
                self.open_panel(p);
            }
        }
    }

    pub fn toggle_panel(&mut self, panel: Panel) {
        if panel.available() {
            self.panel = if self.panel == Some(panel) { None } else { Some(panel) };
            self.want_associated();
        }
    }

    /// Opens `panel` (it stays open if it was).
    pub fn open_panel(&mut self, panel: Panel) {
        if panel.available() {
            self.panel = Some(panel);
            self.want_associated();
        }
    }

    /// A slide's display adjustment.
    pub fn adjustment(&self, path: &Path) -> Adjust {
        self.adjust.get(path).copied().unwrap_or_default()
    }

    /// Sets a slide's display adjustment (kept in range; none forgets it).
    pub fn set_adjustment(&mut self, path: &Path, a: Adjust) {
        let a = a.clamped();
        if a.is_none() {
            self.adjust.remove(path);
        } else {
            self.adjust.insert(path.to_path_buf(), a);
        }
    }

    /// Whether there is anything to choose from down the left: a slide on its own has no list.
    pub fn has_list(&self) -> bool {
        match self.front {
            Front::Library => true,
            Front::Viewer(i) => self.tabs[i].panes.len() > 1 || self.case_of(&self.tabs[i].focused().path).len() > 1,
        }
    }

    /// Hides the list or brings it back, where there is one.
    pub fn toggle_list(&mut self) {
        if self.has_list() {
            self.show_rail = !self.show_rail;
        }
    }

    /// The slides of `path`'s case in the library (just `path` when it isn't in one).
    pub fn case_of(&self, path: &Path) -> Vec<PathBuf> {
        self.locate(path)
            .and_then(|(c, _)| self.library.as_ref()?.cases.get(c))
            .map_or_else(|| vec![path.to_path_buf()], |case| case.slides.iter().map(|e| e.path.clone()).collect())
    }

    /// Gives every slide of `path`'s case the adjustment `a`; returns how many slides.
    pub fn set_case_adjustment(&mut self, path: &Path, a: Adjust) -> usize {
        let paths = self.case_of(path);
        for p in &paths {
            self.set_adjustment(p, a);
        }
        paths.len()
    }

    /// The info panel's label and macro images for the focused slide, asked for once.
    pub fn want_associated(&mut self) {
        if self.panel != Some(Panel::Info) {
            return;
        }
        let Some(path) = self.tab().map(|t| t.focused().path.clone()) else { return };
        if !self.associated.contains_key(&path) {
            self.services.associated(&path);
        }
    }

    pub fn toggle_link(&mut self) {
        let Some(t) = self.tab_mut() else { return };
        t.linked = !t.linked;
        let f = t.focus;
        if t.linked {
            self.sync_zoom(f);
            self.align_linked(f);
        }
    }

    /// Lines the front tab's linked panes up with pane `from` by their tissue: each looks at the
    /// same place relative to its own slide's tissue box (scanners put the tissue at different
    /// level-0 offsets). Panes whose tissue box isn't known yet keep their view.
    pub fn align_linked(&mut self, from: usize) {
        let scale = self.scale;
        let Some(t) = self.tabs.get(match self.front {
            Front::Viewer(i) => i,
            Front::Library => return,
        }) else {
            return;
        };
        if !t.linked {
            return;
        }
        let Some(src) = t.panes.get(from) else { return };
        let (Some(c), Some(size), Some(&src_box)) = (src.camera, src.size(), self.tissue.get(&src.path)) else { return };
        let moves: Vec<(usize, [f64; 2])> = t
            .panes
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != from)
            .filter_map(|(j, p)| {
                let (to_size, to_box) = (p.size()?, self.tissue.get(&p.path)?);
                Some((j, wsi_render::tissue::aligned_center(c.center, size, src_box, to_size, *to_box)))
            })
            .collect();
        let Some(t) = self.tab_mut() else { return };
        for (j, centre) in moves {
            t.panes[j].center_at(centre, scale);
        }
    }

    /// Lines up the front tab's linked panes while the focused one isn't zoomed in: a camera
    /// placed, a slide opened or a tissue box landed late never moves a view the reader is
    /// working in. (Only the focused pane counts: the others take its microns a point, which
    /// can be past their own fit.)
    fn align_unread(&mut self) {
        let Some(t) = self.tab() else { return };
        if t.linked && t.panes.iter().all(|p| p.camera.is_some()) && t.focused().at_overview() {
            let f = t.focus;
            self.align_linked(f);
        }
    }

    /// Whether `path` is a slide in the front tab.
    fn on_screen(&self, path: &Path) -> bool {
        self.tab().is_some_and(|t| t.panes.iter().any(|p| p.path == path))
    }

    /// Advances any fling by `dt` seconds; whether one is still going.
    pub fn step_flings(&mut self, dt: f64) -> bool {
        let Front::Viewer(ti) = self.front else { return false };
        let mut going = false;
        let n = self.tabs[ti].panes.len();
        for i in 0..n {
            let Some(v) = self.tabs[ti].panes[i].fling else { continue };
            let decay = (-dt / FLING_TAU).exp();
            // The distance the decaying speed covers over `dt`, exactly.
            let k = FLING_TAU * (1.0 - decay);
            self.pan(i, [v[0] * k, v[1] * k], false);
            let v = [v[0] * decay, v[1] * decay];
            let fast = (v[0] * v[0] + v[1] * v[1]).sqrt() > FLING_STOP;
            self.tabs[ti].panes[i].fling = fast.then_some(v);
            going |= fast;
        }
        going
    }

    // ---- Tiles -----------------------------------------------------------------------------

    /// Places cameras that can be placed, plans the front tab's panes, asks the loader for their
    /// tiles, and moves the live transforms. Returns whether what's drawn changed (the view must
    /// be rebuilt); otherwise only the live values moved.
    pub fn refresh(&mut self) -> bool {
        let scale = self.scale;
        let Front::Viewer(ti) = self.front else {
            // Nothing on screen wants tiles: an empty request drops the queue.
            self.loader.request(Vec::new(), HashSet::new());
            return !self.textures.is_empty() && {
                self.textures.clear();
                true
            };
        };
        let mut changed = false;
        for p in &mut self.tabs[ti].panes {
            changed |= p.place(scale);
        }
        if changed {
            // A pane just got its camera: linked panes take the focused pane's microns a point,
            // and line up once all have one.
            let f = self.tabs[ti].focus;
            self.sync_zoom(f);
            self.align_unread();
        }
        let tab = &mut self.tabs[ti];
        let mut requests = Vec::new();
        let mut which = Vec::new();
        for (i, p) in tab.panes.iter_mut().enumerate() {
            let (Some(o), Some(camera)) = (&p.slide, p.camera) else { continue };
            let ws = p.world_scale(scale);
            if ws != p.ws {
                p.ws = ws;
                changed = true;
            }
            requests.push(ViewRequest { slide: o.id, source: o.source(), camera, view: p.view, scale });
            which.push(i);
        }
        let plans = wsi_render::plan(&requests, &self.loader);
        for (plan, &i) in plans.into_iter().zip(&which) {
            let p = &mut tab.panes[i];
            let same = plan.level == p.plan.level
                && plan.draw.len() == p.plan.draw.len()
                && plan.draw.iter().zip(&p.plan.draw).all(|(a, b)| a.key == b.key && Arc::ptr_eq(&a.image, &b.image));
            changed |= !same;
            p.plan = plan;
        }
        // The tiles as textures, each with its slide's adjustment; a new adjustment is a change.
        let wants: Vec<crate::display::Want> = which
            .iter()
            .flat_map(|&i| {
                let p = &tab.panes[i];
                let adjust = self.adjust.get(&p.path).copied().unwrap_or_default();
                p.plan.draw.iter().map(move |d| crate::display::Want { key: d.key, image: &d.image, adjust })
            })
            .collect();
        let (textures, fresh) = crate::display::textures(&mut self.textures, &wants);
        changed |= fresh || !self.textures.is_empty();
        // Panes not drawn: no plan.
        for p in &mut tab.panes {
            if p.slide.is_none() || p.camera.is_none() {
                p.plan = Default::default();
            }
        }
        self.textures = textures;
        let mini = self.minimap_box_sizes();
        let tab = &self.tabs[ti];
        for (p, b) in tab.panes.iter().zip(mini) {
            p.sync_live(b, scale);
        }
        self.observe_view();
        changed
    }

    // ---- Observation layer -----------------------------------------------------------------

    /// The focused pane's view.
    pub fn view_now(&self) -> Option<ViewNow> {
        let p = self.tab()?.focused();
        let (c, size) = (p.camera?, p.size()?);
        let viewport = wsi_capture::Viewport::from_corners(c.visible(p.view)).clipped(size.0 as f64, size.1 as f64);
        let mag_from = p.slide.as_ref().and_then(|o| o.slide_info().objective_source).map(|_| "objective").or(p.mpp().map(|_| "mpp"));
        Some(ViewNow { path: p.path.clone(), viewport, mag: p.magnification(self.scale), zoom: c.zoom * self.scale, mag_from })
    }

    /// Tells the capture what is shown.
    fn observe_view(&mut self) {
        if !self.layer.recording() {
            return;
        }
        let Some(ViewNow { path, viewport, mag, zoom, mag_from }) = self.view_now() else { return };
        let now = self.layer.now_ms();
        let frame = crate::layer::frame_ref(&path);
        if let Some(info) = self.services.registry.get(&path).map(|o| o.slide_info().clone()) {
            self.layer.recorder.open_frame(now, &frame, info.width, info.height, info.objective, info.mpp_mean());
        }
        self.layer.recorder.view(now, &frame, viewport, mag, zoom, mag_from);
    }

    /// A slide's read so far: its steps and summary (none until it opened).
    pub fn read_of(&mut self, path: &Path) -> Option<(Vec<wsi_capture::Step>, wsi_capture::Summary)> {
        let i = self.services.registry.get(path)?.slide_info().clone();
        let (steps, summary) = self.layer.read(path, (i.width, i.height));
        Some((steps.to_vec(), summary.clone()))
    }

    /// Records an observation at the focused view; it goes in the slide's notes and the log.
    pub fn observe(&mut self, text: &str, said: crate::observations::Said) -> Result<crate::observations::Observation, String> {
        let at = self.view_now().ok_or("open a slide first")?;
        self.observe_at(at, text, said)
    }

    /// Records an observation made at `at` (a dictation's is where its key went down).
    fn observe_at(&mut self, at: ViewNow, text: &str, said: crate::observations::Said) -> Result<crate::observations::Observation, String> {
        let ViewNow { path, viewport, mag, .. } = at;
        let o = self.observations.add(&path, text, said, viewport, mag)?;
        self.layer.record("note", Some(&path), Some(viewport), mag, Some(serde_json::json!({ "observation_id": o.id, "said": said.label(), "text": o.text })));
        Ok(o)
    }

    /// Asks the copilot about the case on screen.
    pub fn ask_copilot(&mut self, text: &str, said: crate::observations::Said) -> Result<u64, String> {
        let (case, slide, context) = crate::copilot::context(self).ok_or("open a slide first")?;
        let id = self.copilot.ask(&case, slide.clone(), text, said, context)?;
        self.layer.record("copilot_ask", Some(&slide), None, None, Some(serde_json::json!({ "question_id": id, "said": said.label(), "text": text.trim() })));
        Ok(id)
    }

    /// A finding was drawn: the capture notes what and where.
    pub fn finding_added(&mut self, path: &Path, a: &crate::annotations::Annotation) {
        self.layer.record("geometry", Some(path), Some(a.extent(0.0)), None, Some(serde_json::json!({ "region_id": a.id, "shape": a.kind, "label": a.label })));
    }

    /// Words from Hex: a question for the copilot, or an observation.
    pub fn heard(&mut self, d: crate::voice::Dictation) {
        use crate::voice::{Heard, Purpose};
        let words = match d.heard {
            Heard::Words(w) => w,
            Heard::Silence => return self.notify("Hex heard nothing"),
            Heard::Failed(why) => return self.notify(why),
        };
        let said = crate::observations::Said::Dictated;
        match d.purpose {
            Purpose::Ask => {
                if let Err(e) = self.ask_copilot(&words, said) {
                    self.notify(e);
                }
            }
            Purpose::Observe => match self.dictated_at.take().ok_or_else(|| "open a slide first".to_string()).and_then(|at| self.observe_at(at, &words, said)) {
                Ok(o) => self.notify(format!("Observation {} saved", o.id)),
                Err(e) => self.notify(e),
            },
        }
    }

    /// Shows `viewport` of slide `path` (level-0 pixels), framed with a margin: in the pane that
    /// has the slide, else in the focused pane.
    pub fn show_region(&mut self, path: &Path, viewport: wsi_capture::Viewport) {
        let scale = self.scale;
        let Some(t) = self.tab() else { return };
        let view = t.focused().view;
        let [cx, cy] = viewport.center();
        let fit = (view[0] / viewport.w.max(1.0)).min(view[1] / viewport.h.max(1.0)) * 0.9;
        let camera = wsi_render::Camera { center: [cx, cy], zoom: fit.max(f64::MIN_POSITIVE) };
        match t.panes.iter().position(|p| p.path == path) {
            Some(i) => {
                let Some(size) = t.panes[i].size() else { return };
                let t = self.tab_mut().expect("a viewer tab");
                t.focus = i;
                t.panes[i].set_zoom(camera.zoom, scale);
                if t.linked {
                    self.sync_zoom(i);
                }
                self.center_on(i, [cx / size.0 as f64, cy / size.1 as f64]);
            }
            None => {
                self.swap_slide(path);
                // Placed afresh on the region, whether the slide was open already or opens now.
                if let Some(p) = self.tab_mut().map(|t| t.focused_mut()) {
                    p.start = Start::Camera(camera);
                    p.camera = None;
                }
            }
        }
        self.refresh();
    }

    /// Shows what a copilot source points at.
    pub fn show_source(&mut self, source: &crate::copilot::Source) {
        use crate::copilot::Source;
        // A marked point is shown with about 270 µm (at 40x) around it.
        const POINT_ROOM: f64 = 1024.0;
        let region = match source {
            Source::Region { viewport, .. } => Some(*viewport),
            Source::Observation { slide, id } => self.observations.of(slide).iter().find(|o| o.id == *id).map(|o| o.viewport),
            Source::Step { slide, id } => self.read_of(slide).and_then(|(steps, _)| steps.into_iter().find(|s| s.id == *id)).map(|s| s.viewport),
            Source::Finding { slide, id } => self.annotations.of(slide).iter().find(|a| a.id == *id).map(|a| a.extent(POINT_ROOM)),
        };
        match region {
            Some(r) => self.show_region(source.slide(), r),
            None => self.notify("That source is no longer on the slide"),
        }
    }

    /// Resolves a slide of the focused case by path, file name or stain label.
    pub fn case_slide(&self, name: &str) -> Option<PathBuf> {
        let focused = self.tab()?.focused().path.clone();
        resolve_slide(&self.case_slide_names(&focused), name)
    }

    /// The slides of `path`'s case, each with its stain label.
    fn case_slide_names(&self, path: &Path) -> Vec<(PathBuf, String)> {
        self.case_of(path).into_iter().map(|p| {
            let label = self.locate(&p).and_then(|at| self.entry(at)).map(|e| e.name.label()).unwrap_or_default();
            (p, label)
        }).collect()
    }

    /// The slides an answer to the question waiting may name: those of the case it was asked
    /// about, whatever is in front now.
    fn asked_case_slides(&self) -> Vec<(PathBuf, String)> {
        self.copilot.pending().map(|q| self.case_slide_names(&q.slide)).unwrap_or_default()
    }

    /// An agent's answer to question `id`; its sources may name the case's slides.
    pub fn answer_copilot(&mut self, id: u64, answer: crate::copilot::Answer) -> Result<(), String> {
        let slides = self.asked_case_slides();
        self.copilot.answer(id, answer, &|name| resolve_slide(&slides, name))
    }

    /// Answers a copilot command sent back; whether any came.
    fn take_copilot_replies(&mut self) -> bool {
        let slides = self.asked_case_slides();
        self.copilot.take_replies(&|name| resolve_slide(&slides, name))
    }

    /// Each front pane's minimap size, from its slide's aspect and the pane's size.
    fn minimap_box_sizes(&self) -> Vec<Option<[f64; 2]>> {
        let Some(t) = self.tab() else { return Vec::new() };
        t.panes.iter().map(|p| p.size().map(|size| minimap_size(size, p.view))).collect()
    }

    /// Closes slides no tab shows (keeping a few recent), and drops their tiles.
    fn release_slides(&mut self) {
        for id in self.services.registry.trim() {
            self.loader.forget_slide(id);
        }
    }

    /// Whether slides are prepared before they are opened (`WSI_PREBUILD=0` turns it off too).
    fn prepares(&self) -> bool {
        self.cfg.prebuild && self.prefs.get().prepare
    }

    /// Changes a choice of the settings, and does what it asks.
    pub fn choose(&mut self, change: impl FnOnce(&mut crate::prefs::Prefs)) {
        let before = self.prefs.get().clone();
        if let Err(e) = self.prefs.change(change) {
            self.notify(format!("Couldn't save the settings: {e}"));
        }
        self.updater.follow(self.prefs.get());
        if self.prefs.get().prepare == before.prepare {
            return;
        }
        if self.prepares() {
            for (path, _) in self.thumbs.iter().filter(|(_, t)| matches!(t, Thumb::Unbuilt)) {
                self.services.build(path, false);
            }
        } else {
            self.services.drop_builds();
            self.queue_builds();
        }
    }

    /// Queues builds: slides on screen first, then (when prebuilding) every unbuilt library slide.
    fn queue_builds(&mut self) {
        if let Some(t) = self.tab() {
            let shown: Vec<PathBuf> = t.panes.iter().filter(|p| p.slide.as_ref().is_some_and(|o| o.slide.needs_build())).map(|p| p.path.clone()).collect();
            for p in shown {
                self.services.build(&p, true);
            }
        }
    }

    // ---- Background results ----------------------------------------------------------------

    /// Takes what the services finished; whether the view changed.
    fn take_landed(&mut self) -> bool {
        let mut changed = false;
        for l in self.services.inbox.drain() {
            changed = true;
            match l {
                Landed::Opened { path, result } => {
                    let mut needs_build = false;
                    for t in &mut self.tabs {
                        for p in t.panes.iter_mut().filter(|p| p.path == path && p.slide.is_none()) {
                            p.opening = None;
                            match &result {
                                Ok(o) => {
                                    self.annotations.of(&path);
                                    needs_build |= o.slide.needs_build();
                                    p.slide = Some(o.clone());
                                    p.error = None;
                                }
                                Err(e) => p.error = Some(e.clone()),
                            }
                        }
                    }
                    if needs_build {
                        self.services.build(&path, true);
                    }
                    // A newly opened slide is calibrated: linked panes match its zoom.
                    if let Some(t) = self.tab()
                        && t.linked
                    {
                        let f = t.focus;
                        self.refresh();
                        self.sync_zoom(f);
                        self.align_unread();
                    }
                }
                Landed::Thumb { path, result, tissue } => {
                    if let Some(b) = tissue {
                        self.tissue.insert(path.clone(), b);
                        if self.on_screen(&path) {
                            self.align_unread();
                        }
                    }
                    let thumb = match result {
                        Ok(Some(p)) => Thumb::Ready { whole: crate::services::pixels(p.whole), tile: crate::services::pixels(p.tile) },
                        Ok(None) => {
                            if self.prepares() {
                                self.services.build(&path, false);
                            }
                            Thumb::Unbuilt
                        }
                        Err(e) => Thumb::Failed(e),
                    };
                    self.thumbs.insert(path, thumb);
                }
                Landed::Associated { path, images } => {
                    self.associated.insert(path, images.into_iter().map(|(n, img)| (n, crate::services::pixels(img))).collect());
                }
                Landed::Built { path, result } => {
                    self.progress.remove(&path);
                    match result {
                        Ok(_) => {
                            self.thumbs.insert(path.clone(), Thumb::Loading);
                            self.services.thumb(&path);
                            self.loader.retry_pending();
                        }
                        Err(e) => self.notify(format!("Couldn't build {}: {e}", path.file_name().map(|f| f.to_string_lossy()).unwrap_or_default())),
                    }
                }
                Landed::Cells(f) => crate::cells::land(self, f),
                Landed::Swept { summary, swept } => self.disk_cache = Some((summary, swept)),
                // An agent's export: it hears the result itself.
                Landed::Exported { quiet: true, .. } => {}
                Landed::Exported { path, result, .. } => match result {
                    Ok(()) => self.notify(format!("Exported {}", path.display())),
                    Err(e) => self.notify(format!("Couldn't export: {e}")),
                },
            }
        }
        changed
    }

    /// Build progress worth redrawing for (a tenth of a percent moved).
    fn take_progress(&mut self) -> bool {
        let Some(path) = self.services.building() else { return false };
        let Some(o) = self.services.registry.get(&path) else { return false };
        use wsi_slide::TileSource;
        let Some(p) = o.slide.build_progress() else { return false };
        let k = (p.fraction() * 1000.0) as u32;
        self.progress.insert(path, k) != Some(k)
    }

    /// The build fraction of a slide building now.
    pub fn build_fraction(&self, path: &Path) -> Option<f32> {
        self.progress.get(path).map(|k| *k as f32 / 1000.0)
    }

    /// Turns opens pending past [`crate::pane::OPEN_TIMEOUT`] into errors the reader and agents
    /// see (a late open still lands and clears it), and wakes for the next threshold. Whether
    /// the view changed.
    fn check_opening(&mut self, tx: &mut Tx) -> bool {
        use crate::pane::{OPEN_SLOW, OPEN_TIMEOUT, OPEN_TIMEOUT_ERROR, Opening, opening_after};
        let mut changed = false;
        let mut next: Option<std::time::Duration> = None;
        for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes) {
            let Some(since) = p.opening else { continue };
            let waited = since.elapsed();
            let due = match opening_after(waited) {
                Opening::TimedOut => {
                    if p.error.is_none() {
                        p.error = Some(OPEN_TIMEOUT_ERROR.into());
                        changed = true;
                    }
                    continue;
                }
                Opening::Slow => OPEN_TIMEOUT - waited,
                Opening::Quick => OPEN_SLOW - waited,
            };
            next = Some(next.map_or(due, |n| n.min(due)));
        }
        if let Some(d) = next {
            tx.wake_after(d);
        }
        changed
    }

    /// The front tab shows every tile it wants, no count is running and nothing is on its way (for `--settle`).
    pub fn settled(&self) -> bool {
        let opening = self.tabs.iter().flat_map(|t| &t.panes).any(|p| p.slide.is_none() && p.error.is_none());
        let thumbs = self.thumbs.values().any(|t| matches!(t, Thumb::Loading));
        let panes = self.tab().is_none_or(|t| t.panes.iter().all(|p| p.drawn() && !p.cells.as_ref().is_some_and(|c| c.counting())));
        let info = self.panel == Some(Panel::Info) && self.tab().is_some_and(|t| !self.associated.contains_key(&t.focused().path));
        !opening && !thumbs && !info && panes && self.loader.idle()
    }
}

/// The minimap's size for a slide in a pane `view` wide and high: the slide's aspect, its longer
/// side a quarter of the pane's width within `MINIMAP_MIN..=MINIMAP_MAX`, and no more than a
/// third of the pane's height.
pub fn minimap_size(size: (u64, u64), view: [f64; 2]) -> [f64; 2] {
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let side = (view[0] * 0.25).clamp(MINIMAP_MIN, MINIMAP_MAX);
    let k = (side / w.max(h)).min((view[1] / 3.0).max(MINIMAP_MIN) / h);
    [w * k, h * k]
}

// ---- Rune hooks --------------------------------------------------------------------------------

pub fn init() -> App {
    App::new(Config::from_env())
}

pub fn setup(s: &mut App, waker: rune::Waker) {
    let w = waker.clone();
    s.loader.set_notify(move || w());
    s.services.set_waker(waker.clone());
    s.voice.heard.set_waker(waker.clone());
    s.copilot.set_waker(waker.clone());
    s.updater.set_waker(waker.clone());
    s.control.set_waker(waker);
    crate::control::start(s.control.clone());
}

/// The window gained or lost focus: time away from the viewer isn't reading time. Leaving also
/// stops a held dictation (its key release would go to another app) and saves the log.
pub fn window_focus(s: &mut App, focused: bool, tx: &mut Tx) {
    s.updater.focused(focused);
    if s.layer.recording() {
        let now = s.layer.now_ms();
        s.layer.recorder.focus(now, focused);
    }
    if !focused {
        s.voice.release();
        if let Err(e) = s.layer.save(true) {
            s.notify(format!("Couldn't save the reading log: {e}"));
        }
    }
    tx.instant();
}

/// "Settings…" in the app menu.
pub fn show_settings(s: &mut App, tx: &mut Tx) {
    s.open_settings(SettingsPage::General, tx);
    tx.instant();
}

/// "Check for Updates…" in the app menu.
pub fn check_for_updates(s: &mut App, tx: &mut Tx) {
    if let Some(msg) = s.updater.check_now() {
        s.notify(msg);
    }
    tx.instant();
}

/// The `eosin` command beside this app, and where agents' settings are on this machine.
pub fn agent_machine() -> Option<wsi_agents::Machine> {
    let exe = std::env::current_exe().ok()?.with_file_name(format!("eosin{}", std::env::consts::EXE_SUFFIX));
    exe.is_file().then(|| wsi_agents::Machine::here(exe)).flatten()
}

/// "Set Up Agents…" in the app menu: what `eosin setup` does.
pub fn set_up_agents(s: &mut App, tx: &mut Tx) {
    let steps = agent_machine().map(|m| wsi_agents::setup(&m)).unwrap_or_default();
    s.notify(match steps.iter().find(|s| s.failed()) {
        Some(step) => format!("Couldn't set up agents. {step}"),
        None if steps.is_empty() => "This copy of Eosin has no `eosin` command beside it".into(),
        None => "Agents can use Eosin now. Restart them to pick it up".into(),
    });
    tx.instant();
}

/// The reader answered an agent's ask to capture the screen: the waiting captures run now, or
/// are told no. The answer holds for the session.
pub fn decide_captures(s: &mut App, allow: bool, tx: &mut Tx) {
    for cmd in s.captures.decide(allow) {
        crate::control::handle(s, cmd, tx);
    }
    s.refresh();
    tx.instant();
}

/// The app quits: a held dictation is dropped (nobody is left to take its words), the open view
/// ends now and the reading log is written in full.
pub fn quit(s: &mut App, _tx: &mut Tx) {
    s.voice.cancel();
    s.updater.quitting();
    if let Err(e) = s.layer.end() {
        eprintln!("eosin: couldn't save the reading log: {e}");
    }
}

/// Background work landed or time passed: take it in. Returns whether the view must rebuild.
pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    let scale = tx.scale() as f64;
    let mut rebuild = false;
    if (scale - s.scale).abs() > 1e-6 {
        s.scale = scale;
        rebuild = true;
    }
    rebuild |= s.take_landed();
    for cmd in s.control.drain() {
        rebuild |= crate::control::handle(s, cmd, tx);
    }
    rebuild |= s.take_progress();
    rebuild |= s.check_opening(tx);
    // A fling moves on every frame until it stops.
    let dt = (now - s.frames.2).clamp(0.0, 0.05);
    s.frames.2 = now;
    let flinging = s.step_flings(dt);
    if flinging {
        tx.wake_at(now);
    }
    // A pyramid building: tiles that were pending may have landed in the pack.
    if s.services.building().is_some() && now - s.last_retry > 0.25 {
        s.last_retry = now;
        s.loader.retry_pending();
    }
    let landed = s.loader.take_landed();
    if landed || rebuild || flinging || s.services.building().is_some() {
        rebuild |= s.refresh();
    }
    // A notice shows for four seconds from the first frame it's in.
    match &mut s.notice {
        Some((_, due @ None)) => {
            *due = Some(now + NOTICE_SECONDS);
            tx.wake_at(now + NOTICE_SECONDS);
        }
        Some((_, Some(due))) if now >= *due => {
            s.notice = None;
            rebuild = true;
        }
        _ => {}
    }
    rebuild |= poll_layer(s, now, tx);
    let (changed, said) = s.updater.poll(tx);
    rebuild |= changed;
    if let Some(msg) = said {
        s.notify(msg);
        rebuild = true;
    }
    crate::control::answer_waits(s, now);
    if rebuild {
        tx.instant();
    }
    rebuild
}

const NOTICE_SECONDS: f64 = 4.0;

/// A slide of `slides` named by its path, file name (with or without extension) or stain label,
/// in any case. A path or file name wins over a stain two slides may share.
fn resolve_slide(slides: &[(PathBuf, String)], name: &str) -> Option<PathBuf> {
    let same = |s: Option<&std::ffi::OsStr>| s.is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name));
    let by_file = slides.iter().find(|(p, _)| p.as_os_str() == name || same(p.file_name()) || same(p.file_stem()));
    let by_stain = || {
        let mut hits = slides.iter().filter(|(_, label)| label.eq_ignore_ascii_case(name));
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    };
    by_file.or_else(by_stain).map(|(p, _)| p.clone())
}

/// The observation layer's timers, Hex's words and the copilot's answers. Returns whether the
/// view must rebuild.
fn poll_layer(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    let mut rebuild = false;
    // The capture's next sample or idle mark, on the app's clock.
    if s.layer.recording() {
        let ms = s.layer.now_ms();
        let due = [s.layer.recorder.tick(ms), s.layer.recorder.idle_due()].into_iter().flatten().reduce(f64::min);
        if let Some(due) = due {
            tx.wake_after(std::time::Duration::from_secs_f64(((due - ms) / 1000.0).max(0.0)));
        }
        if let Err(e) = s.layer.save(false) {
            s.notify(format!("Couldn't save the reading log: {e}"));
        }
    }
    for d in s.voice.take_heard() {
        s.heard(d);
        rebuild = true;
    }
    // No slide in front (the library): the view held ends.
    if s.layer.recording() && s.tab().is_none() {
        let ms = s.layer.now_ms();
        s.layer.recorder.hide(ms);
    }
    rebuild |= s.take_copilot_replies();
    if let Some(next) = s.copilot.expire(now) {
        tx.wake_at(next);
    }
    rebuild
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_keeps_the_slide_aspect_and_fits_the_pane() {
        // A wide pane: the longer side at its cap.
        let [w, h] = minimap_size((46410, 73888), [1200.0, 800.0]);
        assert!((h - MINIMAP_MAX).abs() < 1e-9);
        assert!((w / h - 46410.0 / 73888.0).abs() < 1e-9);
        // A quarter-width compare pane: a quarter of its width.
        let [_, h] = minimap_size((46410, 73888), [320.0, 800.0]);
        assert!((h - 80.0).abs() < 1e-9);
        // A short pane: no more than a third of its height.
        let [_, h] = minimap_size((46410, 73888), [1200.0, 300.0]);
        assert!((h - 100.0).abs() < 1e-9);
        // Never smaller than the floor.
        let [_, h] = minimap_size((46410, 73888), [100.0, 800.0]);
        assert!((h - MINIMAP_MIN).abs() < 1e-9);
    }
}
