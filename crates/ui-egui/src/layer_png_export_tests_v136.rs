#![allow(clippy::unwrap_used)]

use std::{cell::Cell, path::PathBuf, rc::Rc};

use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::{LayerId, Size};

use super::*;

const QUICK_EXPORT: &str = "layer.quickExportAsPng";

struct TestFolder(PathBuf);

impl TestFolder {
    fn new() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("inkpop-layer-menu-export-{}-{now}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        for name in ["Red.png", "Blue.png", "Other.png", "Legacy.png"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn app(services: crate::Services) -> (crate::PhotocraftApp, [LayerId; 3]) {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width":32,"height":32})).unwrap();
    let add_layer = |app: &mut crate::PhotocraftApp, name, color, w| {
        app.run("layer.new.layer", json!({"name":name})).unwrap();
        app.run("select.rect", json!({"x":4,"y":5,"width":w,"height":8})).unwrap();
        app.run("edit.fill", json!({"color":color})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let red = add_layer(&mut app, "Red", "#ff0000", 6);
    let blue = add_layer(&mut app, "Blue", "#0000ff", 10);
    let other = add_layer(&mut app, "Other", "#00ff00", 14);
    app.run("layer.select", json!({"layer":red.0})).unwrap();
    app.run("layer.select", json!({"layer":blue.0,"mode":"add"})).unwrap();
    app.run("edit.keyboardShortcuts", json!({"set":{QUICK_EXPORT:""}})).unwrap();
    (app, [red, blue, other])
}

fn choose_from_layer_menu(app: crate::PhotocraftApp, target: LayerId, native: bool) -> crate::PhotocraftApp {
    let target = app.session.active().unwrap().doc.layer(target).unwrap().clone();
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut harness = Harness::builder().with_size(egui::vec2(450.0, 1080.0)).build_ui_state(
        move |ui, app: &mut crate::PhotocraftApp| {
            let st = app.session.active().unwrap();
            let on_set = st.is_layer_selected(target.id) && st.selected_layers().len() > 1;
            let mut actions = Vec::new();
            if native {
                contents(app, ui, &target, on_set, &mut actions, true);
            } else {
                show(app, ui, &target, on_set, &mut actions);
            }
            for (id, params) in actions {
                if params.is_null() {
                    crate::menus::invoke(app, ui.ctx(), &id, json!({})).unwrap();
                } else {
                    app.run(&id, params).unwrap();
                }
            }
        },
        app,
    );
    harness.get_by_label("Quick Export As PNG").click();
    harness.run_steps(3);
    harness.into_state()
}

#[test]
fn selected_row_exports_all_selected_pngs_with_one_folder_prompt_in_both_layer_menus() {
    for native in [false, true] {
        let folder = TestFolder::new();
        let chosen = folder.0.to_string_lossy().into_owned();
        let calls = Rc::new(Cell::new(0));
        let observed = calls.clone();
        let services = crate::Services {
            pick_layer_png_folder: Some(Box::new(move || {
                observed.set(observed.get() + 1);
                Some(chosen.clone())
            })),
            pick_save: Some(Box::new(|_| panic!("batch export must never ask where to save individual PNGs"))),
            ..Default::default()
        };
        let (app, [red, blue, _]) = app(services);
        let selected = app.session.active().unwrap().selected_layers();
        assert_eq!(selected.len(), 2);
        assert!(selected.contains(&red) && selected.contains(&blue));
        let revision = app.session.active().unwrap().revision;
        // Use the selected row that is not primary to catch an unwanted layer.select.
        let app = choose_from_layer_menu(app, red, native);
        assert_eq!(calls.get(), 1, "native={native}");
        assert_eq!(app.session.active().unwrap().selected_layers(), selected);
        assert_eq!(app.session.active().unwrap().revision, revision);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 2);
        for (name, expected_width) in [("Red.png", 6), ("Blue.png", 10)] {
            let encoded = std::fs::read(folder.0.join(name)).unwrap();
            let image = photocraft_io::import(name, &encoded).unwrap().document;
            assert_eq!(image.size, Size::new(expected_width, 8));
        }
        assert!(!app.ui.status_error);
    }
}

