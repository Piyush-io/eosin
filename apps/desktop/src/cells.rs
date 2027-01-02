//! Count cells: a box drawn on a slide, its nuclei counted by `wsi-count` off the UI thread, and
//! the count kept on the pane until it is cleared or the next one takes its place. For research
//! use only.

use crate::app::App;
use crate::services::Landed;
use rune::Pixels;
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak};
use wsi_count::{Job, Region, Sheet, Tally};
use wsi_slide::RgbaImage;

/// A pane's cell count.
pub struct Cells {
    pub region: Region,
    pub state: State,
    /// Dropped with this count, which stops its thread; the result finds its way back by it.
    alive: Arc<()>,
}

pub enum State {
    Counting,
    Done(Done),
    Failed(String),
}

pub struct Done {
    pub tally: Tally,
    pub outlines: Vec<Sheet<Pixels>>,
}

/// A count a thread finished, on its way to the pane that asked.
pub struct Finished {
    asked: Weak<()>,
    result: Result<(Tally, Vec<Sheet<RgbaImage>>), String>,
}

impl Cells {
    /// The count for an agent.
    pub fn json(&self) -> Value {
        let mut v = match &self.state {
            State::Counting => json!({ "state": "counting" }),
            State::Failed(e) => json!({ "state": "failed", "error": e }),
            State::Done(d) => {
                let mut v = d.tally.json();
                v["state"] = json!("done");
                v
            }
        };
        v["region"] = json!(self.region);
        v
    }

    pub fn counting(&self) -> bool {
        matches!(self.state, State::Counting)
    }
}

/// Counts the cells in the box between slide points `a` and `b` of pane `i`, in place of its last
/// count. What stops it shows where the count would; `reply` (an agent's) hears either.
pub fn start(s: &mut App, i: usize, a: [f64; 2], b: [f64; 2], reply: Option<Sender<Value>>) {
    let inbox = s.services.inbox.clone();
    let Some(p) = s.tab_mut().and_then(|t| t.panes.get_mut(i)) else { return };
    let region = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
    let alive = Arc::new(());
    let asked = Arc::downgrade(&alive);
    let job = match p.slide.as_ref().ok_or_else(|| "The slide isn't open yet".to_string()).and_then(|o| Job::new(o.source(), region)) {
        Ok(job) => job,
        Err(e) => {
            if let Some(r) = reply {
                let _ = r.send(wsi_control::err(&e));
            }
            p.cells = Some(Cells { region, state: State::Failed(e), alive });
            return;
        }
    };
    p.cells = Some(Cells { region: job.region(), state: State::Counting, alive });
    std::thread::Builder::new()
        .name("wsi-cells".into())
        .spawn(move || {
            let result = job.run(&asked);
            if let Some(r) = reply {
                let _ = r.send(match &result {
                    Ok((tally, _)) => wsi_control::ok(json!({ "cells": tally.json(), "region": job.region() })),
                    Err(e) => wsi_control::err(e),
                });
            }
            inbox.push(Landed::Cells(Finished { asked, result }));
        })
        .expect("spawn the counting thread");
}

/// Hands a finished count to the pane that still waits for it (none does once it was cleared).
pub fn land(s: &mut App, f: Finished) {
    let Some(asked) = f.asked.upgrade() else { return };
    let mut all = s.tabs.iter_mut().flat_map(|t| &mut t.panes).filter_map(|p| p.cells.as_mut());
    let Some(cells) = all.find(|c| Arc::ptr_eq(&c.alive, &asked)) else { return };
    cells.state = match f.result {
        Ok((tally, sheets)) => {
            let outlines = sheets.into_iter().map(|s| Sheet { rect: s.rect, image: crate::services::pixels(s.image) }).collect();
            State::Done(Done { tally, outlines })
        }
        Err(e) => State::Failed(e),
    };
}
