use std::sync::Arc;

use crate::{Color32, Context, Id, LayerId, Order, Ui, ViewportId, epaint::ClippedShape};

const OPEN_SECONDS: f64 = 0.16;
const CLOSE_SECONDS: f64 = 0.11;

#[derive(Clone)]
struct MenuPicture {
    layer: LayerId,
    shown_at: f64,
    seen_pass: u64,
    closed_at: Option<f64>,
    opacity: f32,
    shapes: Arc<Vec<ClippedShape>>,
}

fn picture_id(viewport: ViewportId) -> Id {
    Id::new(("menu-transition-pictures", viewport))
}

pub(super) fn discard(ctx: &Context) {
    let key = picture_id(ctx.viewport_id());
    ctx.data_mut(|data| data.remove::<Vec<MenuPicture>>(key));
}

fn ease(age: f64, duration: f64) -> f32 {
    emath::easing::quadratic_out((age / duration).clamp(0.0, 1.0) as f32)
}

/// Attach the visual transition to the actual visible Area, after its sizing
/// pass. Throughout the animation all responses use the final menu geometry.
pub(super) fn track(ui: &Ui) {
    if ui.is_sizing_pass() {
        return;
    }
    let ctx = ui.ctx();
    let key = picture_id(ctx.viewport_id());
    let installed = Id::new("menu-transition-painter");
    if !ctx.data(|data| data.get_temp::<bool>(installed).unwrap_or_default()) {
        ctx.on_end_pass("menu-transition-painter", Arc::new(paint));
        ctx.data_mut(|data| data.insert_temp(installed, true));
        ctx.request_repaint();
    }
    let pass = ctx.cumulative_pass_nr();
    let layer = ui.layer_id();
    let now = ctx.input(|input| input.time);
    ctx.data_mut(|data| {
        let pictures = data.get_temp_mut_or_default::<Vec<MenuPicture>>(key);
        if let Some(picture) = pictures.iter_mut().find(|picture| picture.layer == layer) {
            if picture.closed_at.take().is_some() {
                picture.shown_at = now;
                picture.shapes = Arc::default();
            }
            picture.seen_pass = pass;
        } else {
            pictures.push(MenuPicture { layer, shown_at: now, seen_pass: pass, closed_at: None, opacity: 1.0, shapes: Arc::default() });
        }
    });
}

fn paint(ui: &mut Ui) {
    let ctx = ui.ctx();
    let key = picture_id(ctx.viewport_id());
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|input| input.time);
    let mut pictures = ctx.data(|data| data.get_temp::<Vec<MenuPicture>>(key)).unwrap_or_default();
    let mut repaint = false;
    pictures.retain_mut(|picture| {
        if picture.seen_pass == pass {
            let progress = ease(now - picture.shown_at, OPEN_SECONDS);
            picture.opacity = 0.70 + 0.30 * progress;
            let opacity = picture.opacity;
            ctx.graphics_mut(|graphics| {
                if let Some(list) = graphics.get_mut(picture.layer) {
                    picture.shapes = Arc::new(list.all_entries().cloned().collect());
                    if opacity < 1.0 {
                        let count = list.all_entries().len();
                        for index in 0..count {
                            list.mutate_shape(crate::layers::ShapeIdx(index), |shape| {
                                epaint::shape_transform::adjust_colors(&mut shape.shape, move |color| {
                                    if *color != Color32::PLACEHOLDER {
                                        *color = color.gamma_multiply(opacity);
                                    }
                                });
                            });
                        }
                    }
                }
            });
            repaint |= progress < 1.0;
            return true;
        }

        let closed_at = *picture.closed_at.get_or_insert(now);
        let fade = 1.0 - ease(now - closed_at, CLOSE_SECONDS);
        if fade <= 0.0 || picture.shapes.is_empty() {
            return false;
        }
        // The previous menu is a paint-only layer underneath any new menu.
        // It has no Area, response, focus, cursor policy or close-state entry.
        let mut painter = ctx.layer_painter(LayerId::new(Order::Middle, picture.layer.id.with("menu-exit")));
        painter.multiply_opacity(picture.opacity * fade);
        for shape in picture.shapes.iter() {
            if !matches!(shape.shape, epaint::Shape::Callback(_)) {
                painter.with_clip_rect(shape.clip_rect).add(shape.shape.clone());
            }
        }
        repaint = true;
        true
    });

    if repaint {
        ctx.request_repaint();
    }
    if pictures.is_empty() {
        ctx.data_mut(|data| data.remove::<Vec<MenuPicture>>(key));
    } else {
        ctx.data_mut(|data| data.insert_temp(key, pictures));
    }
}
