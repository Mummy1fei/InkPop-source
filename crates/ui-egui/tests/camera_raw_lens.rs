//! Pointer coverage through the normal Camera Raw Edit page.
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_ui_egui::{PhotocraftApp, camera_raw_ui, control, i18n, theme::ThemeKind};
use serde_json::{Value, json};

fn raw(h: &Harness<'_, PhotocraftApp>) -> Value {
    control::inspect(h.state(), &h.ctx)["cameraRaw"].clone()
}

fn menu(h: &mut Harness<'_, PhotocraftApp>, request: Value) -> Value {
    let ctx = h.ctx.clone();
    camera_raw_ui::menu(h.state_mut(), &ctx, "filter.cameraRaw", &json!({"ui":request})).unwrap().unwrap()
}

fn rect(value: &Value) -> Rect {
    let n = |i: usize| value[i].as_f64().unwrap() as f32;
    Rect::from_min_max(pos2(n(0), n(1)), pos2(n(2), n(3)))
}

fn click(h: &mut Harness<'_, PhotocraftApp>, pos: Pos2) {
    h.hover_at(pos);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(8);
}

#[test]
fn lens_controls_edit_the_filter_and_focus_uses_the_full_image_under_a_split() {
    let capture = std::env::var_os("INKPOP_LENS_SNAPSHOTS");
    let builder = Harness::builder().with_size(vec2(1440.0, 1000.0)).with_step_dt(1.0 / 60.0);
    let builder = if capture.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, ThemeKind::Pro);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.ui.panels.color = false;
        app.session.prefs.edit(|p| p.interface.language = "zh-hans".into());
        app.run("file.new", json!({"width":240,"height":150})).unwrap();
        app.run("edit.fill", json!({"color":"#6f879c"})).unwrap();
        for (x, y, w, h, color) in [(0, 101, 240, 49, "#284552"), (42, 31, 28, 68, "#f4af63"), (114, 48, 83, 76, "#182d45"), (145, 55, 14, 50, "#ffedc7")] {
            app.run("select.rect", json!({"x":x,"y":y,"width":w,"height":h})).unwrap();
            app.run("edit.fill", json!({"color":color})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
        }
        camera_raw_ui::open(&mut app, &cc.egui_ctx).unwrap();
        camera_raw_ui::menu(&mut app, &cc.egui_ctx, "filter.cameraRaw", &json!({"ui":{"view":{"maximized":true}}})).unwrap().unwrap();
        app
    });
    h.run_steps(6);
    let lang = i18n::Lang::from_code("zh-hans").unwrap();
    let tr = |s| i18n::tr_ctx(lang, "cameraRaw", s);
    let revision = h.state().session.active().unwrap().revision;
    let original = raw(&h);
    h.get_by_label(tr("Light")).click();
    h.run_steps(12);
    h.get_by_label(tr("Optics")).click();
    h.run_steps(12);
    let mut edit = |name, key| {
        let label = h.get_by_label(tr(name)).rect();
        click(&mut h, pos2(label.left() + 193.0, label.bottom() + 15.0));
        assert_ne!(raw(&h)["params"][key], original["params"][key], "{name}");
    };
    edit("Distortion", "opticsDistortion");
    edit("Vignetting", "opticsVignette");
    edit("Chromatic Aberration", "filmColorShift");
    edit("Film halation", "filmHalation");
    edit("Lens bloom", "lensBloom");
    edit("Horizontal streak", "lensStreak");
    edit("Glow radius (px)", "glowRadius");
    edit("Highlight threshold", "glowThreshold");
    if let Some(ref path) = capture {
        std::fs::create_dir_all(path).unwrap();
        h.render().unwrap().save(std::path::Path::new(path).join("optics.png")).unwrap();
    }
    h.get_by_label(tr("Optics")).click();
    h.run_steps(12);
    h.get_by_label(tr("Lens Blur")).click();
    h.run_steps(12);
    assert!(raw(&h)["lensControls"]["pick"].is_null());
    h.get_by_label(tr("Apply")).click();
    h.run_steps(12);
    assert_eq!(raw(&h)["params"]["lensBlurEnabled"], true);
    h.get_by_label(tr("Hexagon")).click();
    h.run_steps(12);
    assert_eq!(raw(&h)["params"]["lensBlurBokeh"], "hexagon");
    assert_eq!(raw(&h)["params"]["lensBlurAmount"], original["params"]["lensBlurAmount"]);
    let before_pick = menu(&mut h, json!({"view":{"comparison":"leftRightSplit","zoom":3.0}}));
    h.run_steps(6);
    h.get_by_label(tr("Pick Focus Point")).click();
    h.run_steps(4);
    assert_eq!(raw(&h)["pickingLensFocus"], true);
    assert_eq!(raw(&h)["requestedRevision"], before_pick["requestedRevision"]);
    let image = rect(&raw(&h)["previewRect"]);
    for fraction in [0.35, 0.66] {
        click(&mut h, image.min + image.size() * vec2(fraction, 0.4));
        let state = raw(&h);
        assert_eq!(state["zoom"], before_pick["zoom"]);
        if fraction < 0.5 {
            assert_eq!(state["pickingLensFocus"], true);
            assert_eq!(state["params"]["lensBlurFocusX"], original["params"]["lensBlurFocusX"]);
        } else {
            assert_eq!(state["pickingLensFocus"], false);
            assert!((state["params"]["lensBlurFocusX"].as_f64().unwrap() - 66.0).abs() < 0.1);
            assert!((state["params"]["lensBlurFocusY"].as_f64().unwrap() - 40.0).abs() < 0.1);
        }
    }
    h.get_by_label(tr("Pick Focus Point")).click();
    h.run_steps(4);
    assert_eq!(raw(&h)["pickingLensFocus"], true);
    if let Some(ref path) = capture {
        h.render().unwrap().save(std::path::Path::new(path).join("lens-focus.png")).unwrap();
    }
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(raw(&h)["pickingLensFocus"], false);
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    h.get_by_label(tr("OK")).click();
    h.run_steps(12);
    let document = h.state().session.active().unwrap();
    assert!(raw(&h).is_null());
    assert!(document.revision > revision);
}
