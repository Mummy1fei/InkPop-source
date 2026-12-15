//! Layers-panel reorder targets and insertion feedback.

use egui::{CursorIcon, PointerButton, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::{PhotocraftApp, layer_transfer, theme::Tokens};

const TOP_REACH: f32 = 10.0;
const TOP_INSIDE: f32 = 8.0;
const TOP_SCROLL_POINTS_PER_SECOND: f32 = 640.0;

// Sub-row drags never enter the reorder, footer or cross-document transfer paths.
#[derive(Clone, Copy)]
enum Component {
    Mask,
    Filters(Option<usize>),
}

#[derive(Clone, Copy)]
struct ComponentCopy {
    part: Component,
    document: u64,
    source: LayerId,
    viewport: egui::ViewportId,
}

fn component_key() -> egui::Id {
    egui::Id::new("layer-component-copy")
}

pub(super) fn clear_component(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<ComponentCopy>(component_key()));
}

pub(super) fn start(app: &PhotocraftApp, ctx: &egui::Context, layer: LayerId, mask: Option<Rect>) {
    // The pointer can already be over another row when it crosses the drag threshold.
    if let Some(mask) = mask
        && ctx.input(|i| i.modifiers.alt && i.pointer.press_origin().is_some_and(|p| mask.contains(p)))
        && let Some(st) = app.session.active()
    {
        let drag = ComponentCopy { part: Component::Mask, document: st.doc.id.0, source: layer, viewport: ctx.viewport_id() };
        ctx.data_mut(|data| data.insert_temp(component_key(), drag));
        return;
    }
    let layers = app.session.active().filter(|st| st.is_layer_selected(layer)).map(|st| st.selected_layers()).unwrap_or_else(|| vec![layer]);
    let key = egui::Id::new("layer-drag");
    ctx.data_mut(|data| {
        data.insert_temp(key, layer.0);
        data.insert_temp(key.with("selection"), layers.iter().map(|id| id.0).collect::<Vec<_>>());
    });
    layer_transfer::begin_from_panel(app, ctx, layer);
}

pub(crate) fn start_filter(app: &PhotocraftApp, ctx: &egui::Context, source: LayerId, index: Option<usize>) {
    if let Some(state) = app.session.active() {
        let drag = ComponentCopy { part: Component::Filters(index), document: state.doc.id.0, source, viewport: ctx.viewport_id() };
        ctx.data_mut(|data| data.insert_temp(component_key(), drag));
    }
}

impl ComponentCopy {
    fn finish(self, ui: &Ui, doc: &Document, hovered: Option<(&Layer, Rect)>, actions: &mut Vec<(String, Value)>) {
        let ctx = ui.ctx();
        if self.document != doc.id.0
            || self.viewport != ctx.viewport_id()
            || doc.layer(self.source).is_none_or(|layer| match self.part {
                Component::Mask => layer.mask.is_none(),
                Component::Filters(index) => {
                    !matches!(&layer.content,LayerContent::Smart(s) if !s.smart_filters.is_empty() && index.is_none_or(|i|i<s.smart_filters.len()))
                }
            })
        {
            clear_component(ctx);
            return;
        }
        let (pos, released) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.button_released(PointerButton::Primary)));
        let Some(pos) = pos else { return };
        let target =
            hovered.filter(|(l, _)| l.id != self.source && ui.is_enabled() && ui.clip_rect().contains(pos) && ctx.layer_id_at(pos) == Some(ui.layer_id()));
        let mut label = match self.part {
            Component::Mask => tl!("Copy Layer Mask"),
            Component::Filters(Some(_)) => tl!("Copy Smart Filter"),
            Component::Filters(None) => tl!("Copy Smart Filters"),
        };
        let mut cursor = CursorIcon::NotAllowed;
        if let Some((layer, rect)) = target {
            let t = Tokens::get(ctx);
            let locks = doc.effective_locks(layer.id);
            let color = if matches!(self.part, Component::Filters(_)) && !matches!(&layer.content, LayerContent::Smart(_)) {
                label = tl!("Choose another smart object.");
                t.danger
            } else if matches!(self.part, Component::Mask) && layer.mask.is_some() {
                label = tl!("The target layer already has a mask.");
                t.danger
            } else if locks.all || locks.pixels {
                label = tl!("The target layer is locked.");
                t.danger
            } else {
                cursor = CursorIcon::Copy;
                if released {
                    match self.part {
                        Component::Mask => actions.push(("layer.layerMask.copy".into(), json!({"source":self.source.0,"target":layer.id.0}))),
                        Component::Filters(index) => {
                            let mut args = json!({"layer":self.source.0,"target":layer.id.0});
                            if let Some(i) = index {
                                args["index"] = json!(i);
                            }
                            actions.push(("layer.smartFilter.copy".into(), args));
                        }
                    }
                }
                t.accent
            };
            ui.painter().rect_stroke(rect.shrink(1.0), t.radius_sm, Stroke::new(2.0, color), StrokeKind::Inside);
        }
        if !released {
            ctx.set_cursor_image(None);
            ctx.set_cursor_icon(cursor);
            layer_transfer::ghost(ctx, pos, label);
        }
    }
}

