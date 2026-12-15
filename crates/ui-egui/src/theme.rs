//! Design system: themes, colour tokens, radii, typography.
//!
//! - **Pro Medium Gray** (default) and **Pro Dark**: flat panels with compact tab strips.
//! - **Studio** and **Studio Light**: rounded cards and a violet accent on very dark and light surfaces.
//! - **Classic**: a deliberately Windows-2000-era look (grey bevels, square corners, navy selection)
//!   for people who prefer it.
//!
//! Widgets read [`Tokens::get`] instead of hard-coding colours, so every theme applies everywhere.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use photocraft_engine::prefs::UiFontSize;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub mod palette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeKind {
    /// Photoshop-style Spectrum dark: flat charcoal panels, tab strips, blue accents (darkest brightness).
    Pro,
    /// Photoshop's default (second) interface brightness: #535353 panels, #282828 canvas (default).
    #[default]
    ProMedium,
    Studio,
    StudioLight,
    Classic,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 5] = [ThemeKind::Pro, ThemeKind::ProMedium, ThemeKind::Studio, ThemeKind::StudioLight, ThemeKind::Classic];
    pub(crate) const fn is_studio(self) -> bool {
        matches!(self, Self::Studio | Self::StudioLight)
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Pro => "Pro (Dark)",
            ThemeKind::ProMedium => "Pro (Medium Gray)",
            ThemeKind::Studio => "Studio (Dark)",
            ThemeKind::StudioLight => "Studio (Light)",
            ThemeKind::Classic => "Classic",
        }
    }
    /// The canonical name: `ui.set {theme}` accepts it and the Window › Theme commands are
    /// `window.theme.<id>`.
    pub fn id(self) -> &'static str {
        match self {
            ThemeKind::Pro => "pro",
            ThemeKind::ProMedium => "proMedium",
            ThemeKind::Studio => "studio",
            ThemeKind::StudioLight => "studioLight",
            ThemeKind::Classic => "classic",
        }
    }
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().replace([' ', '_', '-', '(', ')'], "").as_str() {
            "pro" | "prodark" | "photoshop" | "dark" => Some(ThemeKind::Pro),
            "promedium" | "promediumgray" | "medium" | "mediumgray" => Some(ThemeKind::ProMedium),
            "studio" | "studiodark" => Some(ThemeKind::Studio),
            "studiolight" | "light" => Some(ThemeKind::StudioLight),
            "classic" | "win2000" | "retro" => Some(ThemeKind::Classic),
            _ => None,
        }
    }
}

/// Colour and shape tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub kind: ThemeKind,
    /// Window chrome (title bar, toolbars).
    pub chrome: Color32,
    /// Canvas surround.
    pub canvas: Color32,
    /// Dot colour of the canvas grid pattern.
    pub canvas_dot: Color32,
    /// Dock background (behind cards).
    pub dock: Color32,
    /// Cards / panels.
    pub card: Color32,
    pub card_border: Color32,
    /// Inputs, fields, dropdowns.
    pub field: Color32,
    /// Quiet decorative edges, also used by tracks and previews.
    pub field_border: Color32,
    /// Boundary for an interactive field whose shape needs to be legible on its own.
    pub input_border: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub icon: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub accent_border: Color32,
    pub accent_text: Color32,
    pub separator: Color32,
    pub shadow: Color32,
    pub primary_bg: Color32,
    pub primary_text: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub radius_sm: f32,
    pub radius: f32,
    pub radius_lg: f32,
    /// Classic theme draws 3D bevels instead of flat fills.
    pub bevel: bool,
    /// Pro (Photoshop-grammar) layout: tab strips, flat panels, checkboxes, pill buttons.
    pub pro: bool,
    /// Recessed tab-strip background.
    pub tab_strip: Color32,
    /// Selected list row (layers, history).
    pub row_selected: Color32,
    /// Scope plot background (histogram, vectorscope, clipping diagnostics).
    pub histogram_bg: Color32,
    /// Channel intensity of scope outlines and hue markers.
    pub histogram_level: u8,
    /// The custom title bar's Close button while hovered (Windows' red), and its glyph.
    pub caption_close: Color32,
    pub caption_close_text: Color32,
}

