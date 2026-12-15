//! Shared by the Edit panel and local mask adjustments.
use crate::theme::Tokens;
use egui::{Color32, Stroke, Ui, vec2};

fn category(title: &str, dark: bool) -> (&'static str, Color32) {
    let (name, light_ink, dark_ink) = match title {
        "Light" => ("sun", [255, 210, 116], [132, 79, 0]),
        "Color" => ("droplet", [132, 214, 255], [0, 93, 144]),
        "Effects" => ("sparkles", [216, 184, 255], [106, 59, 165]),
        "Curve" => ("spline", [151, 230, 196], [0, 104, 77]),
        "Color Mixer" => ("palette", [255, 180, 155], [158, 60, 29]),
        "Color Grading" => ("blend", [255, 175, 215], [151, 45, 103]),
        "Detail" => ("scan-line", [184, 200, 255], [56, 76, 157]),
        "Optics" => ("circle-dot", [138, 226, 228], [0, 100, 107]),
        "Lens Blur" => ("circle-dashed", [204, 220, 161], [69, 97, 22]),
        _ => ("sliders-horizontal", [222; 3], [55; 3]),
    };
    let [r, g, b] = if dark { light_ink } else { dark_ink };
    (name, Color32::from_rgb(r, g, b))
}

pub(super) fn section(ui: &mut Ui, title: &str, open: bool, body: impl FnOnce(&mut Ui)) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (icon, tint) = category(title, t.dark());
    let label = crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", title);
    let mut font = crate::theme::semibold(13.0);
    if !ui.ctx().fonts(|fonts| fonts.families().contains(&font.family)) {
        font = egui::FontId::proportional(font.size);
    }
    // Add room for the icon without changing the body's indent or accessible name.
    let indent = ui.spacing().indent;
    let mut job = egui::text::LayoutJob::default();
    job.append(label, (30.0 - indent).max(0.0), egui::TextFormat::simple(font, t.text));
    let background = ui.painter().add(egui::Shape::Noop);
    let original = ui.style().clone();
    let width = ui.available_width();
    ui.visuals_mut().collapsing_header_frame = false;
    ui.spacing_mut().interact_size = vec2(width, 28.0);
    ui.spacing_mut().button_padding.x = 28.0;
    let result = egui::CollapsingHeader::new(job)
        .id_salt(("camera-raw-section", title))
        .default_open(open)
        .icon(move |ui, _, response| {
            let rect = response.rect.translate(vec2(15.0 - indent * 0.5, 0.0));
            crate::icons::paint(ui, rect, icon, 16.0, tint);
        })
        .show(ui, |ui| {
            ui.set_style(original.clone());
            body(ui);
        });
    ui.set_style(original);
    let response = result.header_response;
    let rect = response.rect;
    if ui.is_rect_visible(rect) {
        let mix = if response.is_pointer_button_down_on() {
            0.16
        } else if response.hovered() {
            0.12
        } else {
            0.075
        };
        ui.painter().set(background, egui::Shape::rect_filled(rect, t.radius_sm, t.dock.lerp_to_gamma(t.text, mix)));
        ui.painter().line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, t.field_border));
        if response.has_focus() {
            ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        let center = rect.right_center() - vec2(14.0, 0.0);
        let rotation = egui::emath::Rot2::from_angle(result.openness * std::f32::consts::FRAC_PI_2);
        let points = [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)].map(|offset| center + rotation * offset);
        ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.6, t.text)));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn subheading(ui: &mut Ui, title: &str) {
    let tokens = Tokens::get(ui.ctx());
    ui.add_space(3.0);
    let rect = ui.label(egui::RichText::new(title).font(crate::theme::semibold(12.0)).color(tokens.text)).rect;
    let start = rect.right_center() + vec2(8.0, 0.0);
    if start.x < ui.max_rect().right() {
        ui.painter().hline(start.x..=ui.max_rect().right(), start.y, Stroke::new(1.0, tokens.field_border));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn camera_raw_section_icons_are_distinct_and_legible() {
        let titles = ["Light", "Color", "Effects", "Curve", "Color Mixer", "Color Grading", "Detail", "Optics", "Lens Blur"];
        for kind in crate::theme::ThemeKind::ALL {
            let t = Tokens::for_kind(kind);
            let mut names = std::collections::HashSet::new();
            for title in titles {
                let (name, ink) = category(title, t.dark());
                assert!(crate::icons::exists(name) && names.insert(name), "{title}");
                let value = |color: Color32| {
                    let rgb = egui::Rgba::from(color);
                    0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b() + 0.05
                };
                for mix in [0.075, 0.12, 0.16] {
                    let bg = value(t.dock.lerp_to_gamma(t.text, mix));
                    assert!(value(ink).max(bg) / value(ink).min(bg) >= 3.0, "{kind:?} {title}");
                }
            }
        }
    }

    #[test]
    fn camera_raw_section_full_width_and_keyboard() {
        let mut h = Harness::builder().with_size(vec2(300.0, 200.0)).build_ui(|ui| {
            let width = ui.available_width();
            let spacing = ui.spacing().interact_size;
            let response = section(ui, "Light", false, |ui| {
                assert_eq!(spacing, ui.spacing().interact_size);
                ui.label("Test body");
            });
            assert_eq!(spacing, ui.spacing().interact_size);
            assert!((response.rect.width() - width).abs() < 1.0);
        });
        h.run();
        let title = crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", "Light");
        h.get_by_label(title).click();
        h.run();
        assert!(h.query_by_label("Test body").is_some());
        h.get_by_label(title).focus();
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.query_by_label("Test body").is_none());
    }
}
