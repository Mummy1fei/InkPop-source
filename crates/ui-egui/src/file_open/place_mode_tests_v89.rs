use super::*;
use photocraft_doc::LayerContent;
use serde_json::json;

fn image_bytes() -> Vec<u8> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":5,"height":4,"background":"white"})).unwrap();
    photocraft_io::export(&session.active().unwrap().doc, "place.png", &Default::default()).unwrap().bytes
}

fn app_for_place(smart: bool) -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width":17,"height":13})).unwrap();
    app.session.prefs.edit(|p| p.general.always_create_smart_objects_when_placing = smart);
    app
}

fn active_is_smart(app: &PhotocraftApp) -> bool {
    let state = app.session.active().unwrap();
    matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, LayerContent::Smart(_))
}

#[test]
fn gui_byte_placement_follows_choice_but_linked_is_always_smart_v89() {
    for smart in [false, true] {
        let mut app = app_for_place(smart);
        let result = app.place_bytes("place.png", image_bytes(), None).unwrap();
        assert_eq!(result["asSmartObject"], smart);
        assert_eq!(active_is_smart(&app), smart);
        let result = app.place_bytes("place.png", image_bytes(), Some("linked.png".into())).unwrap();
        assert_eq!(result["asSmartObject"], true);
        assert!(active_is_smart(&app));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct DropImage(std::path::PathBuf, Vec<u8>);

#[cfg(not(target_arch = "wasm32"))]
impl egui::DroppedFile for DropImage {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.1.clone())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_path_and_memory_drop_placement_follow_same_choice_v89() {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for smart in [false, true] {
        for disk in [false, true] {
            let mut app = app_for_place(smart);
            let bytes = image_bytes();
            let path = if disk {
                let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!("inkpop-place-v89-{}-{serial}.png", std::process::id()));
                std::fs::write(&path, &bytes).unwrap();
                path
            } else {
                std::path::PathBuf::from("memory.png")
            };
            let document = app.session.active().unwrap().doc.id;
            app.drop_places.push_back(crate::file_open::DroppedPlacement { file: std::sync::Arc::new(DropImage(path.clone(), bytes)), document });
            app.place_next_dropped(&egui::Context::default());
            assert!(app.ui.transform.is_none() && app.transform_preview.is_none(), "smart={smart},disk={disk}");
            assert_eq!(active_is_smart(&app), smart, "smart={smart},disk={disk}");
            assert!(app.drop_places.is_empty());
            assert!(app.session.undo());
            if disk {
                std::fs::remove_file(&path).unwrap();
            }
        }
    }
}

#[test]
fn gui_picker_follows_transform_choice_and_linked_history_v143() {
    let ctx = egui::Context::default();
    for ask in [false, true] {
        for linked in [false, true] {
            let mut app = app_for_place(false);
            app.session.prefs.edit(|p| p.general.transform_after_placing = ask);
            app.services.pick_open = Some(Box::new(|| Some(("picked.png".into(), Ok(image_bytes())))));
            let command = if linked { "file.placeLinked" } else { "file.placeEmbedded" };
            crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
            assert_eq!(active_is_smart(&app), linked);
            assert_eq!(app.ui.transform.is_some(), ask);
            if ask {
                let t = app.ui.transform.as_mut().unwrap();
                t.quad = t.quad.map(|[x, y]| [x + 1.0, y + 1.0]);
                crate::transform_tool::commit(&mut app);
            } else {
                assert!(app.transform_preview.is_none());
                crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
                assert!(app.ui.transform.as_ref().unwrap().made.is_none());
                crate::transform_tool::cancel(&mut app);
            }
            let label = if linked { "Place Linked" } else { photocraft_engine::file_cmds::PLACE_PIXELS };
            assert_eq!(app.session.active().unwrap().history.undo_label(), Some(label));
            assert!(app.session.undo());
            assert_eq!(app.session.active().unwrap().doc.layers.len(), 1);
            assert!(app.session.redo());
            assert_eq!(active_is_smart(&app), linked);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn auto_placement_yields_and_skips_bad_files_without_history_v143() {
    let mut app = app_for_place(false);
    let ctx = egui::Context::default();
    let document = app.session.active().unwrap().doc.id;
    for (name, bytes) in [("first.png", image_bytes()), ("bad.png", vec![0]), ("last.png", image_bytes())] {
        app.drop_places.push_back(crate::file_open::DroppedPlacement { file: std::sync::Arc::new(DropImage(name.into(), bytes)), document });
    }
    for (name, left) in [("first", 2), ("last", 0)] {
        app.place_next_dropped(&ctx);
        assert!(app.ui.transform.is_none() && app.transform_preview.is_none());
        let state = app.session.active().unwrap();
        assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().name, name);
        assert_eq!(app.drop_places.len(), left);
    }
    for count in [2, 1] {
        assert!(app.session.undo());
        assert_eq!(app.session.active().unwrap().doc.layers.len(), count);
    }
}