#[test]
fn cancelled_folder_prompt_leaves_the_selection_and_status_alone() {
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    let services = crate::Services {
        pick_layer_png_folder: Some(Box::new(move || {
            observed.set(observed.get() + 1);
            None
        })),
        pick_save: Some(Box::new(|_| panic!("cancelled batch export must not fall through to a save-file dialog"))),
        ..Default::default()
    };
    let (mut app, [red, _, _]) = app(services);
    app.ui.status = "Existing status".into();
    let selection = app.session.active().unwrap().selected_layers();
    let app = choose_from_layer_menu(app, red, true);
    assert_eq!(calls.get(), 1);
    assert_eq!(app.session.active().unwrap().selected_layers(), selection);
    assert_eq!(app.ui.status, "Existing status");
    assert!(!app.ui.status_error);
}

#[test]
fn failed_layer_is_named_and_other_selected_pngs_are_exported() {
    let folder = TestFolder::new();
    let directory = folder.0.to_string_lossy().into_owned();
    let services = crate::Services { pick_layer_png_folder: Some(Box::new(move || Some(directory.clone()))), ..Default::default() };
    let (mut app, [red, _, _]) = app(services);
    app.run("layer.new.layer", json!({"name":"Empty"})).unwrap();
    app.run("layer.select", json!({"layer":red.0,"mode":"add"})).unwrap();
    let app = choose_from_layer_menu(app, red, true);
    assert!(folder.0.join("Red.png").is_file());
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    assert!(app.ui.status_error);
    assert_eq!(app.ui.status, "Exported 1 of 2 layers as PNG");
    let notice = app.ui.notices.last().unwrap();
    assert!(notice.lines.iter().any(|line| line.contains("Empty") && line.contains("the layer is empty")));
}

#[test]
fn chosen_folder_is_checked_again_by_the_automation_command_policy() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let folder = TestFolder::new();
    let directory = folder.0.to_string_lossy().into_owned();
    let services = crate::Services {
        pick_layer_png_folder: Some(Box::new(move || Some(directory.clone()))),
        automation_command: Some(Box::new(|id, params| {
            if id == QUICK_EXPORT && params.get("directory").is_some() { Err("chosen folder is not authorized".into()) } else { Ok(()) }
        })),
        ..Default::default()
    };
    let (mut app, _) = app(services);
    app.automation_input = true;
    let error = crate::menus::invoke(&mut app, &egui::Context::default(), QUICK_EXPORT, json!({})).unwrap_err();
    assert_eq!(error, "chosen folder is not authorized");
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn unselected_row_uses_save_file_and_explicit_legacy_path_bypasses_choosers() {
    let folder = TestFolder::new();
    let single_path = folder.0.join("Other.png");
    let suggested_path = single_path.to_string_lossy().into_owned();
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    let services = crate::Services {
        pick_layer_png_folder: Some(Box::new(|| panic!("single export must not use the folder chooser"))),
        pick_save: Some(Box::new(move |suggested| {
            assert_eq!(suggested, "Other.png");
            observed.set(observed.get() + 1);
            Some(suggested_path.clone())
        })),
        export: Some(Box::new(|doc, name, _| {
            photocraft_io::export(doc, name, &Default::default()).map(|out| (out.bytes, out.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let (app, [red, _, other]) = app(services);
    let mut app = choose_from_layer_menu(app, other, false);
    assert_eq!(calls.get(), 1);
    assert_eq!(app.session.active().unwrap().selected_layers(), [other]);
    assert!(single_path.is_file());
    let path = folder.0.join("Legacy.png");
    let result = crate::menus::invoke(&mut app, &egui::Context::default(), QUICK_EXPORT, json!({"layer":red.0,"path":path})).unwrap();
    assert_eq!(result["width"], 6);
    assert!(path.is_file());
    assert_eq!(calls.get(), 1);
}
