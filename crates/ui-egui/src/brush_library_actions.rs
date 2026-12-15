//! Brush library commands shared by the canvas and options-bar pickers.
use crate::PhotocraftApp;
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    NewPreset(Option<String>),
    NewGroup,
    RenamePreset(String),
    RenameGroup(String),
    DeletePreset(String),
    DeleteGroup(String),
    AppendDefaults,
    Import,
    ExportPreset(String),
    ExportGroup(String),
    ConvertToolPresets,
    ImportLegacy,
}

pub(crate) fn empty_groups(app: &PhotocraftApp) -> Vec<String> {
    let groups = &app.session.tools.named_brush_groups;
    if groups.is_empty() {
        return Vec::new();
    }
    let occupied = app.session.tools.presets.iter().map(|p| p.group.as_str()).collect::<std::collections::HashSet<_>>();
    groups.iter().filter(|g| !occupied.contains(g.as_str())).cloned().collect()
}

fn pending_id() -> egui::Id {
    egui::Id::new("brush-library-action")
}

pub fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, action: Action) {
    // Child picker windows may hide immediately after dispatch. Open modal dialogs and
    // platform file choosers on the next root frame, after that hide has actually landed.
    ctx.data_mut(|d| d.insert_temp(pending_id(), (app.frame, action)));
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

pub(crate) fn process_pending(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    let pending = ctx.data_mut(|d| {
        let (frame, action) = d.get_temp::<(u64, Action)>(pending_id())?;
        if app.frame <= frame {
            return None;
        }
        d.remove::<(u64, Action)>(pending_id());
        Some(action)
    });
    let Some(action) = pending else { return };
    match action {
        Action::NewPreset(group) => {
            let brush = app.session.tools.brush.clone();
            let id = crate::brush_panel::open_new_preset(app, &brush);
            if let Some(dialog) = app.ui.dialog_mut(id) {
                dialog.fields.insert("__brushGroup".into(), json!(group));
            }
        }
        Action::NewGroup => {
            let name = (1..)
                .map(|n| format!("{} {n}", tl!("Brush Group")))
                .find(|g| !app.session.tools.named_brush_groups.contains(g) && !app.session.tools.presets.iter().any(|b| b.group == *g))
                .unwrap_or_default();
            form(app, "brush.presets.newGroup", "New Brush Group", None, Some(&name));
        }
        Action::RenamePreset(name) => form(app, "brush.presets.rename", "Rename Brush…", Some(&name), Some(&name)),
        Action::RenameGroup(group) => form(app, "brush.presets.renameGroup", "Rename Group…", Some(&group), Some(&group)),
        Action::DeletePreset(name) => form(app, "brush.presets.delete", "Delete Brush", Some(&name), None),
        Action::DeleteGroup(group) => form(app, "brush.presets.deleteGroup", "Delete Group", Some(&group), None),
        Action::AppendDefaults => {
            let r = app.run("brush.presets.appendDefaults", json!({}));
            crate::preset_panels::tool_file_result(app, r, tl!("Append Default Brushes"));
        }
        Action::ConvertToolPresets => {
            let r = app.run("tool.presets.convertToBrushes", json!({}));
            crate::preset_panels::tool_file_result(app, r, tl!("Convert Tool Presets to Brushes"));
        }
        Action::Import | Action::ImportLegacy => {
            let r = crate::preset_files_ui::load_brushes(app, action == Action::ImportLegacy);
            crate::preset_panels::tool_file_result(app, r, tl!("Import Brushes…"));
        }
        Action::ExportPreset(name) => export(app, &name, json!({"name":name})),
        Action::ExportGroup(group) => export(app, &group, json!({"group":group})),
    }
}

fn form(app: &mut PhotocraftApp, command: &str, label: &str, target: Option<&str>, name: Option<&str>) {
    let mut fields = Map::new();
    fields.insert("__command".into(), json!(command));
    fields.insert("__label".into(), json!(label));
    fields.insert("__brushLibrary".into(), json!(true));
    fields.insert("__target".into(), json!(target));
    if let Some(name) = name {
        fields.insert("name".into(), json!(name));
    }
    app.ui.open_dialog(crate::state::DialogKind::Command, fields);
}

pub(crate) fn body(ui: &mut egui::Ui, fields: &mut Map<String, Value>) {
    if fields.contains_key("name") {
        crate::view_cmds::form_body(ui, fields);
    } else if let Some(target) = fields["__target"].as_str() {
        let target = if target.is_empty() { tl!("My Brushes") } else { target };
        ui.label(format!("{} · {target}", tl!(fields["__label"].as_str().unwrap_or_default())));
    }
    if let Some(error) = fields.get("__preset_error").and_then(Value::as_str) {
        ui.colored_label(crate::theme::Tokens::get(ui.ctx()).danger, error);
    }
}

pub(crate) fn confirm(app: &mut PhotocraftApp, fields: &Map<String, Value>) -> Result<Value, String> {
    let cmd = fields["__command"].as_str().unwrap_or_default();
    let target = &fields["__target"];
    let params = match cmd {
        "brush.presets.newGroup" => json!({"name":fields["name"]}),
        "brush.presets.rename" => json!({"name":target,"newName":fields["name"]}),
        "brush.presets.renameGroup" => json!({"group":target,"newName":fields["name"]}),
        "brush.presets.delete" => json!({"name":target}),
        "brush.presets.deleteGroup" => json!({"group":target}),
        _ => return Err("Unknown brush operation".into()),
    };
    app.run(cmd, params)
}

fn export(app: &mut PhotocraftApp, name: &str, params: Value) {
    let r = crate::preset_files_ui::save_brushes(app, name, params);
    crate::preset_panels::tool_file_result(app, r, tl!("Export Selected Brushes…"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advance(app: &mut PhotocraftApp, ctx: &egui::Context, action: Action) {
        apply(app, ctx, action);
        process_pending(app, ctx);
        assert!(app.ui.dialogs.is_empty(), "picker hide should land before a modal opens");
        app.frame += 1;
        process_pending(app, ctx);
        process_pending(app, ctx);
        assert_eq!(app.ui.dialogs.len(), 1, "only one modal per menu action");
    }

    #[test]
    fn picker_actions_target_the_clicked_folder_and_keep_an_invalid_name_editable() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = egui::Context::default();
        advance(&mut app, &ctx, Action::NewGroup);
        let group = app.ui.dialogs[0].id;
        app.ui.dialog_mut(group).unwrap().fields.insert("name".into(), json!("Pencils"));
        crate::dialogs::confirm(&mut app, group).unwrap();
        assert_eq!(empty_groups(&app), ["Pencils"]);
        advance(&mut app, &ctx, Action::NewPreset(Some("Pencils".into())));
        let pen = app.ui.dialogs[0].id;
        app.ui.dialog_mut(pen).unwrap().fields.insert("name".into(), json!("My pencil"));
        crate::dialogs::confirm(&mut app, pen).unwrap();
        assert!(empty_groups(&app).is_empty());
        assert!(app.session.tools.presets.iter().any(|b| b.name == "My pencil" && b.group == "Pencils"));
        advance(&mut app, &ctx, Action::RenamePreset("My pencil".into()));
        let rename = app.ui.dialogs[0].id;
        let existing = app.session.tools.presets[0].name.clone();
        app.ui.dialog_mut(rename).unwrap().fields.insert("name".into(), json!(existing));
        assert!(crate::dialogs::confirm(&mut app, rename).is_err());
        assert!(app.ui.dialog_mut(rename).is_some());
        app.ui.dialog_mut(rename).unwrap().fields.insert("name".into(), json!("Pencil B"));
        crate::dialogs::confirm(&mut app, rename).unwrap();
        advance(&mut app, &ctx, Action::DeleteGroup("Pencils".into()));
        let delete = app.ui.dialogs[0].id;
        app.ui.close_dialog(delete);
        assert!(app.session.tools.presets.iter().any(|b| b.name == "Pencil B"));
        advance(&mut app, &ctx, Action::DeleteGroup("Pencils".into()));
        let delete = app.ui.dialogs[0].id;
        crate::dialogs::confirm(&mut app, delete).unwrap();
        assert!(!app.session.tools.presets.iter().any(|b| b.name == "Pencil B"));
        assert!(!app.session.tools.named_brush_groups.iter().any(|g| g == "Pencils"));
    }
}