impl Tokens {
    /// A visible editing-area mask, at 30% opacity, independent of the image's paint colour.
    pub(crate) fn area_feedback(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.danger.r(), self.danger.g(), self.danger.b(), 77)
    }

    /// A neutral elevation ring outside the document boundary.
    pub(crate) fn studio_document_ring(&self) -> Color32 {
        if self.dark() { Color32::from_white_alpha(20) } else { Color32::from_black_alpha(15) }
    }

    pub fn for_kind(kind: ThemeKind) -> Self {
        match kind {
            // Sampled from Photoshop 2026's default brightness (raw display values).
            ThemeKind::ProMedium => Tokens {
                kind,
                chrome: Color32::from_rgb(83, 83, 83),
                dock: Color32::from_rgb(66, 66, 66),
                card: Color32::from_rgb(83, 83, 83),
                card_border: Color32::from_rgb(66, 66, 66),
                field: Color32::from_rgb(69, 69, 69),
                field_border: Color32::from_rgb(104, 104, 104),
                input_border: Color32::from_rgb(104, 104, 104),
                hover: Color32::from_rgb(98, 98, 98),
                pressed: Color32::from_rgb(112, 112, 112),
                text: Color32::from_rgb(238, 238, 238),
                text_dim: Color32::from_rgb(212, 212, 212),
                text_faint: Color32::from_rgb(160, 160, 160),
                icon: Color32::from_rgb(226, 226, 226),
                accent_soft: Color32::from_rgb(110, 110, 110),
                separator: Color32::from_rgb(62, 62, 62),
                tab_strip: Color32::from_rgb(74, 74, 74),
                row_selected: Color32::from_rgb(107, 107, 107),
                ..Tokens::for_kind(ThemeKind::Pro)
            },
            ThemeKind::Pro => Tokens {
                kind,
                chrome: Color32::from_rgb(50, 50, 50),
                canvas: Color32::from_rgb(40, 40, 40),
                canvas_dot: Color32::from_rgb(40, 40, 40),
                dock: Color32::from_rgb(30, 30, 30),
                card: Color32::from_rgb(50, 50, 50),
                card_border: Color32::from_rgb(30, 30, 30),
                field: Color32::from_rgb(36, 36, 36),
                field_border: Color32::from_rgb(74, 74, 74),
                input_border: Color32::from_rgb(74, 74, 74),
                hover: Color32::from_rgb(66, 66, 66),
                pressed: Color32::from_rgb(78, 78, 78),
                text: Color32::from_rgb(222, 222, 222),
                text_dim: Color32::from_rgb(178, 178, 178),
                text_faint: Color32::from_rgb(128, 128, 128),
                icon: Color32::from_rgb(200, 200, 200),
                accent: Color32::from_rgb(55, 142, 240),
                accent_soft: Color32::from_rgb(78, 78, 78),
                accent_border: Color32::from_rgb(55, 142, 240),
                accent_text: Color32::WHITE,
                separator: Color32::from_rgb(30, 30, 30),
                shadow: Color32::from_black_alpha(150),
                primary_bg: Color32::from_rgb(55, 142, 240),
                primary_text: Color32::WHITE,
                danger: Color32::from_rgb(236, 91, 98),
                warning: Color32::from_rgb(232, 176, 70),
                radius_sm: 3.0,
                radius: 4.0,
                radius_lg: 6.0,
                bevel: false,
                pro: true,
                tab_strip: Color32::from_rgb(38, 38, 38),
                row_selected: Color32::from_rgb(82, 82, 82),
                histogram_bg: Color32::from_rgb(40, 40, 40),
                histogram_level: 225,
                caption_close: Color32::from_rgb(196, 43, 28),
                caption_close_text: Color32::WHITE,
            },
            ThemeKind::Studio => Tokens {
                kind,
                chrome: Color32::from_rgb(28, 29, 34),
                canvas: Color32::from_rgb(17, 18, 22),
                canvas_dot: Color32::from_rgb(49, 51, 60),
                dock: Color32::from_rgb(23, 24, 29),
                card: Color32::from_rgb(36, 37, 44),
                card_border: Color32::from_rgb(53, 54, 63),
                field: Color32::from_rgb(44, 46, 54),
                field_border: Color32::from_rgb(68, 70, 83),
                input_border: Color32::from_rgb(143, 146, 161),
                hover: Color32::from_rgb(53, 55, 65),
                pressed: Color32::from_rgb(65, 68, 81),
                text: Color32::from_rgb(239, 240, 245),
                text_dim: Color32::from_rgb(192, 195, 206),
                text_faint: Color32::from_rgb(179, 183, 199),
                icon: Color32::from_rgb(212, 215, 226),
                accent: Color32::from_rgb(145, 130, 250),
                accent_soft: Color32::from_rgba_unmultiplied(145, 130, 250, 56),
                accent_border: Color32::from_rgb(174, 163, 255),
                accent_text: Color32::from_rgb(216, 208, 255),
                separator: Color32::from_rgb(52, 54, 66),
                shadow: Color32::from_black_alpha(112),
                primary_bg: Color32::from_rgb(237, 234, 255),
                primary_text: Color32::from_rgb(36, 30, 57),
                danger: Color32::from_rgb(255, 152, 154),
                warning: Color32::from_rgb(244, 193, 111),
                radius_sm: 6.0,
                radius: 8.0,
                radius_lg: 12.0,
                bevel: false,
                pro: false,
                tab_strip: Color32::from_rgb(30, 32, 39),
                row_selected: Color32::from_rgba_unmultiplied(145, 130, 250, 56),
                histogram_bg: Color32::from_rgb(14, 14, 15),
                histogram_level: 225,
                caption_close: Color32::from_rgb(196, 43, 28),
                caption_close_text: Color32::WHITE,
            },
            ThemeKind::StudioLight => Tokens {
                kind,
                chrome: Color32::from_rgb(248, 249, 251),
                canvas: Color32::from_rgb(227, 229, 233),
                canvas_dot: Color32::from_rgb(197, 201, 209),
                dock: Color32::from_rgb(235, 237, 242),
                card: Color32::from_rgb(253, 253, 254),
                card_border: Color32::from_rgb(224, 226, 233),
                field: Color32::from_rgb(241, 242, 246),
                field_border: Color32::from_rgb(209, 212, 221),
                input_border: Color32::from_rgb(120, 124, 139),
                hover: Color32::from_rgb(232, 235, 242),
                pressed: Color32::from_rgb(222, 226, 235),
                text: Color32::from_rgb(32, 34, 43),
                text_dim: Color32::from_rgb(77, 82, 98),
                text_faint: Color32::from_rgb(85, 90, 104),
                icon: Color32::from_rgb(65, 70, 87),
                accent: Color32::from_rgb(88, 70, 199),
                accent_soft: Color32::from_rgba_unmultiplied(88, 70, 199, 33),
                accent_border: Color32::from_rgb(88, 70, 199),
                accent_text: Color32::from_rgb(70, 53, 169),
                separator: Color32::from_rgb(217, 220, 228),
                shadow: Color32::from_black_alpha(36),
                primary_bg: Color32::from_rgb(41, 38, 61),
                primary_text: Color32::WHITE,
                danger: Color32::from_rgb(174, 56, 63),
                warning: Color32::from_rgb(133, 85, 9),
                radius_sm: 6.0,
                radius: 8.0,
                radius_lg: 12.0,
                bevel: false,
                pro: false,
                tab_strip: Color32::from_rgb(232, 235, 241),
                row_selected: Color32::from_rgba_unmultiplied(88, 70, 199, 33),
                histogram_bg: Color32::from_gray(40),
                histogram_level: 240,
                caption_close: Color32::from_rgb(196, 43, 28),
                caption_close_text: Color32::WHITE,
            },
            ThemeKind::Classic => Tokens {
                kind,
                chrome: Color32::from_rgb(212, 208, 200),
                canvas: Color32::from_rgb(128, 128, 128),
                canvas_dot: Color32::from_rgb(128, 128, 128),
                dock: Color32::from_rgb(212, 208, 200),
                card: Color32::from_rgb(212, 208, 200),
                card_border: Color32::from_rgb(128, 128, 128),
                field: Color32::WHITE,
                field_border: Color32::from_rgb(128, 128, 128),
                input_border: Color32::from_rgb(128, 128, 128),
                hover: Color32::from_rgb(226, 222, 214),
                pressed: Color32::from_rgb(190, 186, 178),
                text: Color32::BLACK,
                text_dim: Color32::from_rgb(64, 64, 64),
                text_faint: Color32::from_rgb(128, 128, 128),
                icon: Color32::BLACK,
                accent: Color32::from_rgb(10, 36, 106),
                accent_soft: Color32::from_rgb(10, 36, 106),
                accent_border: Color32::from_rgb(10, 36, 106),
                accent_text: Color32::WHITE,
                separator: Color32::from_rgb(128, 128, 128),
                shadow: Color32::from_black_alpha(0),
                primary_bg: Color32::from_rgb(212, 208, 200),
                primary_text: Color32::BLACK,
                danger: Color32::from_rgb(160, 0, 0),
                warning: Color32::from_rgb(128, 96, 0),
                radius_sm: 0.0,
                radius: 0.0,
                radius_lg: 0.0,
                bevel: true,
                pro: false,
                tab_strip: Color32::from_rgb(212, 208, 200),
                row_selected: Color32::from_rgb(10, 36, 106),
                histogram_bg: Color32::from_gray(40),
                histogram_level: 240,
                caption_close: Color32::from_rgb(196, 43, 28),
                caption_close_text: Color32::WHITE,
            },
        }
    }

    /// Tokens for the active theme (stored in egui's context data by [`apply`]).
    pub fn get(ctx: &egui::Context) -> Tokens {
        ctx.data(|d| d.get_temp::<Tokens>(egui::Id::new("photocraft-theme"))).unwrap_or_else(|| Tokens::for_kind(ThemeKind::Studio))
    }

    /// Thin RGB outlines; the filled bands use the same hues with subdued coverage.
    pub fn histogram_color(&self, mask: u8) -> Color32 {
        let v = self.histogram_level;
        Color32::from_rgb(if mask & 1 != 0 { v } else { 0 }, if mask & 2 != 0 { v } else { 0 }, if mask & 4 != 0 { v } else { 0 })
    }

    pub fn histogram_fill(&self, mask: u8) -> Color32 {
        self.histogram_color(mask).gamma_multiply(0.3)
    }

    /// Analysis colours are semantic hues, independent of the application accent palette.
    pub fn scope_hue(&self, h: f32, s: f32) -> Color32 {
        let v = f32::from(self.histogram_level) / 255.0;
        let f = |offset: f32| {
            let k = (offset + h * 6.0).rem_euclid(6.0);
            (v * (1.0 - s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8
        };
        Color32::from_rgb(f(5.0), f(3.0), f(1.0))
    }

    pub fn histogram_background(&self) -> Color32 {
        self.histogram_bg
    }

    pub fn dark(&self) -> bool {
        matches!(self.kind, ThemeKind::Studio | ThemeKind::Pro | ThemeKind::ProMedium)
    }
}

/// Register Inter (UI) and JetBrains Mono (numbers) plus named weights.
pub fn install_fonts(ctx: &egui::Context) {
    install_fonts_with(ctx, crate::cjk_fonts::Sources::system());
}

/// [`install_fonts`] with the CJK fallback fonts taken from `cjk` (tests swap the sources).
pub fn install_fonts_with(ctx: &egui::Context, cjk: crate::cjk_fonts::Sources) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "Inter", photocraft_text::fonts::INTER_REGULAR);
    add(&mut fonts, "Inter-Medium", photocraft_text::fonts::INTER_MEDIUM);
    add(&mut fonts, "Inter-SemiBold", photocraft_text::fonts::INTER_SEMIBOLD);
    add(&mut fonts, "JetBrainsMono", photocraft_text::fonts::JETBRAINS_MONO_REGULAR);
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "Inter".to_owned());
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "JetBrainsMono".to_owned());
    // Named weights fall back to the default stack for missing glyphs.
    let fallback: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    for (fam, primary) in [("medium", "Inter-Medium"), ("semibold", "Inter-SemiBold")] {
        let mut stack = vec![primary.to_owned()];
        stack.extend(fallback.iter().cloned());
        fonts.families.insert(FontFamily::Name(fam.into()), stack);
    }
    let size = ui_font_size(ctx);
    for (name, data) in &mut fonts.font_data {
        size_ui_font(ctx, name, Arc::make_mut(data));
    }
    ctx.set_fonts(fonts);
    ctx.add_plugin(UiFontSizePlugin { applied: size });
    // Japanese / Chinese / Korean fallback fonts (craft-fonts' Japanese ones if built in, then
    // the system's) are registered on demand (cjk_fonts.rs).
    crate::cjk_fonts::install_with(ctx, cjk);
}

