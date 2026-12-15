//! Polygonal Lasso through the real canvas: a double-click closes the polygon, and a
//! new-selection polygon hides the selection it replaces while it is drawn (⇧ or ⌥ at the first
//! click keep it, to add to or subtract from), replacing it in one history step.

use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ViewXform;
use crate::state::Tool;

fn harness() -> Harness<'static, PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::PolygonLasso;
    // 60 fps, so a double-click's two clicks fall inside egui's 0.3 s window.
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut PhotocraftApp| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::shortcuts::handle(app, &ctx);
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    h.run_steps(4);
    // 100 %: one document pixel per point.
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.fit_pending = false;
    h.run_steps(2);
    h
}

fn screen(h: &Harness<'static, PhotocraftApp>, x: f32, y: f32) -> Pos2 {
    let app = h.state();
    let v = &app.ui.views[0];
    let xf = ViewXform {
        rotation: v.rotation,
        rect: crate::rulers::content_rect(app, app.last_canvas_rect),
        zoom: v.zoom,
        center: v.center,
        flip: app.ui.view.flip_horizontal,
    };
    xf.to_screen(x, y)
}

fn button(h: &mut Harness<'static, PhotocraftApp>, p: Pos2, down: bool, m: Modifiers) {
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: m });
    h.run_steps(1);
}

/// A click at document point `(x, y)`, the pointer still between press and release.
fn click(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32, m: Modifiers) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true, m);
    button(h, p, false, m);
}

fn double_click(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32) {
    click(h, x, y, Modifiers::NONE);
    click(h, x, y, Modifiers::NONE);
    h.run_steps(1);
}

fn selection(h: &Harness<'static, PhotocraftApp>) -> Option<Rect> {
    h.state().session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds())
}

fn near(r: Rect, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    r.x0.abs_diff(x0) <= 1 && r.y0.abs_diff(y0) <= 1 && r.x1.abs_diff(x1) <= 1 && r.y1.abs_diff(y1) <= 1
}

#[test]
fn double_click_closes_the_polygon_at_the_last_point() {
    let mut h = harness();
    click(&mut h, 50.0, 50.0, Modifiers::NONE);
    h.run_steps(30); // Well past egui's double-click delay: separate clicks.
    click(&mut h, 150.0, 50.0, Modifiers::NONE);
    h.run_steps(30);
    double_click(&mut h, 150.0, 150.0);
    assert!(h.state().ui.polygon.is_empty(), "the polygon closed: {:?}", h.state().ui.polygon);
    let r = selection(&h).expect("a selection");
    assert!(near(r, 50, 50, 150, 150), "the triangle's bounds: {r:?}");
    // Only one vertex was added at the double-click, not a duplicate starting a new polygon.
    h.run_steps(30);
    assert!(h.state().ui.polygon.is_empty());
}

/// Vertices placed quickly: egui counts the double-click's second click as a triple click (the
/// vertex before it was under 0.6 s earlier). It still closes the polygon.
#[test]
fn double_click_closes_the_polygon_after_quickly_placed_vertices() {
    let mut h = harness();
    click(&mut h, 50.0, 50.0, Modifiers::NONE);
    h.run_steps(12);
    click(&mut h, 150.0, 50.0, Modifiers::NONE);
    h.run_steps(12);
    double_click(&mut h, 150.0, 150.0);
    assert!(h.state().ui.polygon.is_empty(), "{:?}", h.state().ui.polygon);
    assert!(selection(&h).is_some_and(|r| near(r, 50, 50, 150, 150)), "{:?}", selection(&h));
}

/// Double-clicking on the first vertex: the first click closes the polygon, and the second must
/// not start a new one (which would deselect what was just made).
#[test]
fn double_click_on_the_first_vertex_keeps_the_new_selection() {
    let mut h = harness();
    for (x, y) in [(50.0, 50.0), (150.0, 50.0), (150.0, 150.0)] {
        click(&mut h, x, y, Modifiers::NONE);
        h.run_steps(30);
    }
    double_click(&mut h, 50.0, 50.0);
    assert!(h.state().ui.polygon.is_empty());
    assert!(selection(&h).is_some_and(|r| near(r, 50, 50, 150, 150)), "{:?}", selection(&h));
}

/// Three clicks and Enter: a triangle with corners at the first three points.
fn triangle(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32, m: Modifiers) {
    h.event(egui::Event::ModifiersChanged(m));
    h.run_steps(1);
    for (dx, dy) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)] {
        click(h, x + dx, y + dy, m);
        h.run_steps(30); // Not a double-click with the click before.
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
}