pub(super) fn finish(
    ui: &Ui,
    doc: &Document,
    first: Option<(&Layer, Rect)>,
    hovered: Option<(&Layer, Rect)>,
    restricted: bool,
    actions: &mut Vec<(String, Value)>,
) {
    let ctx = ui.ctx();
    if let Some(drag) = ctx.data(|data| data.get_temp::<ComponentCopy>(component_key())) {
        drag.finish(ui, doc, hovered, actions);
        return;
    }
    let key = egui::Id::new("layer-drag");
    let Some(dragged) = ctx.data(|data| data.get_temp::<u64>(key)) else { return };
    let layers = ctx.data(|data| data.get_temp::<Vec<u64>>(key.with("selection"))).unwrap_or_else(|| vec![dragged]);
    let (pointer, released, copy, dt) =
        ui.input(|input| (input.pointer.interact_pos(), input.pointer.button_released(PointerButton::Primary), input.modifiers.alt, input.stable_dt));
    let Some(pointer) = pointer else { return };
    let Some(source) = doc.layer(LayerId(dragged)) else { return };
    let label = if layers.len() > 1 { crate::i18n::trn(crate::i18n::current(), layers.len() as u64, "{n} layer", "{n} layers") } else { source.name.clone() };
    if copy {
        ctx.set_cursor_icon(CursorIcon::Copy);
    }
    layer_transfer::ghost(ctx, pointer, &if copy { format!("+ {label}") } else { label });

    let Some((first_layer, first)) = first else { return };
    let clip = ui.clip_rect();
    let viewport = Rect::from_x_y_ranges(first.x_range(), clip.y_range()).intersect(clip);
    if !viewport.is_positive() {
        return;
    }
    let top = first.top().max(viewport.top());
    // Accept the seam just above the list and the first few points inside it, even if the
    // absolute first row is currently scrolled out of view.
    let top_band = Rect::from_min_max(pos2(viewport.left(), top - TOP_REACH), pos2(viewport.right(), (top + TOP_INSIDE).min(viewport.bottom())));
    let (target, position, rect, line_y) = if top_band.contains(pointer) {
        let hidden = viewport.top() - first.top();
        if hidden > 0.0 {
            let delta = if released { hidden } else { (TOP_SCROLL_POINTS_PER_SECOND * dt).min(hidden) };
            ui.scroll_with_delta_animation(vec2(0.0, delta), egui::style::ScrollAnimation::none());
            ctx.request_repaint();
        }
        // In a filtered or isolated view the seam precedes its first listed row.
        // Layers omitted from that view keep their position relative to this anchor.
        let target = if restricted { Some(first_layer.id) } else { root_target(doc, &layers, copy) };
        let Some(target) = target else { return };
        (target, "above", viewport, top)
    } else {
        if !viewport.contains(pointer) {
            return;
        }
        let Some((layer, rect)) = hovered else { return };
        let fraction = (pointer.y - rect.top()) / rect.height();
        let (position, y) = if layer.is_group() && (0.3..0.7).contains(&fraction) {
            ("into", rect.top())
        } else if fraction < 0.5 {
            ("above", rect.top())
        } else {
            ("below", rect.bottom())
        };
        (layer.id, position, rect, y)
    };
    if !copy && layers.contains(&target.0) {
        return;
    }
    // Keep both copies and moves out of the dragged group's own subtree.
    if let Some(target) = doc.path_of(target)
        && layers.iter().filter_map(|id| doc.path_of(LayerId(*id))).any(|source| target.starts_with(&source) && (target != source || position == "into"))
    {
        ctx.set_cursor_icon(CursorIcon::NotAllowed);
        return;
    }

    // Paint after the rows, above their fills and dividers. Inset a boundary stroke by
    // its half-width so both pixels stay visible at the top of the clipped list.
    let t = Tokens::get(ctx);
    let painter = ui.painter_at(viewport);
    if position == "into" {
        painter.rect_stroke(rect.shrink(1.0), t.radius_sm, Stroke::new(2.0, t.accent), StrokeKind::Inside);
    } else {
        let inset = 1.0_f32.min(viewport.height() / 2.0);
        painter.hline(rect.x_range(), line_y.clamp(viewport.top() + inset, viewport.bottom() - inset), Stroke::new(2.0, t.accent));
    }
    if released {
        actions.push(("layer.moveTo".into(), json!({"layers": layers, "target": target.0, "position": position, "copy": copy})));
    }
}

/// Anchor above the highest stationary root. A dragged group carries its descendants, and
/// a block that already occupies the top keeps its order without an extra undo entry.
fn root_target(doc: &Document, layers: &[u64], copy: bool) -> Option<LayerId> {
    let (index, root) = doc.layers.iter().enumerate().rev().find(|(_, layer)| copy || !layers.contains(&layer.id.0))?;
    if !copy && layers.iter().all(|id| doc.path_of(LayerId(*id)).and_then(|p| p.first().copied()).is_some_and(|i| i > index)) {
        return None;
    }
    Some(root.id)
}