fn ui_fonts_id() -> egui::Id {
    egui::Id::new("photocraft-ui-fonts")
}

fn ui_font_size(ctx: &egui::Context) -> UiFontSize {
    ctx.data(|d| d.get_temp::<UiFontSize>(ui_fonts_id())).unwrap_or_default()
}

fn font_scale(size: UiFontSize) -> f32 {
    match size {
        UiFontSize::Tiny => 10.0 / 12.0,
        UiFontSize::Small => 1.0,
        UiFontSize::Medium => 14.0 / 12.0,
        UiFontSize::Large => 16.0 / 12.0,
    }
}

/// Register the original multiplier before sizing a face, including lazy CJK fallbacks.
pub(crate) fn size_ui_font(ctx: &egui::Context, name: &str, data: &mut FontData) {
    ctx.data_mut(|d| d.insert_temp(ui_fonts_id().with(name), data.tweak.scale));
    data.tweak.scale *= font_scale(ui_font_size(ctx));
}

/// Apply Interface › UI Font Size independently of display/canvas zoom. Scaling the registered
/// faces covers explicit RichText and painter font sizes as well as egui's text styles. egui
/// 0.36 uses these tweaks in shaping and row metrics; the layout tests below guard that contract.
pub(crate) fn set_ui_font_size(ctx: &egui::Context, size: UiFontSize) {
    if ui_font_size(ctx) == size {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(ui_fonts_id(), size));
    ctx.request_repaint();
}

