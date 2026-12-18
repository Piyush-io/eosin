//! `eosin`: headless slide tools, for scripts and agents. JSON output names its schema
//! (`wsi.<command>/1`), as darkline's CLI does.

use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use wsi_render::export::write_png;
use wsi_slide::{BuildError, Slide, TileSource, default_cache_root};

/// Inspect whole-slide images, render thumbnails and regions, and build the pyramid cache.
#[derive(Parser)]
#[command(name = "eosin", version, about, max_term_width = 110)]
struct Cli {
    /// The pyramid cache folder (default: WSI_CACHE_DIR, else the app's cache folder).
    #[arg(long, global = true, value_name = "DIR")]
    cache: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Vendor, dimensions, levels, pixel size, objective, associated images and properties.
    Info(InfoArgs),
    /// The whole slide as a PNG at most --size pixels on its longer side.
    Thumb(ThumbArgs),
    /// A region of one pyramid level as a PNG.
    Region(RegionArgs),
    /// Builds the pyramid cache for every slide in a folder (and its case subfolders) that needs one.
    BuildCache(BuildArgs),
    /// Sends one command to the running viewer and prints its JSON reply (`eosin ctl help` lists them).
    Ctl {
        /// The command: state, open, zoom, pan, switch, mark, annotate, screenshot, ...
        cmd: String,
        /// Its arguments as a JSON object, e.g. '{"factor": 2}'.
        args: Option<String>,
    },
    /// An MCP server on stdio whose tools drive the running viewer (open, zoom, pan, switch,
    /// mark, annotate, measure, screenshot).
    Mcp,
}

#[derive(Args)]
struct InfoArgs {
    slide: PathBuf,
    /// Machine output (schema wsi.info/1).
    #[arg(long)]
    json: bool,
    /// Every vendor property too.
    #[arg(long)]
    properties: bool,
}

#[derive(Args)]
struct ThumbArgs {
    slide: PathBuf,
    #[arg(short, long)]
    output: PathBuf,
    /// Longer side in pixels.
    #[arg(long, default_value_t = 1024)]
    size: u32,
    /// Build the pyramid first if the slide needs one (else fail).
    #[arg(long)]
    build: bool,
}

#[derive(Args)]
struct RegionArgs {
    slide: PathBuf,
    /// Left edge, in the level's pixels.
    #[arg(long)]
    x: u64,
    /// Top edge, in the level's pixels.
    #[arg(long)]
    y: u64,
    #[arg(long)]
    w: u32,
    #[arg(long)]
    h: u32,
    /// Pyramid level: level k is the slide at downsample 2^k.
    #[arg(long, default_value_t = 0)]
    level: u8,
    #[arg(short, long)]
    output: PathBuf,
}

#[derive(Args)]
struct BuildArgs {
    folder: PathBuf,
    /// Threads per build (0: the cores less two).
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// Machine output, one JSON line a slide (schema wsi.build/1).
    #[arg(long)]
    json: bool,
}

mod agent;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let cache = cli.cache.clone().unwrap_or_else(default_cache_root);
    let result = match cli.command {
        Command::Info(a) => info(&a, &cache),
        Command::Thumb(a) => thumb(&a, &cache),
        Command::Region(a) => region(&a, &cache),
        Command::BuildCache(a) => build_cache(&a, &cache),
        Command::Ctl { cmd, args } => agent::ctl(&cmd, args.as_deref()),
        Command::Mcp => agent::mcp(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("eosin: {e}");
            ExitCode::FAILURE
        }
    }
}

type Res = Result<(), String>;

fn open(path: &Path, cache: &Path) -> Result<Slide, String> {
    Slide::open(path, cache).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Serialize)]
