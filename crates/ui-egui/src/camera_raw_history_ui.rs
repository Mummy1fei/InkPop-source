//! History belongs to one Camera Raw dialog. Store parameter checkpoints only at
//! gesture boundaries; proxy pixels, textures and render caches never enter it.
use super::{CameraRaw, CameraRawDialog, color_spaces::OutputOptions};
use photocraft_algo::camera_raw_masks::MaskShape;
use std::{collections::VecDeque, sync::Arc};

#[cfg(test)]
#[path = "camera_raw_history_tests.rs"]
mod tests;

const MAX_STEPS: usize = 64;
const MAX_HEAP: usize = 64 << 20;
#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undo,
    Redo,
}

struct Entry {
    params: Arc<CameraRaw>,
    output: OutputOptions,
    selection: (Option<usize>, Option<usize>),
    bytes: usize,
}

fn footprint(params: &CameraRaw) -> usize {
    fn shape(s: &MaskShape) -> usize {
        match s {
            MaskShape::Raster { values, .. } => values.len(),
            MaskShape::Brush { strokes } => {
                std::mem::size_of_val(strokes.as_slice()) + strokes.iter().map(|b| std::mem::size_of_val(b.points.as_slice())).sum::<usize>()
            }
            _ => 0,
        }
    }
    let curves = |c: [&Vec<[f32; 2]>; 4]| c.into_iter().map(|v| std::mem::size_of_val(v.as_slice())).sum::<usize>();
    std::mem::size_of_val(params)
        + std::mem::size_of_val(params.color_lookup.values.as_slice())
        + params.color_spaces.source_profile.len()
        + curves([&params.point_curve, &params.point_curve_red, &params.point_curve_green, &params.point_curve_blue])
        + std::mem::size_of_val(params.local_adjustments.as_slice())
        + params
            .local_adjustments
            .iter()
            .map(|m| {
                shape(&m.mask)
                    + m.name.len()
                    + std::mem::size_of_val(m.components.as_slice())
                    + curves([&m.point_curve, &m.point_curve_red, &m.point_curve_green, &m.point_curve_blue])
                    + m.components.iter().map(|c| shape(&c.mask) + c.name.len()).sum::<usize>()
            })
            .sum::<usize>()
}

pub(super) struct History {
    entries: VecDeque<Entry>,
    index: usize,
    bytes: usize,
    pub(super) pending: bool,
}

impl History {
    pub(super) fn new(params: Arc<CameraRaw>, output: OutputOptions) -> Self {
        let bytes = footprint(&params);
        Self { entries: VecDeque::from([Entry { params, output, selection: (None, None), bytes }]), index: 0, bytes, pending: false }
    }

    fn finish(&mut self, params: &CameraRaw, output: OutputOptions, selection: (Option<usize>, Option<usize>)) {
        if !std::mem::take(&mut self.pending) {
            return;
        }
        let current = &self.entries[self.index];
        if current.params.as_ref() == params && current.output == output {
            return;
        }
        for discarded in self.entries.drain(self.index + 1..) {
            self.bytes -= discarded.bytes;
        }
        let bytes = footprint(params);
        self.entries.push_back(Entry { params: Arc::new(params.clone()), output, selection, bytes });
        self.bytes += bytes;
        while self.entries.len() > MAX_STEPS + 1 || self.bytes > MAX_HEAP && self.entries.len() > 2 {
            if let Some(entry) = self.entries.pop_front() {
                self.bytes -= entry.bytes;
            }
        }
        self.index = self.entries.len() - 1;
    }
    fn counts(&self) -> (usize, usize) {
        (self.index, self.entries.len() - 1 - self.index)
    }
    pub(super) fn describe(&self) -> serde_json::Value {
        let (undo, redo) = self.counts();
        serde_json::json!({"undoSteps":undo,"redoSteps":redo,"canUndo":undo>0,"canRedo":redo>0})
    }
}

impl CameraRawDialog {
    pub(super) fn finish_history(&mut self) {
        self.history.finish(&self.params, self.output_options, (self.masks.selected, self.masks.selected_component));
    }
    pub(super) fn navigate_history(&mut self, ctx: &egui::Context, direction: Direction) -> bool {
        self.finish_history();
        let index = match direction {
            Direction::Undo if self.history.index > 0 => self.history.index - 1,
            Direction::Redo if self.history.index + 1 < self.history.entries.len() => self.history.index + 1,
            _ => return false,
        };
        self.history.index = index;
        let entry = &self.history.entries[index];
        self.params = entry.params.as_ref().clone();
        self.output_options = entry.output;
        self.masks.reset_geometry();
        self.masks.selected = entry.selection.0;
        self.masks.selected_component = entry.selection.1;
        self.curve_state = Default::default();
        self.preview_floor = self.requested_revision.saturating_add(1);
        self.dirty = true;
        self.queue_preview(ctx);
        true
    }
}

pub(super) fn keys(ctx: &egui::Context) -> Option<Direction> {
    if ctx.text_edit_focused() {
        return None;
    }
    let cmd = egui::Modifiers::COMMAND;
    let consume = |m, key| crate::shortcuts::consume(ctx, &egui::KeyboardShortcut::new(m, key));
    if consume(cmd | egui::Modifiers::SHIFT, egui::Key::Z) || consume(cmd, egui::Key::Y) {
        Some(Direction::Redo)
    } else if consume(cmd, egui::Key::Z) {
        Some(Direction::Undo)
    } else {
        None
    }
}

pub(super) fn buttons(ui: &mut egui::Ui, history: &History) -> Option<Direction> {
    let (undo, redo) = history.counts();
    let mut picked = None;
    for (direction, count, icon, label) in [(Direction::Undo, undo, "undo-2", "Undo"), (Direction::Redo, redo, "redo-2", "Redo")] {
        let response = ui.add_enabled_ui(count > 0, |ui| crate::icons::button(ui, icon, 24.0, false, tl!(label))).inner;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, count > 0, tl!(label)));
        if response.clicked() {
            picked = Some(direction);
        }
    }
    picked
}
