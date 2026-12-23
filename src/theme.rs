use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use eframe::egui::{Color32, Stroke, Visuals};

use crate::model::ColorTheme;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub paper: Color32,
    pub card: Color32,
    pub elevated: Color32,
    pub segment_track: Color32,
    pub segment_active: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent_bg: Color32,
    pub accent_ink: Color32,
    pub selected: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub disabled: Color32,
    pub switch_off: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub shadow_soft: Color32,
    pub shadow_strong: Color32,
}

// A. 原生石墨 (macOS System Graphite + System Blue)
pub const GRAPHITE_LIGHT: Palette = Palette {
    paper: Color32::from_rgb(245, 245, 247),
    card: Color32::from_rgb(255, 255, 255),
    elevated: Color32::from_rgb(255, 255, 255),
    segment_track: Color32::from_rgb(229, 229, 234),
    segment_active: Color32::WHITE,
    line: Color32::from_rgb(229, 229, 234),
    ink: Color32::from_rgb(29, 29, 31),
    muted: Color32::from_rgb(110, 110, 115),
    accent: Color32::from_rgb(0, 122, 255),
    on_accent_bg: Color32::from_rgb(0, 122, 255),
    accent_ink: Color32::WHITE,
    selected: Color32::from_rgb(230, 241, 255),
    field: Color32::from_rgb(242, 242, 247),
    hover: Color32::from_rgb(236, 236, 240),
    disabled: Color32::from_rgb(161, 161, 166),
    switch_off: Color32::from_rgb(199, 199, 204),
    danger: Color32::from_rgb(215, 58, 47),
    success: Color32::from_rgb(36, 138, 61),
    shadow_soft: Color32::from_black_alpha(18),
    shadow_strong: Color32::from_black_alpha(40),
};

pub const GRAPHITE_DARK: Palette = Palette {
    paper: Color32::from_rgb(30, 30, 30),
    card: Color32::from_rgb(42, 42, 44),
    elevated: Color32::from_rgb(50, 50, 54),
    segment_track: Color32::from_rgb(22, 22, 24),
    segment_active: Color32::from_rgb(66, 66, 70),
    line: Color32::from_rgb(58, 58, 60),
    ink: Color32::from_rgb(245, 245, 247),
    muted: Color32::from_rgb(152, 152, 157),
    accent: Color32::from_rgb(10, 132, 255),
    on_accent_bg: Color32::from_rgb(10, 132, 255),
    accent_ink: Color32::WHITE,
    selected: Color32::from_rgb(28, 52, 82),
    field: Color32::from_rgb(34, 34, 36),
    hover: Color32::from_rgb(52, 52, 56),
    disabled: Color32::from_rgb(99, 99, 102),
    switch_off: Color32::from_rgb(72, 72, 74),
    danger: Color32::from_rgb(255, 105, 97),
    success: Color32::from_rgb(48, 209, 88),
    shadow_soft: Color32::from_black_alpha(70),
    shadow_strong: Color32::from_black_alpha(130),
};

// B. 极简黑白 (Notion / Linear inspired)
pub const MINIMAL_LIGHT: Palette = Palette {
    paper: Color32::from_rgb(250, 250, 250),
    card: Color32::from_rgb(255, 255, 255),
    elevated: Color32::from_rgb(255, 255, 255),
    segment_track: Color32::from_rgb(235, 235, 235),
    segment_active: Color32::WHITE,
    line: Color32::from_rgb(234, 234, 234),
    ink: Color32::from_rgb(24, 24, 27),
    muted: Color32::from_rgb(113, 113, 122),
    accent: Color32::from_rgb(29, 29, 31),
    on_accent_bg: Color32::from_rgb(29, 29, 31),
    accent_ink: Color32::WHITE,
    selected: Color32::from_rgb(237, 237, 240),
    field: Color32::from_rgb(244, 244, 245),
    hover: Color32::from_rgb(240, 240, 242),
    disabled: Color32::from_rgb(161, 161, 170),
    switch_off: Color32::from_rgb(200, 200, 204),
    danger: Color32::from_rgb(185, 28, 28),
    success: Color32::from_rgb(21, 128, 61),
    shadow_soft: Color32::from_black_alpha(16),
    shadow_strong: Color32::from_black_alpha(38),
};

pub const MINIMAL_DARK: Palette = Palette {
    paper: Color32::from_rgb(22, 22, 24),
    card: Color32::from_rgb(34, 34, 37),
    elevated: Color32::from_rgb(42, 42, 46),
    segment_track: Color32::from_rgb(15, 15, 17),
    segment_active: Color32::from_rgb(56, 56, 62),
    line: Color32::from_rgb(50, 50, 54),
    ink: Color32::from_rgb(242, 242, 247),
    muted: Color32::from_rgb(156, 156, 164),
    accent: Color32::from_rgb(242, 242, 247),
    on_accent_bg: Color32::from_rgb(242, 242, 247),
    accent_ink: Color32::from_rgb(22, 22, 24),
    selected: Color32::from_rgb(50, 50, 56),
    field: Color32::from_rgb(26, 26, 29),
    hover: Color32::from_rgb(44, 44, 48),
    disabled: Color32::from_rgb(92, 92, 98),
    switch_off: Color32::from_rgb(68, 68, 72),
    danger: Color32::from_rgb(248, 113, 113),
    success: Color32::from_rgb(74, 222, 128),
    shadow_soft: Color32::from_black_alpha(72),
    shadow_strong: Color32::from_black_alpha(140),
};

