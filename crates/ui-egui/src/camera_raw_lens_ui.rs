//! Optical corrections and manual lens focus controls.
use egui::{CursorIcon, Rect, Sense, Ui, pos2};
use photocraft_algo::camera_raw::{CameraRaw, LensBokeh};
use serde_json::{Value, json};

use super::{row, section, slider, slider_with_reset, square_checkbox};

#[derive(Default)]
pub(super) struct Geometry {
    pub optics: Option<Rect>,
    pub blur: Option<Rect>,
    pub apply: Option<Rect>,
    pub pick: Option<Rect>,
}

impl Geometry {
    pub fn describe(&self) -> Value {
        let rect = |r: Option<Rect>| r.map(|r| [r.left(), r.top(), r.right(), r.bottom()]);
        json!({"optics": rect(self.optics), "blur": rect(self.blur), "apply": rect(self.apply), "pick": rect(self.pick)})
    }
}

fn tr(label: &str) -> &str {
    crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", label)
}

fn visible(ui: &Ui, rect: Rect) -> Option<Rect> {
    let clipped = ui.clip_rect().intersect(rect);
    clipped.is_positive().then_some(clipped)
}

pub(super) fn panels(ui: &mut Ui, params: &mut CameraRaw, dirty: &mut bool, picking: &mut bool, geometry: &mut Geometry) {
    let defaults = CameraRaw::default();
    let optics = section(ui, "Optics", false, |ui| {
        slider(ui, dirty, "Distortion", &mut params.optics_distortion, -100.0..=100.0, None)
            .on_hover_text(tr("Positive values expand the center. Negative values contract it. The image edges stay fixed."));
        row(ui, dirty, "Vignetting", &mut params.optics_vignette, -100.0..=100.0, None);
        slider(ui, dirty, "Chromatic Aberration", &mut params.film_color_shift, -100.0..=100.0, None).on_hover_text(tr(
            "Radial channel scaling creates colored fringes. Positive values expand red and contract blue. Negative values reverse the effect.",
        ));
        super::subheading(ui, tr("Film & Lens Glow"));
        slider_with_reset(ui, dirty, "Film halation", &mut params.film_halation, 0.0..=100.0, None, defaults.film_halation);
        slider_with_reset(ui, dirty, "Lens bloom", &mut params.lens_bloom, 0.0..=100.0, None, defaults.lens_bloom);
        slider_with_reset(ui, dirty, "Horizontal streak", &mut params.lens_streak, 0.0..=100.0, None, defaults.lens_streak);
        slider_with_reset(ui, dirty, "Glow radius (px)", &mut params.glow_radius, 1.0..=100.0, None, defaults.glow_radius);
        slider_with_reset(ui, dirty, "Highlight threshold", &mut params.glow_threshold, 0.0..=100.0, None, defaults.glow_threshold);
    });
    geometry.optics = visible(ui, optics.rect);
    let mut open = false;
    let blur = section(ui, "Lens Blur", false, |ui| {
        open = true;
        let apply = square_checkbox(ui, &mut params.lens_blur_enabled, tl!("Apply"));
        *dirty |= apply.changed();
        geometry.apply = visible(ui, apply.rect);
        ui.add_enabled_ui(params.lens_blur_enabled, |ui| {
            slider_with_reset(ui, dirty, "Blur Amount", &mut params.lens_blur_amount, 0.0..=100.0, None, defaults.lens_blur_amount);
            ui.label(tr("Bokeh Shape"));
            ui.horizontal_wrapped(|ui| {
                for (value, label) in [(LensBokeh::Circle, "Circle"), (LensBokeh::Hexagon, "Hexagon"), (LensBokeh::Octagon, "Octagon")] {
                    *dirty |= ui.selectable_value(&mut params.lens_blur_bokeh, value, tr(label)).changed();
                }
            });
            row(ui, dirty, "Bokeh Boost", &mut params.lens_blur_highlights, 0.0..=100.0, None);
            slider_with_reset(ui, dirty, "Focus Range", &mut params.lens_blur_focus_range, 0.0..=100.0, None, defaults.lens_blur_focus_range);
            let pick = ui.selectable_label(*picking, tr("Pick Focus Point"));
            if ui.is_enabled() {
                geometry.pick = visible(ui, pick.rect);
            }
            if pick.clicked() {
                *picking = !*picking;
            }
            if *picking {
                ui.small(tr("Click the image to set focus."));
            }
            slider_with_reset(ui, dirty, "Focus X", &mut params.lens_blur_focus_x, 0.0..=100.0, None, defaults.lens_blur_focus_x);
            slider_with_reset(ui, dirty, "Focus Y", &mut params.lens_blur_focus_y, 0.0..=100.0, None, defaults.lens_blur_focus_y);
        });
    });
    geometry.blur = visible(ui, blur.rect);
    if !open || !params.lens_blur_enabled {
        *picking = false;
    }
}

/// Coordinates are relative to the complete image, even when zoom or comparison clips it.
pub(super) fn pick(ui: &mut Ui, image: Rect, params: &mut CameraRaw, picking: &mut bool) -> bool {
    let visible = image.intersect(ui.clip_rect());
    if !visible.is_positive() {
        return false;
    }
    let response = ui.interact(visible, ui.id().with("raw-pick-focus"), Sense::click()).on_hover_cursor(CursorIcon::Crosshair);
    let old = pos2(params.lens_blur_focus_x / 100.0, params.lens_blur_focus_y / 100.0);
    let marker = image.min + old.to_vec2() * image.size();
    let tokens = crate::theme::Tokens::get(ui.ctx());
    let painter = ui.painter().with_clip_rect(visible);
    let radius = image.width().min(image.height()) * params.lens_blur_focus_range / 200.0;
    if radius > 6.0 {
        painter.circle_stroke(marker, radius, egui::Stroke::new(2.0, tokens.chrome));
        painter.circle_stroke(marker, radius, egui::Stroke::new(1.0, tokens.accent));
    }
    painter.circle_stroke(marker, 6.0, egui::Stroke::new(3.0, tokens.chrome));
    painter.circle_stroke(marker, 6.0, egui::Stroke::new(1.0, tokens.accent));
    let Some(pointer) = response.interact_pointer_pos().filter(|p| response.clicked() && visible.contains(*p)) else {
        return false;
    };
    let uv = ((pointer - image.min) / image.size()).clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.0));
    *picking = false;
    let focus = uv * 100.0;
    let changed = params.lens_blur_focus_x != focus.x || params.lens_blur_focus_y != focus.y;
    params.lens_blur_focus_x = focus.x;
    params.lens_blur_focus_y = focus.y;
    changed
}