/// Font access is valid after the first pass, including when preferences load before it.
/// Keep only the original multipliers, not a second copy of large system font files.
struct UiFontSizePlugin {
    applied: UiFontSize,
}

impl egui::Plugin for UiFontSizePlugin {
    fn debug_name(&self) -> &'static str {
        "photocraft-ui-font-size"
    }

    fn output_hook(&mut self, ctx: &egui::Context, _output: &mut egui::FullOutput) {
        let size = ui_font_size(ctx);
        if size == self.applied {
            return;
        }
        // Start from the current stack so lazily registered fallback faces are retained.
        let mut fonts = ctx.fonts(|f| f.definitions().clone());
        for (name, data) in &mut fonts.font_data {
            let id = ui_fonts_id().with(name);
            let original = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(data.tweak.scale / font_scale(self.applied));
            ctx.data_mut(|d| d.insert_temp(id, original));
            Arc::make_mut(data).tweak.scale = original * font_scale(size);
        }
        ctx.set_fonts(fonts);
        self.applied = size;
        ctx.request_repaint();
    }
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Classic scrollbars share the panel's warm grey family, without using the
/// black text and white input colours as a high-contrast stripe.
pub(crate) struct ScrollbarColors {
    pub track: Color32,
    pub idle: Color32,
    pub hover: Color32,
    pub active: Color32,
}

