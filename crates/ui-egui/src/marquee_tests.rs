//! Marquee modifiers through the real canvas (#208): ⇧ during the drag draws a square or circle,
//! ⌥ draws from the centre (both together work too), a "W × H px" readout follows the cursor, and
//! modifiers held before the drag still pick add/subtract (#188) instead of constraining.

use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ViewXform;
use crate::state::Tool;

fn harness(tool: Tool) -> Harness<'static, PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_size(vec2(1000.0, 700.0)).build_ui_state(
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
    // 100 %: one document pixel per point, so drags land on whole pixels.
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

fn mods(h: &mut Harness<'static, PhotocraftApp>, m: Modifiers) {
    h.event(egui::Event::ModifiersChanged(m));
    h.run_steps(1);
}

fn button(h: &mut Harness<'static, PhotocraftApp>, p: Pos2, down: bool, m: Modifiers) {
    h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: m });
    h.run_steps(1);
}

/// Move the pointer to document point `(x, y)` in a few steps.
fn move_to(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(2);
}

fn press_at(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32, m: Modifiers) {
    let p = screen(h, x, y);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true, m);
    // Past egui's click distance, so the drag starts at the press point.
    move_to(h, x + 8.0, y + 6.0);
}

fn release_at(h: &mut Harness<'static, PhotocraftApp>, x: f32, y: f32, m: Modifiers) {
    move_to(h, x, y);
    button(h, screen(h, x, y), false, m);
    h.run_steps(2);
}

fn selection(h: &Harness<'static, PhotocraftApp>) -> Rect {
    h.state().session.active().unwrap().doc.selection.as_ref().map_or(Rect::EMPTY, |s| s.content_bounds())
}

#[test]
fn native_selection_gestures_clear_the_first_row_and_column_at_reduced_zoom() {
    let m = Modifiers::NONE;
    for tool in [Tool::RectMarquee, Tool::Lasso, Tool::PolygonLasso] {
        let mut h = harness(tool);
        let app = h.state_mut();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color":"#ffffff"})).unwrap();
        app.ui.views[0].zoom = 0.25;
        app.ui.extras.snap = tool == Tool::RectMarquee;
        app.ui.view.snap_to.document_bounds = false;
        for orientation in ["vertical", "horizontal"] {
            app.run("view.newGuide", json!({"orientation":orientation,"position":3})).unwrap();
        }
        h.run_steps(2);
        if tool == Tool::PolygonLasso {
            for (x, y) in [(2.0, 3.0), (200.0, 3.0), (200.0, 140.0), (2.0, 140.0)] {
                move_to(&mut h, x, y);
                let p = screen(&h, x, y);
                button(&mut h, p, true, m);
                button(&mut h, p, false, m);
            }
            h.key_press(egui::Key::Enter);
        } else {
            move_to(&mut h, 2.0, 3.0);
            let p = screen(&h, 2.0, 3.0);
            button(&mut h, p, true, m);
            if tool == Tool::Lasso {
                for (x, y) in [(200.0, 3.0), (200.0, 140.0), (2.0, 140.0)] {
                    move_to(&mut h, x, y);
                }
                release_at(&mut h, 2.0, 3.0, m);
            } else {
                release_at(&mut h, 200.0, 140.0, m);
            }
        }
        h.run_steps(2);
        let bounds = selection(&h);
        assert_eq!((bounds.x0, bounds.y0), (0, 0), "{tool:?}");
        h.key_press(egui::Key::Delete);
        h.run_steps(2);
        let alpha = |h: &Harness<'static, PhotocraftApp>, x, y| {
            let st = h.state().session.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().sample_channel(x, y, 3)
        };
        for (x, y) in [(0, 0), (100, 0), (0, 80), (100, 80)] {
            assert_eq!(alpha(&h, x, y), 0.0, "{tool:?} at {x}, {y}");
        }
        assert_eq!(alpha(&h, 300, 200), 1.0, "{tool:?}");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(alpha(&h, 0, 0), 1.0, "{tool:?}");
        h.state_mut().run("edit.redo", json!({})).unwrap();
        assert_eq!(alpha(&h, 0, 0), 0.0, "{tool:?}");
    }
}

