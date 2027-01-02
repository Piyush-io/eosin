//! What the MCP server says back. An agent pays for every word it reads, each turn again, so a
//! reply carries what the call changed and leaves out what is empty or as usual.

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;

/// Slides listed by name for a library; past these, a case is only its number of slides.
const LISTED: usize = 200;

/// `v` without nulls and the `ok` mark, and with numbers as precise as they are useful: whole
/// from 1000 up, else four figures.
pub fn tidy(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(k, v)| !v.is_null() && k != "ok").map(|(k, v)| (k, tidy(v))).collect()),
        Value::Array(a) => Value::Array(a.into_iter().map(tidy).collect()),
        Value::Number(n) if n.is_f64() => number(n.as_f64().unwrap_or(0.0)),
        other => other,
    }
}

fn number(v: f64) -> Value {
    if v == 0.0 {
        return json!(0);
    }
    let places = (3 - v.abs().log10().floor() as i32).max(0);
    let k = 10f64.powi(places);
    let r = (v * k).round() / k;
    if r.fract() == 0.0 && r.abs() < 1e15 { json!(r as i64) } else { json!(r) }
}

/// Where a pane looks after a move.
pub fn view(p: &Value) -> Value {
    // Slide points, to the pixel.
    let whole = |v: &Value| v.as_array().map(|a| a.iter().map(|n| n.as_f64().map(|n| n.round() as i64)).collect::<Vec<_>>());
    let mut out = json!({ "center": whole(&p["center"]), "mag": p["magnification"], "visible": whole(&p["visible"]) });
    for key in ["digital_zoom", "building", "error"] {
        out[key] = p[key].clone();
    }
    out
}

/// A pane in full.
fn pane(p: &Value) -> Value {
    let mut out = view(p);
    out["slide"] = json!(stem(&p["path"]));
    for key in ["stain", "note", "size", "um_per_px", "opening", "ruler_um", "cells"] {
        out[key] = p[key].clone();
    }
    let usual = json!({ "brightness": 0.0, "contrast": 1.0, "gamma": 1.0, "saturation": 1.0 });
    if p["adjust"] != usual {
        out["adjust"] = p["adjust"].clone();
    }
    out
}

/// The tab in front, in full.
pub fn front(state: &Value) -> Value {
    let Some(t) = state["front"].as_u64().and_then(|f| state["tabs"].as_array()?.get((f as usize).checked_sub(1)?)) else { return json!({}) };
    let panes: Vec<Value> = t["panes"].as_array().into_iter().flatten().map(pane).collect();
    let mut out = json!({ "tab": t["tab"], "panes": panes });
    if out["panes"].as_array().is_some_and(|p| p.len() > 1) {
        out["linked"] = t["linked"].clone();
        out["focus"] = t["focus"].clone();
    }
    out
}

