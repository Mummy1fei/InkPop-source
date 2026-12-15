//! Each native menu level owns one paint-only highlight. Hit testing, command
//! dispatch and flyout placement always use the real row, never an animated rect.
use egui::{Rect, Ui, ViewportId};

pub(super) use egui::MenuHighlight as Highlight;

pub(super) fn paint(ui: &Ui, slot: egui::layers::ShapeIdx, previous: Option<Highlight>, row: usize, target: Rect, immediate: bool) -> Highlight {
    let now = ui.input(|i| i.time);
    let seconds = if immediate { 0.0 } else { ui.style().animation_time };
    let highlight = Highlight::retarget(previous, row, target, now, seconds);
    let (y, _) = highlight.sample(now);
    let rect = target.translate(egui::vec2(0.0, y - target.top()));
    ui.painter().set(slot, egui::Shape::rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, ui.visuals().selection.bg_fill));
    if (target.top() - y).abs() > 0.01 {
        ui.ctx().request_repaint_of(ViewportId::ROOT);
    }
    highlight
}
