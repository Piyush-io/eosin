//! The look: dark grey (or white) opaque surfaces told apart by shade, one blue, and the
//! window's measures. The controls are Rune Kit's, in this palette.

use rune::{Color, El, TextStyle, el, text};
use rune_kit::{BySize, IconButtonMetrics, Kit};
use std::sync::OnceLock;

/// The top row of each frame and of the left column; the traffic lights are centred on it.
pub const TOPBAR_H: f32 = 44.0;
const LIGHT: f32 = 14.0;
pub const TRAFFIC_LIGHTS: (f32, f32) = (18.0, INSET + (TOPBAR_H - LIGHT) / 2.0);
/// The band along the window's top that drags it.
pub const TITLEBAR_H: f32 = INSET + TOPBAR_H;
/// The width kept for the traffic lights before the first control.
pub const LIGHTS_W: f32 = 88.0;
/// The space around the frames, around the slide in one and inside the left column.
pub const INSET: f32 = 8.0;
/// A heading's row, and the height of a row of words.
pub const ROW_H: f32 = 32.0;
pub const ROW_RADIUS: f32 = 8.0;
/// A frame's corners, and the panes' inside it.
pub const FRAME_RADIUS: f32 = 12.0;
pub const PANE_RADIUS: f32 = 8.0;
pub const PANE_GAP: f32 = 8.0;
/// The column down the left: the case's slides, or the library's cases.
pub const RAIL_W: f32 = 208.0;
pub const RAIL_ROW_H: f32 = 48.0;
pub const RAIL_THUMB: f32 = 40.0;
/// The panel down the right.
pub const PANEL_W: f32 = 376.0;
/// Library cards, and the picture in them.
pub const CARD_W: f32 = 224.0;
pub const CARD_THUMB_H: f32 = 160.0;
/// What floats over the slide keeps this far from its edges.
pub const EDGE: f32 = 12.0;
/// The tool bar over the slide's foot.
pub const BAR_H: f32 = 40.0;

/// The tab strip's key.
pub const STRIP: &str = "tabs-strip";

/// The one accent: the focused pane's ring, and what is drawn over the slide.
const BLUE: u32 = 0x3b5cf6;

/// A surface's or a word's colour in each appearance.
struct Shades {
    /// The window, around the frames: the left column sits on it.
    window: u32,
    /// The frames: the library or a viewer, and the panel.
    ground: u32,
    /// Cards and fields on it.
    raised: u32,
    /// What is selected.
    selected: u32,
    /// Keycaps and the notice.
    strong: u32,
    /// A filled button.
    button: u32,
    /// What floats over the slide.
    bar: u32,
    /// Behind the slide.
    canvas: u32,
    text: u32,
    muted: u32,
    faint: u32,
    icon: u32,
    accent: u32,
}

/// Plain greys, each step plain to see: a near-black window, the lighter frames on it, then cards
/// and what is selected; the slide's own ground is darker than all of them.
const DARK: Shades = Shades {
    window: 0x0e0e0e,
    ground: 0x181818,
    raised: 0x242424,
    selected: 0x2e2e2e,
    strong: 0x3a3a3a,
    button: 0x2e2e2e,
    bar: 0x1b1b1b,
    canvas: 0x0a0a0a,
    text: 0xf0f0f0,
    muted: 0xb4b4b4,
    faint: 0x9a9a9a,
    icon: 0xb8b8b8,
    accent: 0xa2bcff,
};

const LIGHT_SHADES: Shades = Shades {
    window: 0xf6f6f7,
    ground: 0xffffff,
    raised: 0xf5f5f5,
    selected: 0xe7e7e9,
    strong: 0xdddde0,
    button: 0xe7e7e9,
    bar: 0xffffff,
    canvas: 0xe9e9eb,
    text: 0x161616,
    muted: 0x5c5c5c,
    faint: 0x757575,
    icon: 0x48484d,
    accent: BLUE,
};

fn shades(dark: bool) -> &'static Shades {
    if dark { &DARK } else { &LIGHT_SHADES }
}

/// Rune Kit in this palette, for the appearance and the window's blending (the base kit's
/// see-through tokens are solved for each).
pub fn kit(dark: bool) -> &'static Kit {
    static KITS: [[OnceLock<Kit>; 2]; 2] = [const { [const { OnceLock::new() }; 2] }; 2];
    let srgb = rune::theme::blends_srgb();
    KITS[dark as usize][srgb as usize].get_or_init(|| build(dark))
}

fn build(dark: bool) -> Kit {
    let s = shades(dark);
    let rgb = Color::srgb;
    let mut k = rune_theme_opencode::kit(dark).clone();
    let c = &mut k.c;
    (c.page, c.bg_base, c.bg_deep) = (rgb(s.ground), rgb(s.ground), rgb(s.window));
    (c.layer_01, c.layer_02, c.layer_03) = (rgb(s.raised), rgb(s.selected), rgb(s.strong));
    (c.text_base, c.text_muted, c.text_faint, c.text_accent) = (rgb(s.text), rgb(s.muted), rgb(s.faint), rgb(s.accent));
    (c.icon_base, c.icon_muted, c.icon_faint) = (rgb(s.text), rgb(s.icon), rgb(s.faint));
    (c.bg_accent, c.border_focus) = (rgb(BLUE), rgb(BLUE));
    c.bg_button_neutral = rgb(s.button);
    // A pressed or picked control, and the front tab.
    c.pressed = rgb(s.selected);
    c.hover = if dark { Color::WHITE.alpha(0.06) } else { Color::BLACK.alpha(0.04) };
    let inter = |size, weight, line| TextStyle::new(size, weight).lh(line);
    (k.ty.ui, k.ty.ui_medium) = (inter(13.0, 400.0, 20.0), inter(13.0, 500.0, 20.0));
    (k.ty.small, k.ty.small_medium) = (inter(12.0, 400.0, 16.0), inter(12.0, 500.0, 16.0));
    let button = |size, radius, icon| IconButtonMetrics { size, radius, icon };
    k.metrics.icon_button = Some(BySize {
        small: button(20.0, 5.0, 14.0),
        regular: button(28.0, 7.0, 18.0),
        large: button(32.0, ROW_RADIUS, 20.0),
        ..IconButtonMetrics::kit(&k)
    });
    k
}

/// Behind a slide: darker than any chrome, so the stained tissue and the slide's own white
/// are what the eye lands on.
pub fn canvas(dark: bool) -> Color {
    Color::srgb(shades(dark).canvas)
}

/// The focused pane's ring, the measuring line, a counted box and the minimap's view: the one
/// accent the image carries, told from white glass and dark tissue alike.
pub fn accent(k: &Kit) -> Color {
    k.c.bg_accent
}

/// Tabular figures, so changing numbers keep their width.
pub fn tnum(e: El) -> El {
    e.font_features([(*b"tnum", 1)])
}

/// Something floating over the slide: an opaque surface with the kit's floating shadow.
pub fn float(k: &Kit, radius: f32, content: El) -> El {
    k.elevate(content.radius(radius).fill(Color::srgb(shades(k.dark).bar)), &k.elevation.floating)
}

/// A chip of small figures over the image.
pub fn chip(k: &Kit, content: El) -> El {
    float(k, 8.0, el().px(10.0).py(6.0).child(content))
}

pub fn chip_label(k: &Kit, s: impl Into<String>) -> El {
    tnum(text(s.into()).font(k.ty.small_medium).color(k.c.text_base))
}