struct InfoOut<'a> {
    schema: &'static str,
    path: &'a Path,
    vendor: &'a str,
    width: u64,
    height: u64,
    native_levels: &'a [wsi_slide::NativeLevel],
    pyramid_levels: u8,
    mpp: Option<[f64; 2]>,
    mpp_source: Option<wsi_slide::MetaSource>,
    objective: Option<f64>,
    objective_source: Option<wsi_slide::MetaSource>,
    associated: &'a [wsi_slide::AssociatedImage],
    /// Whether the slide's coarse levels come from the disk cache, and whether it's built.
    cached_pyramid: bool,
    cache_built: bool,
    name: wsi_library::SlideName,
    #[serde(skip_serializing_if = "Option::is_none")]
    properties: Option<&'a std::collections::BTreeMap<String, String>>,
}

fn info(a: &InfoArgs, cache: &Path) -> Res {
    let slide = open(&a.slide, cache)?;
    let i = slide.info();
    let stem = a.slide.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let out = InfoOut {
        schema: "wsi.info/2",
        path: &i.path,
        vendor: &i.vendor,
        width: i.width,
        height: i.height,
        native_levels: &i.native_levels,
        pyramid_levels: i.pyramid.levels,
        mpp: i.mpp.map(|(x, y)| [x, y]),
        mpp_source: i.mpp_source,
        objective: i.objective,
        objective_source: i.objective_source,
        associated: &i.associated,
        cached_pyramid: slide.cached().is_some(),
        cache_built: slide.cached().is_some_and(|c| c.is_complete()),
        name: wsi_library::parse(&stem),
        properties: a.properties.then_some(&i.properties),
    };
    if a.json {
        println!("{}", serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?);
        return Ok(());
    }
    println!("{}", i.path.display());
    println!("  vendor       {}", i.vendor);
    println!("  dimensions   {} x {} px ({:.2} gigapixels)", i.width, i.height, (i.width * i.height) as f64 / 1e9);
    let levels: Vec<String> = i.native_levels.iter().map(|l| format!("{}x{} ({:.0}x)", l.width, l.height, l.downsample)).collect();
    println!("  levels       {}", levels.join(", "));
    match i.mpp {
        Some((x, y)) => println!("  pixel size   {x:.4} x {y:.4} µm (from {})", i.mpp_source.map_or("?", |m| m.label())),
        None => println!("  pixel size   uncalibrated"),
    }
    println!("  objective    {}", i.objective.map_or("unknown".into(), |o| format!("{o}x (from {})", i.objective_source.map_or("?", |m| m.label()))));
    let assoc: Vec<String> = i.associated.iter().map(|a| format!("{} {}x{}", a.name, a.width, a.height)).collect();
    println!("  associated   {}", if assoc.is_empty() { "none".into() } else { assoc.join(", ") });
    println!("  stain        {} (block {})", out.name.label(), out.name.block.as_deref().unwrap_or("?"));
    if let Some(c) = slide.cached() {
        println!("  pyramid      built in cache: {} ({})", if c.is_complete() { "yes" } else { "no, run build-cache" }, c.cache_dir().display());
    }
    if a.properties {
        for (k, v) in &i.properties {
            println!("  {k} = {v}");
        }
    }
    Ok(())
}

fn ensure_built(slide: &Slide, build: bool) -> Res {
    if !slide.needs_build() {
        return Ok(());
    }
    if !build {
        return Err("the slide has no coarse levels and its pyramid isn't cached: pass --build, or run `eosin build-cache`".into());
    }
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    match slide.build(wsi_render::loader::default_threads(), &cancel) {
        Ok(_) | Err(BuildError::NotNeeded) => {
            eprintln!("built the pyramid in {:.1} s", start.elapsed().as_secs_f64());
            Ok(())
        }
        Err(e) => Err(format!("couldn't build the pyramid: {e}")),
    }
}

fn thumb(a: &ThumbArgs, cache: &Path) -> Res {
    let slide = open(&a.slide, cache)?;
    ensure_built(&slide, a.build)?;
    let img = slide.thumbnail(a.size).map_err(|e| e.to_string())?.ok_or("the pyramid isn't built")?;
    write_png(&a.output, &img).map_err(|e| format!("{}: {e}", a.output.display()))?;
    eprintln!("{} x {} -> {}", img.width, img.height, a.output.display());
    Ok(())
}