fn steps(h: &Harness<'static, PhotocraftApp>) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

fn place_polyline(h: &mut Harness<'static, PhotocraftApp>, points: &[(f32, f32)]) {
    for &(x, y) in points {
        click(h, x, y, Modifiers::NONE);
        h.run_steps(30);
    }
}

fn control(h: &mut Harness<'static, PhotocraftApp>, held: bool) {
    modifier_key(h, egui::Key::ControlLeft, Modifiers::CTRL | Modifiers::COMMAND, held);
}

fn modifier_key(h: &mut Harness<'static, PhotocraftApp>, key: egui::Key, mods: Modifiers, held: bool) {
    // The native event loop sends the modifier change before the physical key event.
    let modifiers = if held { mods } else { Modifiers::NONE };
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::Key { key, physical_key: Some(key), pressed: held, repeat: false, modifiers });
    h.run_steps(1);
}

#[test]
fn tapping_control_closes_at_the_last_placed_vertex_in_one_undo_step() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    let before = steps(&h);
    place_polyline(&mut h, &[(50.0, 50.0), (150.0, 50.0)]);
    control(&mut h, true);
    control(&mut h, false);
    assert_eq!(h.state().ui.polygon.len(), 2, "two points cannot close a polygon");
    place_polyline(&mut h, &[(150.0, 150.0)]);
    let away_from_start = screen(&h, 220.0, 175.0);
    h.event(egui::Event::PointerMoved(away_from_start));
    control(&mut h, true);
    assert_eq!(h.state().ui.polygon.len(), 3, "keep the shape open until release so Ctrl can be chorded");
    control(&mut h, false);
    assert!(h.state().ui.polygon.is_empty());
    assert!(selection(&h).is_some_and(|r| near(r, 50, 50, 150, 150)), "{:?}", selection(&h));
    assert_eq!(steps(&h), before + 1);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(selection(&h).is_some_and(|r| near(r, 200, 150, 300, 250)), "{:?}", selection(&h));
}

#[test]
fn tapping_command_handles_the_physical_mac_super_key() {
    let mut h = harness();
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    place_polyline(&mut h, &[(50.0, 50.0), (150.0, 50.0), (150.0, 150.0)]);
    let mods = Modifiers::MAC_CMD | Modifiers::COMMAND;
    modifier_key(&mut h, egui::Key::SuperRight, mods, true);
    assert_eq!(h.state().ui.polygon.len(), 3);
    modifier_key(&mut h, egui::Key::SuperRight, mods, false);
    assert!(h.state().ui.polygon.is_empty());
    assert!(selection(&h).is_some_and(|r| near(r, 50, 50, 150, 150)), "{:?}", selection(&h));
}

#[test]
fn control_click_places_an_additive_final_vertex_even_if_control_is_released_before_the_mouse() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    click(&mut h, 50.0, 50.0, Modifiers::SHIFT);
    h.run_steps(30);
    place_polyline(&mut h, &[(150.0, 50.0)]);
    let p = screen(&h, 150.0, 150.0);
    h.event(egui::Event::PointerMoved(p));
    control(&mut h, true);
    button(&mut h, p, true, Modifiers::CTRL | Modifiers::COMMAND);
    control(&mut h, false);
    assert_eq!(h.state().ui.polygon.len(), 2);
    button(&mut h, p, false, Modifiers::NONE);
    assert!(h.state().ui.polygon.is_empty());
    assert!(selection(&h).is_some_and(|r| near(r, 50, 50, 300, 250)), "{:?}", selection(&h));
}

#[test]
fn control_z_undoes_without_finishing_the_polygon() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    place_polyline(&mut h, &[(50.0, 50.0), (150.0, 50.0), (150.0, 150.0)]);
    control(&mut h, true);
    for pressed in [true, false] {
        h.event(egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed, repeat: false, modifiers: Modifiers::CTRL | Modifiers::COMMAND });
        h.run_steps(1);
    }
    control(&mut h, false);
    assert_eq!(h.state().ui.polygon.len(), 3);
    assert!(selection(&h).is_none(), "Ctrl+Z undoes the earlier rectangle");
}

#[test]
fn changing_documents_clears_a_polygon_armed_for_control_release() {
    let mut h = harness();
    place_polyline(&mut h, &[(50.0, 50.0), (150.0, 50.0), (150.0, 150.0)]);
    control(&mut h, true);
    h.state_mut().run("file.new", json!({"width": 400, "height": 300})).unwrap();
    h.state_mut().sync_views();
    control(&mut h, false);
    assert!(h.state().ui.polygon.is_empty());
    assert!(h.state().session.documents().iter().all(|s| s.doc.selection.is_none()));
}