pub(crate) const CLASSIC_SCROLLBAR_COLORS: ScrollbarColors = ScrollbarColors {
    track: Color32::from_rgb(220, 216, 208),
    idle: Color32::from_rgb(118, 114, 106),
    hover: Color32::from_rgb(100, 96, 88),
    active: Color32::from_rgb(82, 78, 70),
};

/// Contact and ambient layers for the Studio Light document drop shadow.
/// Each layer carries an inset because egui's shadow spread cannot be negative.
pub(crate) const STUDIO_DOCUMENT_SHADOWS: [(egui::Shadow, f32); 2] = [
    (egui::Shadow { offset: [0, 1], blur: 2, spread: 0, color: Color32::from_black_alpha(15) }, 1.0),
    (egui::Shadow { offset: [0, 2], blur: 4, spread: 0, color: Color32::from_black_alpha(10) }, 0.0),
];

/// Apply a theme to egui's global style and publish its tokens.
pub fn apply(ctx: &egui::Context, kind: ThemeKind) {
    palette::invalidate(ctx);
    apply_tokens(ctx, Tokens::for_kind(kind));
}

/// Apply a resolved token set, retaining the shared built-in geometry and typography.
fn apply_tokens(ctx: &egui::Context, t: Tokens) {
    let kind = t.kind;
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("photocraft-theme"), t));
    let mut v = if t.dark() { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = t.chrome;
    v.window_fill = t.card;
    v.window_stroke = Stroke::new(1.0, t.card_border);
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.card;
    v.code_bg_color = t.field;
    v.override_text_color = Some(t.text);
    v.hyperlink_color = t.accent;
    v.warn_fg_color = t.warning;
    v.error_fg_color = t.danger;
    v.window_corner_radius = CornerRadius::same(t.radius_lg as u8);
    v.menu_corner_radius = CornerRadius::same(t.radius as u8);
    v.window_shadow = egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: t.shadow };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: t.shadow };
    v.selection.bg_fill = if t.bevel || t.pro { t.accent } else { t.accent_soft };
    // egui shares this stroke between the focused text-field outline and selected text.
    v.selection.stroke = Stroke::new(if kind.is_studio() { 2.0 } else { 1.0 }, t.accent_text);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.striped = false;
    let r = CornerRadius::same(t.radius_sm as u8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.card;
    w.noninteractive.weak_bg_fill = t.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.separator);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text_dim);
    w.noninteractive.corner_radius = r;
    for (wv, bg, stroke) in [
        (&mut w.inactive, t.field, t.input_border),
        (&mut w.hovered, t.hover, t.input_border),
        (&mut w.active, t.pressed, t.accent_border),
        (&mut w.open, t.hover, t.input_border),
    ] {
        wv.bg_fill = bg;
        wv.weak_bg_fill = bg;
        wv.bg_stroke = if t.bevel { Stroke::new(1.0, Color32::from_gray(64)) } else { Stroke::new(1.0, stroke) };
        wv.fg_stroke = Stroke::new(1.0, t.text);
        wv.corner_radius = r;
        wv.expansion = 0.0;
    }
    if kind.is_studio() {
        // egui uses active visuals for keyboard focus as well as pointer-down.
        w.active.bg_stroke.width = 2.0;
        w.open.bg_fill = t.pressed;
        w.open.weak_bg_fill = t.pressed;
    }
    if kind == ThemeKind::Classic {
        // egui ScrollArea takes its track from extreme_bg_color and its handle
        // from these widget strokes. Keep actual text and input fills intact.
        v.extreme_bg_color = CLASSIC_SCROLLBAR_COLORS.track;
        v.text_edit_bg_color = Some(t.field);
        v.widgets.inactive.fg_stroke.color = CLASSIC_SCROLLBAR_COLORS.idle;
        v.widgets.hovered.fg_stroke.color = CLASSIC_SCROLLBAR_COLORS.hover;
        v.widgets.active.fg_stroke.color = CLASSIC_SCROLLBAR_COLORS.active;
    }
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(10.5)),
            (TextStyle::Body, FontId::proportional(if t.pro { 12.0 } else { 12.5 })),
            (TextStyle::Button, FontId::proportional(if t.pro { 12.0 } else { 12.5 })),
            (TextStyle::Heading, semibold(15.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size = egui::vec2(24.0, 24.0);
        s.spacing.slider_width = 150.0;
        s.spacing.combo_width = 120.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        // 18px heading + 16px vertical margin, instead of the former 50px title.
        s.spacing.window_margin = egui::Margin::symmetric(16, 8);
        s.spacing.icon_width = 14.0;
        s.visuals.indent_has_left_vline = false;
        s.interaction.tooltip_delay = TOOLTIP_DELAY;
        // Keep the scroll track and handle visible while idle in every theme.  Solid bars use
        // the inactive widget background by default; foreground_color switches the handle to
        // the inactive foreground, which remains readable on both dark and light
        // panel surfaces.
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.foreground_color = true;
        // Menu scroll areas retain an overlay gutter to preserve submenu alignment. They must
        // keep the same visible handle even when they locally switch `floating` back on.
        s.spacing.scroll.dormant_handle_opacity = 1.0;
        s.spacing.scroll.active_handle_opacity = 1.0;
        s.spacing.scroll.interact_handle_opacity = 1.0;
        s.spacing.tooltip_width = 280.0;
    });
}