/// The whole viewer: the front tab in full, the others by their slides, the library in numbers.
pub fn state(s: &Value) -> Value {
    let others: Map<String, Value> = s["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["tab"] != s["front"])
        .map(|t| (t["tab"].to_string(), t["panes"].as_array().into_iter().flatten().map(|p| json!(stem(&p["path"]))).collect()))
        .collect();
    let cases = || s["library"]["cases"].as_array().into_iter().flatten();
    json!({
        "window": s["window"].as_bool().unwrap_or(true),
        "library": s["library"].is_object().then(|| json!({ "root": s["library"]["root"], "cases": cases().count(), "slides": cases().map(slides).sum::<usize>() })),
        "front": front(s),
        "other_tabs": (!others.is_empty()).then_some(others),
    })
}

fn slides(case: &Value) -> usize {
    case["slides"].as_array().map_or(0, Vec::len)
}

/// The library's slides by case, by the names `open_slides` takes; only `case`, when given.
pub fn library(s: &Value, case: Option<&str>) -> Value {
    let all = || s["library"]["cases"].as_array().into_iter().flatten();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for e in all().flat_map(|c| c["slides"].as_array().into_iter().flatten()) {
        *seen.entry(stem(&e["path"]).to_lowercase()).or_default() += 1;
    }
    // A name two slides share can't say which: that one goes by its path.
    let name = |e: &Value| {
        let n = stem(&e["path"]);
        if seen.get(&n.to_lowercase()).is_some_and(|k| *k > 1) { e["path"].clone() } else { json!(n) }
    };
    let (mut listed, mut cases) = (0, Map::new());
    for c in all().filter(|c| case.is_none_or(|want| c["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(want)))) {
        let key = c["name"].as_str().unwrap_or_default();
        // Two folders can hold one case.
        let key = if cases.contains_key(key) { format!("{key} ({})", cases.len() + 1) } else { key.to_string() };
        listed += slides(c);
        let names = || c["slides"].as_array().into_iter().flatten().map(name).collect::<Vec<_>>();
        cases.insert(key, if case.is_some() || listed <= LISTED { json!(names()) } else { json!(slides(c)) });
    }
    json!({ "cases": cases, "more": (case.is_none() && listed > LISTED).then_some("a number is that case's count of slides: viewer_state with case lists them") })
}

fn stem(path: &Value) -> String {
    Path::new(path.as_str().unwrap_or_default()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_drops_what_says_nothing_and_rounds() {
        let v = tidy(json!({ "ok": true, "a": null, "b": [1100.0, -0.123456, 41234.56, 0.0], "n": 7, "c": { "ok": true, "d": 23.4567 } }));
        assert_eq!(v, json!({ "b": [1100, -0.1235, 41235, 0], "n": 7, "c": { "d": 23.46 } }));
    }

    fn lib(cases: usize, slides: usize) -> Value {
        let case = |c: usize| json!({ "name": format!("AB-{c}"), "slides": (0..slides).map(|i| json!({ "path": format!("/s/{c}/AB-{c}-{i}.svs") })).collect::<Vec<_>>() });
        json!({ "library": { "root": "/s", "cases": (0..cases).map(case).collect::<Vec<_>>() } })
    }

    #[test]
    fn a_big_library_lists_some_slides_and_counts_the_rest() {
        let s = lib(30, 10);
        let all = library(&s, None);
        assert_eq!(all["cases"]["AB-0"][0], "AB-0-0");
        assert_eq!(all["cases"]["AB-29"], 10);
        assert!(all["more"].is_string());
        let one = library(&s, Some("ab-29"));
        assert_eq!(one["cases"]["AB-29"].as_array().unwrap().len(), 10);
        assert!(one["more"].is_null());
        assert!(library(&lib(1, 2), None)["more"].is_null());
    }

    #[test]
    fn slides_of_one_name_go_by_path() {
        let e = |p: &str| json!({ "path": p });
        let s = json!({ "library": { "cases": [{ "name": "A", "slides": [e("/a/HE.svs"), e("/a/CD3.svs")] }, { "name": "B", "slides": [e("/b/he.svs")] }] } });
        assert_eq!(library(&s, None)["cases"], json!({ "A": ["/a/HE.svs", "CD3"], "B": ["/b/he.svs"] }));
    }

    #[test]
    fn state_is_the_front_tab_and_a_summary() {
        let p = |n: &str| json!({ "path": format!("/s/{n}.svs"), "center": [1.0, 2.0], "adjust": { "brightness": 0.0, "contrast": 1.0, "gamma": 1.0, "saturation": 1.0 } });
        let s = json!({ "front": 2, "library": null, "tabs": [{ "tab": 1, "panes": [p("a")] }, { "tab": 2, "linked": true, "focus": 0, "panes": [p("b"), p("c")] }] });
        let out = tidy(state(&s));
        assert_eq!(out["other_tabs"], json!({ "1": ["a"] }));
        assert_eq!(out["front"]["panes"], json!([{ "slide": "b", "center": [1, 2] }, { "slide": "c", "center": [1, 2] }]));
        assert_eq!((out["window"].clone(), out["front"]["linked"].clone()), (json!(true), json!(true)));
        assert!(out.get("library").is_none());
    }
}