/// A new polygon hides the selection it will replace; Esc brings it back untouched.
#[test]
fn a_new_polygon_hides_the_selection_and_esc_restores_it() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    h.run_steps(1);
    let before = steps(&h);
    click(&mut h, 20.0, 20.0, Modifiers::NONE);
    assert_eq!(h.state().ui.polygon.len(), 1);
    assert!(crate::canvas::polygon_replaces_selection(h.state()), "the old outline is hidden");
    assert_eq!(steps(&h), before, "starting a polygon records nothing");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().ui.polygon.is_empty());
    assert!(!crate::canvas::polygon_replaces_selection(h.state()));
    assert!(selection(&h).is_some_and(|r| near(r, 200, 150, 300, 250)), "{:?}", selection(&h));
    assert_eq!(steps(&h), before);
}

/// Replacing a selection is one history step, and one Undo brings the old selection back.
#[test]
fn replacing_a_selection_is_one_history_step() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    h.run_steps(1);
    let before = steps(&h);
    triangle(&mut h, 20.0, 20.0, Modifiers::NONE);
    assert!(selection(&h).is_some_and(|r| near(r, 20, 20, 120, 120)), "{:?}", selection(&h));
    assert_eq!(steps(&h), before + 1);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(selection(&h).is_some_and(|r| near(r, 200, 150, 300, 250)), "{:?}", selection(&h));
}

/// ⇧ (add) and ⌥ (subtract) at the first click keep the selection in view, and the polygon
/// combines in that mode even when it is closed with a bare Enter.
#[test]
fn modifiers_at_the_first_click_keep_and_combine_the_selection() {
    let mut h = harness();
    h.state_mut().run("select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 100})).unwrap();
    h.run_steps(1);
    for m in [Modifiers::SHIFT, Modifiers::ALT] {
        h.event(egui::Event::ModifiersChanged(m));
        h.run_steps(1);
        click(&mut h, 20.0, 20.0, m);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(1);
        assert_eq!(h.state().ui.polygon.len(), 1, "{m:?}");
        assert!(!crate::canvas::polygon_replaces_selection(h.state()), "{m:?}: the selection stays in view");
        h.key_press(egui::Key::Escape);
        h.run_steps(30);
    }
    triangle(&mut h, 20.0, 20.0, Modifiers::SHIFT);
    assert!(selection(&h).is_some_and(|r| near(r, 20, 20, 300, 250)), "added: {:?}", selection(&h));
}

/// A new polygon over no selection records one step: the selection it makes.
#[test]
fn a_new_polygon_without_a_selection_adds_one_step() {
    let mut h = harness();
    let before = steps(&h);
    click(&mut h, 20.0, 20.0, Modifiers::NONE);
    assert_eq!(h.state().ui.polygon.len(), 1);
    assert_eq!(steps(&h), before);
    h.run_steps(30);
    h.key_press(egui::Key::Escape);
    h.run_steps(30);
    triangle(&mut h, 20.0, 20.0, Modifiers::NONE);
    assert_eq!(steps(&h), before + 1);
}

/// The options bar's Feather softens the Lasso and Polygonal Lasso; the Patch Tool, which has no
/// Feather, keeps a hard edge.
#[test]
fn lasso_tools_apply_the_options_bar_feather() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool_options.feather = 4.0;
    let corners = [(40.0, 30.0), (160.0, 30.0), (160.0, 120.0), (40.0, 120.0)];
    let coverage = |app: &PhotocraftApp, x: i32| app.session.active().unwrap().doc.selection.as_ref().map_or(0.0, |m| m.sample_channel(x, 75, 0));
    let drag = |app: &mut PhotocraftApp, tool: Tool| {
        app.run("select.deselect", json!({})).ok();
        app.ui.tool = tool;
        tool_event(app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
        for (x, y) in corners.iter().skip(1) {
            tool_event(app, ToolEvent::Move { x: *x, y: *y, pressure: 1.0 }, Modifiers::NONE);
        }
        tool_event(app, ToolEvent::Up { x: 40.0, y: 120.0 }, Modifiers::NONE);
    };
    let soft = |app: &PhotocraftApp| coverage(app, 37) > 0.05 && coverage(app, 41) < 0.95;
    drag(&mut app, Tool::Lasso);
    assert!(soft(&app), "lasso: {} {}", coverage(&app, 37), coverage(&app, 41));
    app.ui.tool = Tool::PolygonLasso;
    for (x, y) in corners {
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x, y }, Modifiers::NONE);
    }
    crate::canvas::commit_polygon(&mut app);
    assert!(soft(&app), "polygonal: {} {}", coverage(&app, 37), coverage(&app, 41));
    drag(&mut app, Tool::Patch);
    assert_eq!((coverage(&app, 37), coverage(&app, 41)), (0.0, 1.0), "patch: a hard edge");
}
