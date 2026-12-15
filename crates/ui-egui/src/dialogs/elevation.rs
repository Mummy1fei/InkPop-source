//! Color Picker elevation when its opaque form overlaps another window.

use egui::{Color32, CornerRadius, Frame, Rect, Shadow, Shape, Stroke};

/// Transparent host margin for app-painted shadow, measured in logical points.
pub(super) const GUTTER: f32 = 20.0;

fn shadows(dark: bool) -> [Shadow; 2] {
    let [ambient, contact] = if dark { [92, 120] } else { [70, 96] };
    [
        Shadow { offset: [0, 7], blur: 24, spread: 0, color: Color32::from_black_alpha(ambient) },
        Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(contact) },
    ]
}

pub(super) fn shadow_shapes(ctx: &egui::Context, rect: Rect, corner_radius: CornerRadius) -> [Shape; 2] {
    shadows(crate::theme::Tokens::get(ctx).dark()).map(|shadow| shadow.as_shape(rect, corner_radius).into())
}

/// Keep the original modal's geometry and pointer allocation while supplying its paint
/// ourselves. The shadow extends behind the frame without enlarging the modal's input rect.
pub(super) fn invisible(frame: Frame) -> Frame {
    frame.shadow(Shadow::NONE).fill(Color32::TRANSPARENT).stroke(Stroke::new(frame.stroke.width, Color32::TRANSPARENT))
}

pub(super) fn embedded_frame(ctx: &egui::Context, frame: Frame, content: Rect) -> Shape {
    let shadow = shadow_shapes(ctx, frame.widget_rect(content), frame.corner_radius);
    Shape::Vec(shadow.into_iter().chain([frame.shadow(Shadow::NONE).paint(content)]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_shadow_layers_fit_in_the_transparent_gutter_at_their_full_extent() {
        for dark in [false, true] {
            let caster = Rect::from_min_size(egui::pos2(GUTTER, GUTTER), egui::vec2(570.0, 408.0));
            let surface = caster.expand(GUTTER);
            for shadow in shadows(dark) {
                assert!(shadow.color.a() > 0);
                let shape: Shape = shadow.as_shape(caster, CornerRadius::ZERO).into();
                let extent = shape.visual_bounding_rect();
                assert!(extent.contains_rect(caster) && extent != caster);
                assert!(surface.contains_rect(extent), "{surface:?} must contain {extent:?}");
            }
        }
    }
}
