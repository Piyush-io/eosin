//! The Ask tab: questions about the case on screen, answered in the panel's own language (the
//! headings and rows Findings and Info use), each answer with references that go to the place
//! when pressed: a finding, an observation, where the slide was looked at, a region. It is the
//! viewer's second pair of eyes, not a chat app: no bubbles, no avatars, no persona.
//!
//! The field sits under the answers; hold V to ask by voice through Hex.

use super::panel::heading;
use crate::app::App;
use crate::copilot::{Backend, Message, Role, Source};
use crate::observations::Said;
use crate::theme::tnum;
use crate::voice::{Purpose, State};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Spinner, TextInput};
use rune_theme_opencode::icons as ic;

/// The case's questions and answers, oldest first.
pub fn body(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let Some(case) = case_of(s) else {
        return text("Open a slide to ask about its case.").font(k.ty.small).color(c.text_faint).wrap();
    };
    let thread = s.copilot.thread(&case);
    let mut out = col().w_full().gap(18.0).child(scope(s, k, &case));
    if thread.is_empty() && s.copilot.pending().is_none() {
        out = out.child(
            text("Ask about what is on screen or anywhere in the case: “Is there capsular invasion on any level?”, “Where are the CD20-positive areas?”. Answers point to findings, observations and places you looked.")
                .font(k.ty.small)
                .color(c.text_faint)
                .wrap(),
        );
    }
    out.children(exchanges(s, k, thread)).children(s.copilot.pending().map(|_| waiting(s, k)))
}

/// What the answers draw on, as a caption: the case and what is recorded in it. No images.
fn scope(s: &App, k: &Kit, case: &str) -> El {
    let c = &k.c;
    let paths = s.tab().map(|t| s.case_of(&t.focused().path)).unwrap_or_default();
    let findings: usize = paths.iter().map(|p| s.annotations.cached(p).len()).sum();
    let notes: usize = paths.iter().map(|p| s.observations.cached(p).len()).sum();
    let n = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let facts = [n(paths.len().max(1), "slide", "slides"), n(findings, "finding", "findings"), n(notes, "observation", "observations")].join(" · ");
    col()
        .key("ask-scope")
        .w_full()
        .gap(2.0)
        .help("Answers use the case's slides, findings, observations and reading trail, never the images")
        .child(heading(k, format!("Case {case}")))
        .child(tnum(text(facts).font(k.ty.small).color(c.text_faint).truncate()))
}

/// Each question with what came back for it.
fn exchanges<'a>(s: &'a App, k: &'a Kit, thread: &'a [Message]) -> impl Iterator<Item = El> + 'a {
    thread.iter().enumerate().map(move |(i, m)| match m.role {
        Role::Pathologist => question(k, i, m),
        Role::Copilot => answer(s, k, i, m),
        Role::Viewer => text(m.text.clone()).key(format!("ask-{i}")).font(k.ty.small).color(k.c.text_faint).wrap(),
    })
}

fn question(k: &Kit, i: usize, m: &Message) -> El {
    let c = &k.c;
    let dictated = (m.said == Some(Said::Dictated)).then(|| icon(&ic::WAVEFORM, 12.0).color(c.icon_faint).help("Dictated"));
    row()
        .key(format!("ask-{i}"))
        .w_full()
        .gap(6.0)
        .pt(if i == 0 { 0.0 } else { 6.0 })
        .child(text(m.text.clone()).font(k.ty.small_medium).color(c.text_muted).wrap().selectable(true).grow(1.0).min_w(0.0))
        .children(dictated)
}

fn answer(s: &App, k: &Kit, i: usize, m: &Message) -> El {
    let c = &k.c;
    col()
        .key(format!("ask-{i}"))
        .w_full()
        .gap(8.0)
        .child(text(m.text.clone()).font(k.ty.small).color(c.text_base).wrap().selectable(true))
        .children((!m.sources.is_empty()).then(|| references(s, k, i, &m.sources)))
}

/// The places an answer rests on, as the rows the Findings list uses.
fn references(s: &App, k: &Kit, i: usize, list: &[Source]) -> El {
    let c = &k.c;
    col().key(format!("refs-{i}")).w_full().gap(2.0).children(list.iter().enumerate().map(|(j, src)| {
        let (title, slide) = describe(s, src);
        let go = src.clone();
        row()
            .key(format!("ref-{i}-{j}"))
            .role("button")
            .label(format!("Go to {title}"))
            .w_full()
            .min_h(30.0)
            .px(6.0)
            .radius(6.0)
            .gap(10.0)
            .items_center()
            .hover(c.hover)
            .help("Show it on the slide")
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.show_source(&go);
                tx.instant();
            })
            .child(tnum(text(format!("{}", j + 1)).font(k.ty.small).color(c.text_faint)).w(10.0))
            .child(text(title).font(k.ty.small).color(c.text_base).truncate().grow(1.0).min_w(0.0))
            .child(text(slide).font(k.ty.small).color(c.text_faint).truncate().max_w(90.0))
    }))
}

