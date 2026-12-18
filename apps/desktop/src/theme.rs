//! The look: OpenCode's theme kit (as darkline uses it), the shell's measures, and the few
//! colours of our own (the slide canvas and the chips over it).

use rune::{Color, El, TextStyle, el, text};
use rune_kit::Kit;

/// The titlebar band, with the traffic lights centred on its controls (darkline's measures).
pub const TITLEBAR_H: f32 = if cfg!(target_os = "macos") { 36.0 } else { 44.0 };
const TOP_ROW_PAD: f32 = 8.0;
pub const TRAFFIC_LIGHTS: (f32, f32) = (14.0, TOP_ROW_PAD + 14.0 - 7.0);
pub const TITLEBAR_TOP_PAD: f32 = TOP_ROW_PAD;
/// The width kept for the traffic lights before the first tab.
pub const LIGHTS_W: f32 = 74.0;
/// The shell's inset around the frame.
pub const INSET: f32 = 8.0;
pub const TOOLBAR_H: f32 = 40.0;
pub const FRAME_RADIUS: f32 = 10.0;
/// A slide pane's corners, and the space around and between panes inside the frame (the
/// toolbar's own side padding, so a pane's edge lines up with the toolbar's first button).
pub const PANE_RADIUS: f32 = 8.0;
pub const PANE_GAP: f32 = 6.0;
/// The case's slides beside a viewer: rows of a small thumbnail and the stain (as QuPath's and
/// Slim's slide lists), so a 14-slide case fits without scrolling.
pub const RAIL_W: f32 = 184.0;
pub const RAIL_THUMB: (f32, f32) = (56.0, 44.0);
/// The info panel.
pub const INFO_W: f32 = 340.0;
/// The library's case list.
pub const CASES_W: f32 = 232.0;
/// Library cards.
pub const CARD_W: f32 = 212.0;
pub const CARD_THUMB_H: f32 = 156.0;

/// The tab strip's key.
pub const STRIP: &str = "tabs-strip";

pub fn kit(dark: bool) -> &'static Kit {
    rune_theme_opencode::kit(dark)
}

/// Behind a slide: darker than any chrome, so the stained tissue and the slide's own white
/// are what the eye lands on.
pub fn canvas(dark: bool) -> Color {
    if dark { Color::srgb(0x0b0c0e) } else { Color::srgb(0xe9e9eb) }
}

/// Chips over the slide (magnification, scale bar, minimap): a dark glass that reads over
/// white glass and dark tissue alike, in either appearance.
pub fn chip_fill() -> Color {
    Color::srgba(0x111215d0)
}
pub fn chip_text() -> Color {
    Color::srgba(0xf2f3f5ff)
}
pub fn chip_muted() -> Color {
    Color::srgba(0xf2f3f599)
}
/// The measuring line and the minimap's view box: the one accent the image carries.
pub fn accent(k: &Kit) -> Color {
    k.c.text_accent
}

/// Tabular figures, so changing numbers keep their width.
pub fn tnum(e: El) -> El {
    e.font_features([(*b"tnum", 1)])
}

/// A chip of small figures over the image.
pub fn chip(content: El) -> El {
    el().radius(6.0).fill(chip_fill()).px(8.0).py(4.0).child(content)
}

pub fn chip_label(s: impl Into<String>, k: &Kit) -> El {
    tnum(text(s.into()).font(k.ty.small).color(chip_text()))
}

/// The small text the panels use for a fact's name.
pub fn caption_style(k: &Kit) -> TextStyle {
    k.ty.small
}
