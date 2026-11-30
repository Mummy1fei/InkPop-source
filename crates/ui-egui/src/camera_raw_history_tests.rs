use super::super::{ProxyFrame, menu, open};
use super::*;
use crate::PhotocraftApp;
use serde_json::{Value, json};

fn fixture() -> (PhotocraftApp, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":32,"height":24,"depth":8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#506060"})).unwrap();
    let ctx = egui::Context::default();
    open(&mut app, &ctx).unwrap();
    (app, ctx)
}
fn control(app: &mut PhotocraftApp, ctx: &egui::Context, ui: Value) -> Value {
    menu(app, ctx, "filter.cameraRaw", &json!({"ui":ui})).unwrap().unwrap()
}

#[test]
fn raw_history_edits_undo_redo_branch_and_document_transaction() {
    let (mut app, ctx) = fixture();
    let steps = app.session.active().unwrap().history.past_len();
    assert_eq!(control(&mut app, &ctx, json!({}))["history"]["undoSteps"], 0);
    let color = control(&mut app, &ctx, json!({"set":{"temperature":15,"tint":-10}}))["params"].clone();
    control(&mut app, &ctx, json!({"tab":"presets"}));
    control(&mut app, &ctx, json!({"preset":{"action":"save","name":"Palette"}}));
    let mask = json!({"name":"Radial","exposure":0.75,"mask":{"kind":"radial","center":[0.5,0.5],"radius":[0.3,0.4],"feather":0.3}});
    let added = control(&mut app, &ctx, json!({"set":{"pointCurveRed":[[0,0],[100,80],[255,255]],"localAdjustments":[mask]},"maskEditor":{"selected":0}}));
    assert_eq!(added["history"]["undoSteps"], 2);
    control(&mut app, &ctx, json!({"maskEditor":{"action":{"kind":"rename","index":0,"name":"Subject"}}}));
    let state = control(&mut app, &ctx, json!({"undo":true}));
    assert_eq!(state["params"], added["params"]);
    assert_eq!(state["maskEditor"]["selected"], 0);
    assert_eq!(control(&mut app, &ctx, json!({"undo":true}))["params"], color);
    assert_eq!(control(&mut app, &ctx, json!({"redo":true}))["params"], added["params"]);
    control(&mut app, &ctx, json!({"preset":{"action":"load","name":"Palette"}}));
    let state = control(&mut app, &ctx, json!({}));
    assert_eq!(state["params"], color);
    assert_eq!(state["history"]["redoSteps"], 0);
    assert_eq!(control(&mut app, &ctx, json!({"undo":true}))["params"], added["params"]);
    assert_eq!(steps, app.session.active().unwrap().history.past_len());
    control(&mut app, &ctx, json!({"cancel":true}));
    assert_eq!(steps, app.session.active().unwrap().history.past_len());
    open(&mut app, &ctx).unwrap();
    assert_eq!(control(&mut app, &ctx, json!({}))["history"]["undoSteps"], 0);
    control(&mut app, &ctx, json!({"set":{"exposure":0.5}}));
    control(&mut app, &ctx, json!({"set":{"exposure":1.0}}));
    control(&mut app, &ctx, json!({"undo":true}));
    control(&mut app, &ctx, json!({"commit":true}));
    assert_eq!(steps + 1, app.session.active().unwrap().history.past_len());
}