#[test]
fn native_marquee_keeps_reduced_zoom_edge_precision_with_rotation_flip_and_dpi() {
    let h = harness(Tool::RectMarquee);
    let mut xf = ViewXform::active(h.state()).unwrap();
    xf.zoom = 0.25;
    xf.rotation = 27.0;
    xf.flip = true;
    for (raw, expected) in [([2.0, 299.0], [0.0, 300.0]), ([399.0, 1.0], [400.0, 0.0]), ([-3.0, 305.0], [-3.0, 305.0]), ([4.0, 296.0], [4.0, 296.0])] {
        let point = xf.to_screen(raw[0], raw[1]);
        let actual = xf.selection_input_point(h.state(), point, Tool::RectMarquee, 1.5, None);
        for (value, expected) in actual.into_iter().zip(expected) {
            assert!((value - expected).abs() < 0.001, "{raw:?}: {actual:?}");
        }
    }
    // Native conversion is unchanged with at least one physical pixel per artwork pixel.
    let point = xf.to_screen(1.0, 299.0);
    assert_eq!(xf.selection_input_point(h.state(), point, Tool::RectMarquee, 4.0, None), xf.to_doc(point));
}

/// The two-row readout shows `W: {w} px` and `H: {ht} px` (Photoshop's format).
fn readout(h: &Harness<'static, PhotocraftApp>, w: i32, ht: i32) -> bool {
    let labels = h.query_by_label("W:").is_some() && h.query_by_label("H:").is_some();
    let count = |v: i32| h.query_all_by_label(&format!("{v} px")).count();
    let values = if w == ht { count(w) == 2 } else { count(w) == 1 && count(ht) == 1 };
    labels && values && h.query_all_by_label_contains(" px").count() == 2
}

#[test]
fn shift_during_the_drag_draws_a_square_and_the_readout_follows() {
    let mut h = harness(Tool::RectMarquee);
    press_at(&mut h, 50.0, 50.0, Modifiers::NONE);
    move_to(&mut h, 150.0, 90.0);
    assert!(readout(&h, 100, 40), "free drag: 100 × 40");
    mods(&mut h, Modifiers::SHIFT);
    move_to(&mut h, 150.0, 91.0);
    assert!(readout(&h, 100, 100), "⇧: the larger extent wins");
    release_at(&mut h, 150.0, 91.0, Modifiers::SHIFT);
    mods(&mut h, Modifiers::NONE);
    assert_eq!(selection(&h), Rect::new(50, 50, 150, 150));
    assert!(h.query_by_label("W:").is_none() && h.query_by_label_contains(" px").is_none(), "the readout goes away with the drag");
}

#[test]
fn alt_draws_from_the_centre_and_shift_alt_a_centred_circle() {
    let mut h = harness(Tool::RectMarquee);
    press_at(&mut h, 200.0, 150.0, Modifiers::NONE);
    mods(&mut h, Modifiers::ALT);
    move_to(&mut h, 240.0, 170.0);
    assert!(readout(&h, 80, 40));
    release_at(&mut h, 240.0, 170.0, Modifiers::ALT);
    mods(&mut h, Modifiers::NONE);
    assert_eq!(selection(&h), Rect::new(160, 130, 240, 170), "centred on the press point");
    // Elliptical, ⇧⌥: a circle centred on the press point (replacing the selection).
    let mut h = harness(Tool::EllipseMarquee);
    press_at(&mut h, 200.0, 150.0, Modifiers::NONE);
    mods(&mut h, Modifiers::SHIFT | Modifiers::ALT);
    move_to(&mut h, 230.0, 160.0);
    assert!(readout(&h, 60, 60));
    release_at(&mut h, 230.0, 160.0, Modifiers::SHIFT | Modifiers::ALT);
    mods(&mut h, Modifiers::NONE);
    let r = selection(&h);
    assert!(r.x0.abs_diff(170) <= 1 && r.x1.abs_diff(230) <= 1 && r.y0.abs_diff(120) <= 1 && r.y1.abs_diff(180) <= 1, "{r:?}");
}