/// Seconds the pointer rests on a control before its tooltip shows.
pub const TOOLTIP_DELAY: f32 = 0.35;

/// Vertical gap between stacked control rows in panels (Properties fields, the Layers panel's
/// Opacity and Fill rows); docks zero egui's item spacing, so rows add this themselves.
pub const ROW_GAP: f32 = 4.0;

pub fn canvas_bg(t: &Tokens) -> Color32 {
    t.canvas
}

#[cfg(test)]
#[path = "theme/studio_tests.rs"]
mod studio_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn text_sizes(ctx: &egui::Context) -> Vec<egui::Vec2> {
        let mut sizes = Vec::new();
        // The plugin queues changed fonts at the end of a pass; egui applies them next pass.
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        ctx.run_ui(Default::default(), |ui| {
            // Include custom painter fonts and explicit RichText sizes, not just text styles.
            for font in [FontId::proportional(11.5), medium(12.0), semibold(15.0), mono(12.0), TextStyle::Body.resolve(ui.style())] {
                sizes.push(ui.painter().layout_no_wrap("Interface 123".into(), font, Color32::WHITE).size());
            }
            sizes.push(ui.label(egui::RichText::new("Interface 123").size(13.0)).rect.size());
        })
        .textures_delta
        .clear();
        sizes
    }

    #[test]
    fn ui_font_sizes_scale_shaping_and_row_height_without_accumulating() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply(&ctx, ThemeKind::Pro);
        let original = text_sizes(&ctx);
        let definitions = ctx.fonts(|f| f.definitions().clone());
        for size in [UiFontSize::Tiny, UiFontSize::Small, UiFontSize::Medium, UiFontSize::Large, UiFontSize::Tiny, UiFontSize::Small] {
            set_ui_font_size(&ctx, size);
            let measured = text_sizes(&ctx);
            for (before, after) in original.iter().zip(&measured) {
                let expected = *before * font_scale(size);
                assert!((after.x - expected.x).abs() < 1.0, "{size:?}: width {after:?} vs {expected:?}");
                // egui rounds ascent/descent and the final row height to pixels separately.
                assert!((after.y - expected.y).abs() < 1.1, "{size:?}: height {after:?} vs {expected:?}");
            }
            set_ui_font_size(&ctx, size);
            assert_eq!(text_sizes(&ctx), measured, "setting the same size twice is stable");
        }
        assert_eq!(ctx.fonts(|f| f.definitions().clone()), definitions, "Small restores original font tweaks exactly");
        assert_eq!(ctx.zoom_factor(), 1.0);
    }

    #[test]
    fn theme_names_parse() {
        assert_eq!(ThemeKind::from_name("Classic"), Some(ThemeKind::Classic));
        assert_eq!(ThemeKind::from_name("studio (light)"), Some(ThemeKind::StudioLight));
        assert_eq!(ThemeKind::from_name("dark"), Some(ThemeKind::Pro));
        assert_eq!(ThemeKind::from_name("studio"), Some(ThemeKind::Studio));
        assert_eq!(ThemeKind::from_name("Pro (Medium Gray)"), Some(ThemeKind::ProMedium));
        let m = Tokens::for_kind(ThemeKind::ProMedium);
        assert!(m.pro && m.dark() && m.kind == ThemeKind::ProMedium && m.card == Color32::from_rgb(83, 83, 83));
        assert_eq!(ThemeKind::from_name("neon"), None);
    }

    #[test]
    fn studio_text_contrast_is_high() {
        let t = Tokens::for_kind(ThemeKind::Studio);
        let p = Tokens::for_kind(ThemeKind::Pro);
        assert!(p.pro && !t.pro);
        let lum = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
        assert!(lum(t.text) - lum(t.card) > 180.0);
        assert!(lum(t.text_dim) - lum(t.card) > 90.0);
    }

    #[test]
    fn scrollbars_are_solid_and_use_a_foreground_handle() {
        let ctx = egui::Context::default();
        for kind in ThemeKind::ALL {
            apply(&ctx, kind);
            let style = ctx.global_style();
            assert!(!style.spacing.scroll.floating, "{kind:?}: scrollbar must stay visible while idle");
            assert!(style.spacing.scroll.foreground_color, "{kind:?}: scrollbar thumb must use a high-contrast foreground");
        }
    }

    #[test]
    fn classic_scrollbars_use_warm_greys_without_recoloring_text_or_input_fills() {
        let ctx = egui::Context::default();
        let luminance = |color: Color32| {
            let linear = |channel: u8| {
                let value = channel as f32 / 255.0;
                if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        };
        for kind in ThemeKind::ALL {
            apply(&ctx, kind);
            let style = ctx.global_style();
            let visuals = &style.visuals;
            let t = Tokens::for_kind(kind);
            assert_eq!(visuals.text_color(), t.text);
            assert_eq!(visuals.text_edit_bg_color(), t.field);
            assert_eq!(style.spacing.scroll.dormant_handle_opacity, 1.0);
            assert_eq!(style.spacing.scroll.active_handle_opacity, 1.0);
            assert_eq!(style.spacing.scroll.interact_handle_opacity, 1.0);
            if kind != ThemeKind::Classic {
                assert_eq!(visuals.extreme_bg_color, t.field);
                for state in [&visuals.widgets.inactive, &visuals.widgets.hovered, &visuals.widgets.active] {
                    assert_eq!(state.fg_stroke.color, t.text, "{kind:?} keeps its existing scroll colours");
                }
                continue;
            }
            let colors = CLASSIC_SCROLLBAR_COLORS;
            assert_eq!(visuals.extreme_bg_color, colors.track);
            let mut previous = luminance(colors.track);
            for (state, expected) in
                [(&visuals.widgets.inactive, colors.idle), (&visuals.widgets.hovered, colors.hover), (&visuals.widgets.active, colors.active)]
            {
                let color = state.fg_stroke.color;
                assert_eq!(color, expected);
                assert_eq!(color.a(), 255);
                assert!(color.r() > color.g() && color.g() > color.b());
                let light = luminance(color);
                assert!(light < previous, "hover and drag become progressively darker");
                assert!((luminance(colors.track) + 0.05) / (light + 0.05) >= 3.0, "the idle thumb remains distinguishable from its track");
                previous = light;
            }
            assert!((i16::from(colors.track.r()) - i16::from(t.card.r())).abs() <= 12);
        }
    }

    #[test]
    fn both_scroll_handles_are_painted_after_idle_without_pointer_in_every_theme() {
        for kind in ThemeKind::ALL {
            for overlay in [false, true] {
                let ctx = egui::Context::default();
                apply(&ctx, kind);
                let mut output = egui::FullOutput::default();
                for frame in 0..8 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 240.0))),
                        time: Some(frame as f64),
                        ..Default::default()
                    };
                    output = ctx.run_ui(input, |ui| {
                        ui.spacing_mut().scroll.floating = overlay;
                        egui::ScrollArea::both().max_width(200.0).max_height(120.0).auto_shrink([false, false]).show(ui, |ui| {
                            ui.allocate_space(egui::vec2(600.0, 500.0));
                        });
                    });
                    output.textures_delta.clear();
                }
                let foreground = if kind == ThemeKind::Classic { CLASSIC_SCROLLBAR_COLORS.idle } else { Tokens::for_kind(kind).text };
                let handles: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.fill == foreground && r.rect.width().min(r.rect.height()) <= 6.0 => Some(r.rect),
                        _ => None,
                    })
                    .collect();
                assert_eq!(handles.len(), 2, "{kind:?}, overlay={overlay}: both handles must still be painted after seven seconds without pointer input");
                assert!(handles.iter().any(|r| r.width() > r.height()));
                assert!(handles.iter().any(|r| r.height() > r.width()));
            }
        }
    }
}

