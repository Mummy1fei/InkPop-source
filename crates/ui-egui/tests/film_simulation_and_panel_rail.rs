use egui::{Event, Modifiers, PointerButton, Pos2, Shape, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_ui_egui::panel_workspace::{Container, Tab};
use photocraft_ui_egui::{PhotocraftApp, camera_raw_ui, control, dock::Group, i18n, panels, theme::ThemeKind};
use serde_json::{Value, json};

fn raw(h: &Harness<'_, PhotocraftApp>) -> Value {
    control::inspect(h.state(), &h.ctx)["cameraRaw"].clone()
}

fn raw_request(h: &mut Harness<'_, PhotocraftApp>, request: Value) -> Value {
    let ctx = h.ctx.clone();
    camera_raw_ui::menu(h.state_mut(), &ctx, "filter.cameraRaw", &json!({"ui":request})).unwrap().unwrap()
}

#[test]
fn film_profile_selection_survives_preset_reload_and_commits() {
    let lang = i18n::Lang::from_code("zh-hans").unwrap();
    let tr = |text| i18n::tr_ctx(lang, "cameraRaw", text);
    let mut h = Harness::builder().with_size(vec2(1440.0, 1000.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, ThemeKind::Pro);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.prefs.edit(|p| p.interface.language = "zh-hans".into());
        app.run("file.new", json!({"width":128,"height":96})).unwrap();
        app.run("edit.fill", json!({"color":"#6f879c"})).unwrap();
        camera_raw_ui::open(&mut app, &cc.egui_ctx).unwrap();
        app
    });
    raw_request(&mut h, json!({"view":{"maximized":true}}));
    h.run_steps(8);
    let revision = h.state().session.active().unwrap().revision;
    assert_eq!(raw(&h)["params"]["filmSimulation"], "none");
    assert!(raw(&h)["filmControls"]["search"].is_null());
    h.get_by_label(tr("Film Simulation")).click();
    h.run_steps(8);
    assert!(painted(&h, tr("Fotufilm color and tone profiles")));
    let controls = raw(&h)["filmControls"].clone();
    assert_eq!(raw(&h)["tab"], "filmSimulation");
    assert_eq!(controls["stockCount"], 47);
    assert_eq!(controls["groups"].as_array().unwrap().len(), 7);
    assert_eq!(controls["groups"][0]["id"], "favorites");
    assert_eq!(controls["groups"][0]["open"], false);
    assert_eq!(controls["groups"][1]["open"], true);
    assert!(controls["options"][1]["thumbnail"].is_array());
    assert!(controls["options"][2]["thumbnail"].is_array());
    let rect = controls["search"].as_array().unwrap();
    let coordinate = |index: usize| rect[index].as_f64().unwrap() as f32;
    let center = egui::pos2((coordinate(0) + coordinate(2)) * 0.5, (coordinate(1) + coordinate(3)) * 0.5);
    h.hover_at(center);
    click(&mut h, center);
    h.event(Event::Text("vELvia".into()));
    h.run_steps(8);
    assert!(raw(&h)["filmControls"]["options"].as_array().unwrap().len() < 48);
    let filtered = raw(&h)["filmControls"].clone();
    let row = filtered["options"].as_array().unwrap().iter().find(|o| o["stock"] == "velvia50").unwrap();
    let n = |index: usize| row["thumbnail"][index].as_f64().unwrap() as f32;
    let photo = egui::pos2((n(0) + n(2)) * 0.5, (n(1) + n(3)) * 0.5);
    h.hover_at(photo);
    click(&mut h, photo);
    h.run_steps(8);
    assert_eq!(raw(&h)["params"]["filmSimulation"], "velvia50");
    raw_request(&mut h, json!({"tab":"edit"}));
    h.run_steps(4);
    assert!(raw(&h)["filmControls"]["search"].is_null());
    raw_request(&mut h, json!({"tab":"filmSimulation"}));
    h.run_steps(4);
    assert_eq!(raw(&h)["params"]["filmSimulation"], "velvia50");

    let name = "Velvia at 37";
    raw_request(&mut h, json!({"set":{"filmSimulationAmount":37.0}}));
    raw_request(&mut h, json!({"preset":{"action":"save","name":name}}));
    raw_request(&mut h, json!({"set":{"filmSimulation":"none","filmSimulationAmount":100.0}}));
    raw_request(&mut h, json!({"preset":{"action":"load","name":name}}));
    h.run_steps(8);
    let state = raw(&h);
    assert_eq!(state["params"]["filmSimulation"], "velvia50");
    assert_eq!(state["params"]["filmSimulationAmount"], 37.0);
    assert_eq!(h.state().session.active().unwrap().revision, revision);

    h.get_by_label(tr("OK")).click();
    h.run_steps(8);
    assert!(raw(&h).is_null());
    assert!(h.state().session.active().unwrap().revision > revision);
}

fn has_text(shape: &Shape, label: &str) -> bool {
    match shape {
        Shape::Text(text) => text.galley.job.text == label,
        Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, label)),
        _ => false,
    }
}

fn painted(h: &Harness<'_, PhotocraftApp>, label: &str) -> bool {
    h.output().shapes.iter().any(|shape| has_text(&shape.shape, label))
}

fn click(h: &mut Harness<'_, PhotocraftApp>, pos: Pos2) {
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(6);
}

#[test]
fn rail_paints_localized_group_and_selected_minimized_tab_tooltips() {
    let lang = i18n::Lang::from_code("zh-hans").unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.panels.color = false;
    app.ui.panels.layers = true;
    app.ui.dock.containers = vec![Container {
        id: 1,
        floating: true,
        minimized: true,
        selected: 1,
        tabs: vec![Tab { group: Group::Layers, index: 0 }, Tab { group: Group::Layers, index: 1 }],
        ..Default::default()
    }];
    let mut h = Harness::builder().with_size(vec2(1000.0, 800.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                i18n::with_language(lang, || panels::right_dock(app, ui));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, ThemeKind::Pro);
    h.run_steps(8);
    let group = i18n::tr(lang, "Color & Swatches");
    let restored_tab = i18n::tr(lang, "Channels");
    let group_point = h.get_by_label(group).rect().center();
    let restored_point = h.get_by_label(restored_tab).rect().center();
    for (label, point) in [(group, group_point), (restored_tab, restored_point)] {
        assert!(!painted(&h, label));
        h.hover_at(point);
        h.run_steps(60);
        assert!(painted(&h, label), "missing tooltip for {label}");
    }
    click(&mut h, restored_point);
    assert!(!h.state().ui.dock.containers[0].minimized);
    assert_eq!(h.state().ui.dock.containers[0].selected, 1);
}