#[test]
fn raw_history_slider_drag_is_one_step_and_old_worker_cannot_publish_after_undo() {
    let (mut app, ctx) = fixture();
    let d = app.camera_raw.as_mut().unwrap();
    let baseline = d.preview_revision;
    let (tx, rx) = std::sync::mpsc::channel();
    d.proxy_pending = Some(rx);
    let pointer = |pressed| egui::RawInput {
        events: vec![egui::Event::PointerButton { pos: egui::pos2(2.0, 3.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }],
        ..Default::default()
    };
    let _ = ctx.run_ui(pointer(true), |ui| {
        for value in [12.0, 18.0, 22.0] {
            d.params.temperature = value;
            d.queue_render(ui.ctx());
        }
        assert_eq!(d.history.counts(), (0, 0));
    });
    let _ = ctx.run_ui(pointer(false), |_| d.finish_history());
    assert_eq!(d.history.counts(), (1, 0));
    let obsolete = d.requested_revision;
    let frame = ProxyFrame {
        revision: obsolete,
        params: d.params.clone(),
        pixels: d.processed.clone(),
        unmasked: None,
        image: CameraRawDialog::image(&d.processed, d.pw, d.ph),
        histogram: d.after_histogram.clone(),
        histogram_ms: 0.0,
        render_ms: 0.0,
        live: None,
        global_stage: None,
        global_cache_hit: false,
    };
    assert!(d.navigate_history(&ctx, Direction::Undo));
    tx.send(Ok(frame)).unwrap();
    d.poll_render(&ctx);
    assert_eq!(d.preview_revision, baseline);
    assert!(d.preview_floor > obsolete);
    assert_eq!(d.params.temperature, 0.0);
    assert!(d.navigate_history(&ctx, Direction::Redo));
    assert_eq!(d.params.temperature, 22.0);
}

#[test]
fn raw_history_buttons_and_keyboard_operate_on_the_modal_only() {
    use egui_kittest::{Harness, kittest::Queryable};
    let (mut app, _) = fixture();
    app.camera_raw = None;
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_ui_state(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                super::super::show(app, ui.ctx());
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    let ctx = h.ctx.clone();
    open(h.state_mut(), &ctx).unwrap();
    control(h.state_mut(), &ctx, json!({"set":{"temperature":27}}));
    h.run_steps(3);
    h.get_by_label(tl!("Undo")).click();
    h.run_steps(3);
    assert_eq!(h.state().camera_raw.as_ref().unwrap().params.temperature, 0.0);
    h.get_by_label(tl!("Redo")).click();
    h.run_steps(3);
    assert_eq!(h.state().camera_raw.as_ref().unwrap().params.temperature, 27.0);
    for (key, shift, expected) in [(egui::Key::Z, false, 0.0), (egui::Key::Z, true, 27.0), (egui::Key::Z, false, 0.0), (egui::Key::Y, false, 27.0)] {
        let mods = egui::Modifiers { command: true, ctrl: true, shift, ..Default::default() };
        h.event(egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: mods });
        h.event(egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: mods });
        h.run_steps(2);
        assert_eq!(h.state().camera_raw.as_ref().unwrap().params.temperature, expected);
    }
}

#[test]
fn raw_history_shares_lut_payload_and_limits_steps() {
    let (mut app, ctx) = fixture();
    let cube = photocraft_cms::lutfile::write_cube(&photocraft_cms::lutfile::LutFile::from_fn("Invert", 2, |rgb| rgb.map(|v| 1.0 - v)));
    app.services.pick_lut = Some(Box::new(move || Some(("Invert.cube".into(), Ok(cube.as_bytes().to_vec())))));
    super::super::lut::execute(&mut app, &ctx, None).unwrap();
    let d = app.camera_raw.as_mut().unwrap();
    let table = d.params.color_lookup.values.clone();
    assert!(d.navigate_history(&ctx, Direction::Undo));
    assert!(!d.params.color_lookup.enabled);
    assert!(d.navigate_history(&ctx, Direction::Redo));
    assert!(Arc::ptr_eq(&table, &d.params.color_lookup.values));
    for value in 1..100 {
        d.params.temperature = value as f32;
        d.history.pending = true;
        d.finish_history();
    }
    assert_eq!(d.history.counts(), (MAX_STEPS, 0));
    assert!(d.history.entries.iter().all(|e| Arc::ptr_eq(&e.params.color_lookup.values, &table)));
}