/// Development feature: live design-token overrides.
///
/// Set `PHOTOCRAFT_THEME_FILE=/path/tokens.json` in a debug build; the file is polled and applied
/// on change, so colours, radii and sizes can be tuned without recompiling. Keys are `Tokens` field
/// names; values are `"#rrggbb"`, `"#rrggbbaa"` or numbers. Compiled out of release builds.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
pub mod live {
    use super::Tokens;
    use egui::Color32;
    use std::time::SystemTime;

    #[derive(Default)]
    pub struct LiveTokens {
        path: Option<std::path::PathBuf>,
        stamp: Option<SystemTime>,
        last_check: f64,
    }

    impl LiveTokens {
        pub fn from_env() -> Self {
            Self { path: std::env::var_os("PHOTOCRAFT_THEME_FILE").map(Into::into), ..Default::default() }
        }

        /// Re-apply overrides if the file changed. Returns true when tokens were updated.
        pub fn poll(&mut self, ctx: &egui::Context, kind: super::ThemeKind) -> bool {
            let Some(path) = &self.path else { return false };
            let now = ctx.input(|i| i.time);
            if now - self.last_check < 0.4 {
                ctx.request_repaint_after(std::time::Duration::from_millis(400));
                return false;
            }
            self.last_check = now;
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
            let Ok(meta) = std::fs::metadata(path) else { return false };
            let stamp = meta.modified().ok();
            if stamp == self.stamp {
                return false;
            }
            self.stamp = stamp;
            let Ok(text) = std::fs::read_to_string(path) else { return false };
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(v) => {
                    super::apply(ctx, kind);
                    let mut t = Tokens::get(ctx);
                    let unknown = apply_overrides(&mut t, &v);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("photocraft-theme"), t));
                    if !unknown.is_empty() {
                        log::warn!("unknown token keys: {unknown:?}");
                    }
                    true
                }
                Err(e) => {
                    log::warn!("theme file: {e}");
                    false
                }
            }
        }
    }

    fn color(v: &serde_json::Value) -> Option<Color32> {
        let s = v.as_str()?.trim_start_matches('#');
        let b = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
        match s.len() {
            6 => Some(Color32::from_rgb(b(0)?, b(2)?, b(4)?)),
            8 => Some(Color32::from_rgba_unmultiplied(b(0)?, b(2)?, b(4)?, b(6)?)),
            _ => None,
        }
    }

    /// Apply JSON overrides onto tokens; returns unknown keys.
    pub fn apply_overrides(t: &mut Tokens, v: &serde_json::Value) -> Vec<String> {
        let mut unknown = Vec::new();
        let Some(obj) = v.as_object() else { return unknown };
        for (k, val) in obj {
            macro_rules! c {
                ($($f:ident),*) => {
                    match k.as_str() {
                        $(stringify!($f) => { if let Some(c) = color(val) { t.$f = c; } })*
                        "field_border" => {
                            if let Some(c) = color(val) {
                                t.field_border = c;
                                if !t.kind.is_studio() {
                                    t.input_border = c;
                                }
                            }
                        }
                        "radius_sm" => { if let Some(x) = val.as_f64() { t.radius_sm = x as f32; } }
                        "radius" => { if let Some(x) = val.as_f64() { t.radius = x as f32; } }
                        "radius_lg" => { if let Some(x) = val.as_f64() { t.radius_lg = x as f32; } }
                        _ => unknown.push(k.clone()),
                    }
                };
            }
            c!(
                caption_close,
                caption_close_text,
                chrome,
                canvas,
                canvas_dot,
                dock,
                card,
                card_border,
                field,
                input_border,
                hover,
                pressed,
                text,
                text_dim,
                text_faint,
                icon,
                accent,
                accent_soft,
                accent_border,
                accent_text,
                separator,
                shadow,
                primary_bg,
                primary_text,
                danger,
                warning,
                tab_strip,
                row_selected
            );
        }
        unknown
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn overrides_apply_and_report_unknown() {
            let mut t = Tokens::for_kind(super::super::ThemeKind::Pro);
            let unknown = apply_overrides(&mut t, &serde_json::json!({"card": "#102030", "radius": 9, "nope": 1}));
            assert_eq!(t.card, Color32::from_rgb(16, 32, 48));
            assert_eq!(t.radius, 9.0);
            assert_eq!(unknown, vec!["nope".to_string()]);
        }
    }
}
