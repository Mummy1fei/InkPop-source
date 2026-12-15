//! Hover background for hand-painted menu rows. Paint into a slot before
//! the first label so moving up cannot cover the text of the previous row.
use egui::{Color32, Id, MenuHighlight, Rect, Response, Shape, Ui, ViewportId};

pub(crate) struct RowHover {
    slot: egui::layers::ShapeIdx,
    target: Option<(usize, Rect)>,
    row: usize,
    enabled_rows: u64,
}

#[derive(Clone, Copy)]
struct Previous {
    pass: u64,
    group: Id,
    highlight: MenuHighlight,
}

impl RowHover {
    pub(crate) fn new(ui: &Ui) -> Self {
        Self { slot: ui.painter().add(Shape::Noop), target: None, row: 0, enabled_rows: 0 }
    }

    pub(crate) fn row(&mut self, response: &Response, rect: Rect, enabled: bool) {
        if enabled && response.hovered() {
            self.target = Some((self.row, rect));
        }
        // A gap of four prevents the motion from crossing a disabled command.
        self.enabled_rows = self.enabled_rows.rotate_left(1) ^ u64::from(enabled);
        self.row += if enabled { 1 } else { 4 };
    }

    pub(crate) fn paint(self, ui: &Ui, group: Id, radius: f32, color: Color32) {
        let ctx = ui.ctx();
        let key = ui.id().with(("custom-menu-hover", ctx.viewport_id()));
        let Some((row, rect)) = self.target else {
            ui.data_mut(|data| data.remove::<Previous>(key));
            return;
        };
        let group = group.with(self.enabled_rows);
        let pass = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
        let previous =
            ui.data(|data| data.get_temp::<Previous>(key)).filter(|old| old.group == group && pass.saturating_sub(old.pass) <= 1).map(|old| old.highlight);
        let (now, snap) = ui.input(|i| (i.time, i.pointer.any_pressed() || i.pointer.any_released() || i.smooth_scroll_delta.y != 0.0));
        // The motion uses the distance between rows, but the painted background
        // keeps its real height, leaving the spacing between rows untouched.
        let mut target = rect;
        target.max.y += ui.spacing().item_spacing.y;
        let highlight = MenuHighlight::retarget(previous, row, target, now, if snap { 0.0 } else { ui.style().animation_time });
        let dy = highlight.sample(now).0 - rect.top();
        ui.painter().set(self.slot, Shape::rect_filled(rect.translate(egui::vec2(0., dy)), radius, color));
        ui.data_mut(|data| data.insert_temp(key, Previous { pass, group, highlight }));
        if dy.abs() > 0.01 {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_rows_glide_across_spacing_and_reset_on_disable_or_replacement() {
        let ctx = egui::Context::default();
        let fill = Color32::from_rgb(44, 15, 173);
        let frame = |time, y, group, enabled| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![egui::Event::PointerMoved(egui::pos2(30., y))],
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(250., 140.))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let mut hover = RowHover::new(ui);
                for i in 0..3 {
                    let rect = Rect::from_min_size(egui::pos2(10., 10. + i as f32 * 30.), egui::vec2(180., 26.));
                    let response = ui.interact(rect, ui.id().with(i), egui::Sense::click());
                    hover.row(&response, rect, i != 1 || enabled);
                }
                hover.paint(ui, Id::new(group), 3., fill);
            });
            output.textures_delta.clear();
            output.shapes.iter().find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == fill => Some(r.rect.top()),
                _ => None,
            })
        };
        frame(0., 15., 0, true);
        assert_eq!(frame(0.1, 15., 0, true), Some(10.));
        assert_eq!(frame(0.2, 45., 0, true), Some(10.));
        assert!(frame(0.23, 45., 0, true).is_some_and(|y| y > 10. && y < 40.));
        assert_eq!(frame(0.24, 75., 1, true), Some(70.));
        assert_eq!(frame(0.25, 15., 1, false), Some(10.));
        assert_eq!(frame(0.26, 45., 1, false), None);
        assert_eq!(frame(0.27, 75., 1, false), Some(70.));
    }
}