fn region(a: &RegionArgs, cache: &Path) -> Res {
    let slide = open(&a.slide, cache)?;
    let p = slide.pyramid();
    if a.level >= p.levels {
        return Err(format!("level {} doesn't exist: the pyramid has levels 0-{}", a.level, p.levels - 1));
    }
    if a.w == 0 || a.h == 0 || a.w as u64 * a.h as u64 > 400_000_000 {
        return Err("--w and --h must be positive and at most 400 megapixels together".into());
    }
    if a.level >= wsi_slide::cached::FIRST_CACHED_LEVEL && slide.needs_build() {
        return Err(format!("level {} of this slide comes from its pyramid cache: run `eosin build-cache` first, or read level 0 or 1", a.level));
    }
    let start = Instant::now();
    let img = slide.read_region(a.level, a.x, a.y, a.w, a.h).map_err(|e| e.to_string())?;
    write_png(&a.output, &img).map_err(|e| format!("{}: {e}", a.output.display()))?;
    eprintln!("{} x {} of level {} in {:.0} ms -> {}", img.width, img.height, a.level, start.elapsed().as_secs_f64() * 1e3, a.output.display());
    Ok(())
}

#[derive(Serialize)]
struct BuildOut<'a> {
    schema: &'static str,
    path: &'a Path,
    status: &'static str,
    seconds: f64,
    tiles: u64,
    disk_bytes: u64,
    gigapixels: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn build_cache(a: &BuildArgs, cache: &Path) -> Res {
    let lib = wsi_library::scan(&a.folder).map_err(|e| format!("{}: {e}", a.folder.display()))?;
    let threads = if a.threads == 0 { wsi_render::loader::default_threads() } else { a.threads };
    let cancel = Arc::new(AtomicBool::new(false));
    let (mut built, mut skipped, mut failed) = (0, 0, 0);
    let total = Instant::now();
    for s in lib.slides() {
        let slide = match Slide::open(&s.path, cache) {
            Ok(sl) => sl,
            Err(e) => {
                failed += 1;
                report(a.json, &s.path, "failed", 0.0, 0, 0, 0.0, Some(e.to_string()));
                continue;
            }
        };
        if !slide.needs_build() {
            skipped += 1;
            report(a.json, &s.path, if slide.cached().is_some() { "cached" } else { "native" }, 0.0, 0, 0, 0.0, None);
            continue;
        }
        if !a.json {
            eprint!("building {} ... ", s.path.file_name().unwrap_or_default().to_string_lossy());
        }
        match slide.build(threads, &cancel) {
            Ok(r) => {
                built += 1;
                report(a.json, &s.path, "built", r.seconds, r.tiles, r.disk_bytes, r.pixels as f64 / 1e9, None);
            }
            Err(e) => {
                failed += 1;
                report(a.json, &s.path, "failed", 0.0, 0, 0, 0.0, Some(e.to_string()));
            }
        }
    }
    if !a.json {
        eprintln!("{built} built, {skipped} needed none, {failed} failed, in {:.1} s", total.elapsed().as_secs_f64());
    }
    if failed > 0 { Err(format!("{failed} slide(s) failed")) } else { Ok(()) }
}

#[allow(clippy::too_many_arguments)]
fn report(json: bool, path: &Path, status: &'static str, seconds: f64, tiles: u64, disk_bytes: u64, gigapixels: f64, error: Option<String>) {
    if json {
        let o = BuildOut { schema: "wsi.build/1", path, status, seconds, tiles, disk_bytes, gigapixels, error };
        println!("{}", serde_json::to_string(&o).unwrap_or_default());
    } else if status == "built" {
        eprintln!("{gigapixels:.2} Gpx in {seconds:.1} s, {tiles} tiles, {:.1} MB", disk_bytes as f64 / 1e6);
    } else if let Some(e) = error {
        eprintln!("{}: {e}", path.display());
    }
}