#[test]
fn modifiers_held_before_the_drag_pick_the_mode_not_the_shape() {
    // #188: ⇧ held at the press adds (no square); released and pressed again it constrains.
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    mods(&mut h, Modifiers::SHIFT);
    press_at(&mut h, 100.0, 100.0, Modifiers::SHIFT);
    move_to(&mut h, 180.0, 130.0);
    assert!(readout(&h, 80, 30), "not squared by the add-mode ⇧");
    release_at(&mut h, 180.0, 130.0, Modifiers::SHIFT);
    mods(&mut h, Modifiers::NONE);
    assert_eq!(selection(&h), Rect::new(10, 10, 180, 130), "added to the first selection");
    let st = h.state().session.active().unwrap();
    let sel = st.doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(20, 20, 0) > 0.99 && sel.sample_channel(150, 120, 0) > 0.99 && sel.sample_channel(60, 60, 0) < 0.01);
    // ⇧ at the press, released, pressed again: add mode and a square.
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    mods(&mut h, Modifiers::SHIFT);
    press_at(&mut h, 100.0, 100.0, Modifiers::SHIFT);
    mods(&mut h, Modifiers::NONE);
    move_to(&mut h, 180.0, 130.0);
    mods(&mut h, Modifiers::SHIFT);
    move_to(&mut h, 180.0, 131.0);
    assert!(readout(&h, 80, 80));
    release_at(&mut h, 180.0, 131.0, Modifiers::SHIFT);
    mods(&mut h, Modifiers::NONE);
    let st = h.state().session.active().unwrap();
    let sel = st.doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(20, 20, 0) > 0.99, "still added");
    assert!(sel.sample_channel(170, 170, 0) > 0.99 && sel.sample_channel(170, 185, 0) < 0.01, "an 80 px square");
    // ⌥ held at the press subtracts.
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap();
    mods(&mut h, Modifiers::ALT);
    press_at(&mut h, 100.0, 100.0, Modifiers::ALT);
    release_at(&mut h, 150.0, 120.0, Modifiers::ALT);
    mods(&mut h, Modifiers::NONE);
    let st = h.state().session.active().unwrap();
    let sel = st.doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(120, 110, 0) < 0.01 && sel.sample_channel(90, 110, 0) > 0.99, "subtracted, not centred");
}

/// `cargo test --release -p photocraft-ui-egui marquee_drag_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn marquee_drag_bench() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 6000, "height": 4000})).unwrap();
    app.run("filter.render.clouds", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::RectMarquee;
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
    h.run_steps(6);
    press_at(&mut h, 1000.0, 1000.0, Modifiers::NONE);
    mods(&mut h, Modifiers::SHIFT | Modifiers::ALT);
    let n = 60;
    let t0 = std::time::Instant::now();
    for i in 0..n {
        let p = screen(&h, 1500.0 + i as f32 * 20.0, 1300.0 + i as f32 * 7.0);
        h.event(egui::Event::PointerMoved(p));
        h.step();
    }
    let ms = t0.elapsed().as_secs_f64() * 1e3 / f64::from(n);
    eprintln!("marquee drag on 6000x4000 (shift+alt, readout): {ms:.2} ms per frame");
    assert!(h.query_by_label("W:").is_some());
}