// C. 温润纸感 (Bear / Things inspired)
pub const PAPER_LIGHT: Palette = Palette {
    paper: Color32::from_rgb(248, 247, 244),
    card: Color32::from_rgb(255, 255, 255),
    elevated: Color32::from_rgb(255, 254, 252),
    segment_track: Color32::from_rgb(233, 231, 225),
    segment_active: Color32::WHITE,
    line: Color32::from_rgb(230, 228, 222),
    ink: Color32::from_rgb(40, 38, 35),
    muted: Color32::from_rgb(112, 108, 101),
    accent: Color32::from_rgb(43, 91, 132),
    on_accent_bg: Color32::from_rgb(43, 91, 132),
    accent_ink: Color32::WHITE,
    selected: Color32::from_rgb(228, 235, 242),
    field: Color32::from_rgb(241, 239, 234),
    hover: Color32::from_rgb(237, 235, 229),
    disabled: Color32::from_rgb(166, 162, 155),
    switch_off: Color32::from_rgb(200, 196, 189),
    danger: Color32::from_rgb(179, 58, 42),
    success: Color32::from_rgb(46, 125, 76),
    shadow_soft: Color32::from_black_alpha(18),
    shadow_strong: Color32::from_black_alpha(40),
};

pub const PAPER_DARK: Palette = Palette {
    paper: Color32::from_rgb(28, 27, 25),
    card: Color32::from_rgb(39, 38, 35),
    elevated: Color32::from_rgb(48, 46, 42),
    segment_track: Color32::from_rgb(20, 19, 17),
    segment_active: Color32::from_rgb(62, 60, 55),
    line: Color32::from_rgb(56, 54, 50),
    ink: Color32::from_rgb(239, 236, 230),
    muted: Color32::from_rgb(158, 154, 146),
    accent: Color32::from_rgb(106, 161, 204),
    on_accent_bg: Color32::from_rgb(62, 118, 162),
    accent_ink: Color32::WHITE,
    selected: Color32::from_rgb(44, 58, 72),
    field: Color32::from_rgb(32, 31, 28),
    hover: Color32::from_rgb(50, 48, 44),
    disabled: Color32::from_rgb(98, 94, 88),
    switch_off: Color32::from_rgb(76, 73, 68),
    danger: Color32::from_rgb(232, 118, 100),
    success: Color32::from_rgb(98, 186, 128),
    shadow_soft: Color32::from_black_alpha(70),
    shadow_strong: Color32::from_black_alpha(130),
};

static IS_DARK: AtomicBool = AtomicBool::new(false);
static SCHEME: AtomicU8 = AtomicU8::new(0);

pub fn set_state(dark: bool, scheme: ColorTheme) {
    IS_DARK.store(dark, Ordering::Relaxed);
    SCHEME.store(scheme.code() as u8, Ordering::Relaxed);
}

pub fn palette() -> Palette {
    let dark = IS_DARK.load(Ordering::Relaxed);
    match (SCHEME.load(Ordering::Relaxed), dark) {
        (1, false) => MINIMAL_LIGHT,
        (1, true) => MINIMAL_DARK,
        (2, false) => PAPER_LIGHT,
        (2, true) => PAPER_DARK,
        (_, false) => GRAPHITE_LIGHT,
        (_, true) => GRAPHITE_DARK,
    }
}

pub fn paper() -> Color32 {
    palette().paper
}
pub fn card() -> Color32 {
    palette().card
}
pub fn elevated() -> Color32 {
    palette().elevated
}
pub fn line() -> Color32 {
    palette().line
}
pub fn ink() -> Color32 {
    palette().ink
}
pub fn muted() -> Color32 {
    palette().muted
}
pub fn accent() -> Color32 {
    palette().accent
}
pub fn on_accent_bg() -> Color32 {
    palette().on_accent_bg
}
pub fn accent_ink() -> Color32 {
    palette().accent_ink
}
pub fn selected() -> Color32 {
    palette().selected
}
pub fn field() -> Color32 {
    palette().field
}
pub fn hover() -> Color32 {
    palette().hover
}
pub fn switch_off() -> Color32 {
    palette().switch_off
}
pub fn danger() -> Color32 {
    palette().danger
}
pub fn success() -> Color32 {
    palette().success
}
pub fn shadow_strong() -> Color32 {
    palette().shadow_strong
}

pub fn visuals(dark: bool, scheme: ColorTheme) -> Visuals {
    set_state(dark, scheme);
    let p = palette();
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.window_fill = p.paper;
    visuals.panel_fill = p.paper;
    visuals.extreme_bg_color = p.card;
    visuals.faint_bg_color = p.field;
    visuals.override_text_color = Some(p.ink);
    visuals.window_stroke = Stroke::new(1.0, p.line);
    visuals.selection.bg_fill = p.selected;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    visuals.widgets.noninteractive.fg_stroke.color = p.muted;
    for (widget, fill, border) in [
        (&mut visuals.widgets.inactive, p.card, p.line),
        (&mut visuals.widgets.hovered, p.hover, p.line),
        (&mut visuals.widgets.active, p.selected, p.accent),
        (&mut visuals.widgets.open, p.field, p.line),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, border);
        widget.fg_stroke.color = p.ink;
        widget.corner_radius = 7.into();
    }
    visuals
}