/// A reference's name, and its slide as the library names it (the stain), else the file name.
fn describe(s: &App, src: &Source) -> (String, String) {
    let path = src.slide();
    let slide = s.locate(path).and_then(|at| s.entry(at)).map(|e| e.name.label()).or_else(|| path.file_stem().map(|f| f.to_string_lossy().into_owned())).unwrap_or_default();
    let title = match src {
        Source::Finding { id, .. } => format!("Finding {id}"),
        Source::Observation { id, .. } => format!("Observation {id}"),
        Source::Step { id, .. } => match s.layer.cached_steps(path).iter().find(|st| st.id == *id).and_then(|st| st.magnification) {
            Some(mag) => format!("Where you looked at {}", crate::pane::format_mag(mag)),
            None => "Where you looked".into(),
        },
        Source::Region { label, .. } => label.clone(),
    };
    (title, slide)
}

/// A question is out.
fn waiting(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let words = if s.copilot.delivered() { "Reading the case…" } else { "Waiting for the assistant to connect (wsi mcp)" };
    row().key("ask-waiting").gap(8.0).items_center().child(Spinner::new().size(12.0).color(c.icon_faint).build(k)).child(text(words).font(k.ty.small).color(c.text_faint).wrap())
}

/// The question field, under the answers.
pub fn footer(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let recording = s.voice.state == State::Recording(Purpose::Ask);
    let transcribing = s.voice.state == State::Transcribing(Purpose::Ask);
    let action = if s.copilot.pending().is_some() {
        IconButton::new(&ic::STOP)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .help("Stop")
            .on_press(|s: &mut App, tx: &mut Tx| {
                s.copilot.cancel();
                tx.instant();
            })
            .build(k)
            .key("ask-stop")
    } else {
        IconButton::new(&ic::ARROW_UP)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .disabled(s.copilot.draft.text.trim().is_empty())
            .help("Ask  ↩")
            .on_press(|s: &mut App, tx: &mut Tx| {
                submit(s);
                tx.instant();
            })
            .build(k)
            .key("ask-send")
    };
    let placeholder = match (recording, transcribing) {
        (true, _) => "Listening…",
        (_, true) => "Writing it down…",
        _ => "Ask about this case",
    };
    let input = TextInput::new(&s.copilot.draft)
        .label("Question about this case")
        .placeholder(placeholder)
        .width(None)
        .invalid(recording)
        .trailing(action)
        .on_edit(|s: &mut App| &mut s.copilot.draft)
        .on_submit(|s: &mut App, tx: &mut Tx| {
            submit(s);
            tx.instant();
        })
        .build(k)
        .key("ask-input");
    let (hint, tone) = if recording {
        ("Release V to ask · Esc to cancel", c.danger.fg)
    } else if s.voice.available() {
        ("Hold V to ask by voice", c.text_faint)
    } else {
        ("Voice needs Hex", c.text_faint)
    };
    col()
        .key("ask-footer")
        .w_full()
        .gap(6.0)
        .px(12.0)
        .pt(8.0)
        .pb(12.0)
        .child(input)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(icon(&ic::WAVEFORM, 12.0).color(tone))
                .child(text(hint).font(k.ty.small).color(tone))
                .child(el().grow(1.0))
                .child(text(source_of_answers(s)).font(k.ty.small).color(c.text_faint).help("Decision support only: it never writes findings or a diagnosis")),
        )
}

fn submit(s: &mut App) {
    let q = s.copilot.draft.text.clone();
    match s.ask_copilot(&q, Said::Typed) {
        Ok(_) => s.copilot.draft.clear(),
        Err(e) => s.notify(e),
    }
}

/// Who answers: an assistant over `eosin mcp`, or a local command.
fn source_of_answers(s: &App) -> &'static str {
    match &s.copilot.backend {
        Backend::Agent if s.copilot.agent_listening() || s.copilot.delivered() => "Connected",
        Backend::Agent => "Not connected",
        Backend::Command(_) => "Local",
    }
}

/// The focused case's name.
fn case_of(s: &App) -> Option<String> {
    let focused = &s.tab()?.focused().path;
    s.locate(focused).and_then(|at| s.entry(at)).and_then(|e| e.name.case.clone()).or_else(|| focused.file_stem().map(|f| f.to_string_lossy().into_owned()))
}