/// An 80×60 transparent document, red over (10..30)², that square selected, Rectangular Marquee.
fn painted() -> (PhotocraftApp, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::RectMarquee;
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    (app, layer)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: Modifiers) {
    use crate::canvas::{ToolEvent, tool_event};
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// A drag inside the ants moves the outline (`select.transformSelection`); ⇧ still draws (adds);
/// a click inside deselects.
#[test]
fn drag_inside_the_selection_moves_the_outline() {
    let (mut app, layer) = painted();
    let sel = |app: &PhotocraftApp| app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
    drag(&mut app, [20.0, 20.0], [30.0, 25.0], Modifiers::NONE);
    assert_eq!(sel(&app), Some(Rect::new(20, 15, 40, 35)));
    assert_eq!(app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(12, 12)[3], 1.0, "pixels stay put");
    drag(&mut app, [30.0, 20.0], [60.0, 50.0], Modifiers::SHIFT);
    assert_eq!(sel(&app), Some(Rect::new(20, 15, 60, 50)));
    drag(&mut app, [30.0, 20.0], [30.0, 20.0], Modifiers::NONE);
    assert_eq!(sel(&app), None);
}

/// Ctrl temporarily uses Move: selected pixels preview while dragging and commit on release.
/// Once Ctrl is released the saved marquee tool again moves only the selection outline.
#[test]
fn cmd_drag_moves_selected_pixels_then_restores_outline_moves_v74() {
    use crate::canvas::{ToolEvent, tool_event};
    let (mut app, layer) = painted();
    // This fixture checks exact free movement, independent of smart-guide snapping.
    app.ui.view.show.smart_guides = false;
    let alpha = |d: &photocraft_doc::Document, x, y| d.layer(layer).unwrap().surface().unwrap().rgba(x, y)[3];
    let doc = |app: &PhotocraftApp| app.session.active().unwrap().doc.clone();
    let offset = |app: &PhotocraftApp| photocraft_engine::float_cmds::floating(app.session.active().unwrap()).map(|f| f.offset);
    let steps = app.session.active().unwrap().history.past_len();
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::COMMAND);
    tool_event(&mut app, ToolEvent::Move { x: 35.0, y: 20.0, pressure: 1.0 }, Modifiers::COMMAND);
    let (shown, _) = crate::move_ui::display_doc(&mut app, 0).expect("the piece shows at the pointer while dragging");
    assert!(alpha(&shown, 12, 20) == 0.0 && alpha(&shown, 40, 20) == 1.0);
    assert_eq!(alpha(&doc(&app), 12, 20), 1.0, "the preview does not commit document pixels");
    tool_event(&mut app, ToolEvent::Up { x: 35.0, y: 20.0 }, Modifiers::COMMAND);
    assert!(offset(&app).is_none(), "Move commits the floating selected pixels on release");
    assert_eq!(alpha(&doc(&app), 12, 20), 0.0);
    assert_eq!(alpha(&doc(&app), 40, 20), 1.0);
    assert_eq!(doc(&app).selection.as_ref().unwrap().content_bounds(), Rect::new(25, 10, 45, 30));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move Selected Pixels"));
    assert_eq!(app.ui.tool, Tool::RectMarquee);
    // The original marquee tool is back: a plain drag moves its outline, not the pixels.
    drag(&mut app, [30.0, 20.0], [30.0, 30.0], Modifiers::NONE);
    assert!(offset(&app).is_none());
    assert_eq!(doc(&app).selection.as_ref().unwrap().content_bounds(), Rect::new(25, 20, 45, 40));
    assert_eq!(alpha(&doc(&app), 40, 15), 1.0, "the pixel remains at its committed position");
    assert_eq!(alpha(&doc(&app), 40, 35), 0.0);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 2);
    // Undo the outline move, then undo the selected-pixel move independently.
    crate::menus::invoke(&mut app, &egui::Context::default(), "edit.undo", json!({})).unwrap();
    assert_eq!(doc(&app).selection.as_ref().unwrap().content_bounds(), Rect::new(25, 10, 45, 30));
    assert_eq!(alpha(&doc(&app), 40, 15), 1.0);
    crate::menus::invoke(&mut app, &egui::Context::default(), "edit.undo", json!({})).unwrap();
    assert!(offset(&app).is_none() && alpha(&doc(&app), 12, 20) == 1.0);
    assert_eq!(alpha(&doc(&app), 40, 20), 0.0);
    assert_eq!(doc(&app).selection.as_ref().unwrap().content_bounds(), Rect::new(10, 10, 30, 30));
    // Move again and deselect: the committed pixels remain, without a leftover float.
    drag(&mut app, [20.0, 20.0], [35.0, 30.0], Modifiers::COMMAND);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move Selected Pixels"));
    crate::menus::invoke(&mut app, &egui::Context::default(), "select.deselect", json!({})).unwrap();
    let d = doc(&app);
    assert!(d.selection.is_none() && offset(&app).is_none());
    assert!(alpha(&d, 12, 12) == 0.0 && alpha(&d, 26, 21) == 1.0 && alpha(&d, 44, 39) == 1.0);
    assert_eq!(app.ui.tool, Tool::RectMarquee);
}

/// Through the real canvas (mouse events): a drag inside the ants moves the selection.
#[test]
fn mouse_drag_inside_the_selection_moves_it() {
    let mut h = harness(Tool::RectMarquee);
    press_at(&mut h, 100.0, 80.0, Modifiers::NONE);
    release_at(&mut h, 200.0, 160.0, Modifiers::NONE);
    assert_eq!(selection(&h), Rect::new(100, 80, 200, 160), "drawn");
    press_at(&mut h, 150.0, 120.0, Modifiers::NONE);
    release_at(&mut h, 170.0, 130.0, Modifiers::NONE);
    assert_eq!(selection(&h), Rect::new(120, 90, 220, 170), "moved by (20, 10)");
}
