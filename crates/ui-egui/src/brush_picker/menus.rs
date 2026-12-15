use super::{Action, BrushPickerDisplay, BrushPreset, Pick};
use egui::Ui;

fn command(ui: &mut Ui, label: &str, action: Option<Action>, pick: &mut Option<Pick>) {
    if ui.add_enabled(action.is_some(), egui::Button::new(tl!(label))).clicked() {
        *pick = action.map(Pick::Manage);
        ui.close();
    }
}

fn create(ui: &mut Ui, group: Option<&str>, pick: &mut Option<Pick>) {
    command(ui, "New Brush Preset…", Some(Action::NewPreset(group.map(str::to_owned))), pick);
    command(ui, "New Brush Group…", Some(Action::NewGroup), pick);
}

fn files(ui: &mut Ui, export: Option<Action>, pick: &mut Option<Pick>) {
    command(ui, "Append Default Brushes", Some(Action::AppendDefaults), pick);
    command(ui, "Import Brushes…", Some(Action::Import), pick);
    command(ui, "Export Selected Brushes…", export, pick);
}

fn brush_edits(ui: &mut Ui, preset: Option<&BrushPreset>, pick: &mut Option<Pick>) {
    command(ui, "Rename Brush…", preset.map(|p| Action::RenamePreset(p.name.clone())), pick);
    command(ui, "Delete Brush", preset.map(|p| Action::DeletePreset(p.name.clone())), pick);
}

pub(crate) fn preset(ui: &mut Ui, p: &BrushPreset, pick: &mut Option<Pick>) {
    files(ui, Some(Action::ExportPreset(p.name.clone())), pick);
    brush_edits(ui, Some(p), pick);
    ui.separator();
    create(ui, Some(&p.group), pick);
}

pub(crate) fn group(ui: &mut Ui, name: &str, has_items: bool, pick: &mut Option<Pick>) {
    files(ui, has_items.then(|| Action::ExportGroup(name.to_owned())), pick);
    command(ui, "Rename Group…", Some(Action::RenameGroup(name.to_owned())), pick);
    command(ui, "Delete Group", Some(Action::DeleteGroup(name.to_owned())), pick);
    ui.separator();
    create(ui, Some(name), pick);
}

pub(super) fn settings(ui: &mut Ui, d: &mut BrushPickerDisplay, selected: Option<&BrushPreset>, pick: &mut Option<Pick>) {
    create(ui, selected.map(|p| p.group.as_str()), pick);
    ui.separator();
    brush_edits(ui, selected, pick);
    ui.separator();
    // Keep at least one identifier visible for each preset.
    ui.add_enabled(!d.names || d.strokes || d.tips, egui::Checkbox::new(&mut d.names, tl!("Brush Name")));
    ui.add_enabled(!d.strokes || d.names || d.tips, egui::Checkbox::new(&mut d.strokes, tl!("Brush Stroke")));
    ui.add_enabled(!d.tips || d.names || d.strokes, egui::Checkbox::new(&mut d.tips, tl!("Brush Tip")));
    ui.separator();
    ui.checkbox(&mut d.extra_info, tl!("Show Additional Preset Information"));
    ui.separator();
    ui.checkbox(&mut d.search, tl!("Show Search Bar"));
    ui.checkbox(&mut d.recent, tl!("Show Recent Brushes"));
    ui.separator();
    files(ui, selected.map(|p| Action::ExportPreset(p.name.clone())), pick);
    ui.separator();
    command(ui, "Convert Legacy Tool Presets", Some(Action::ConvertToolPresets), pick);
    command(ui, "Legacy Brushes…", Some(Action::ImportLegacy), pick);
}
