use super::*;
use egui_kittest::{Harness, kittest::Queryable};

fn app() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":16,"height":12,"background":"transparent"})).unwrap();
    app.run("edit.fill", json!({"color":"#406080"})).unwrap();
    app
}

#[test]
fn raw_tabs_v78_pointer_navigation_exposes_independent_pages_and_keeps_settings() {
    let mut h = Harness::builder().with_size(vec2(1400.0, 1000.0)).with_max_steps(96).build_ui_state(|ui, app: &mut PhotocraftApp| show(app, ui.ctx()), app());
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::default());
    let ctx = h.ctx.clone();
    open(h.state_mut(), &ctx).unwrap();
    let d = h.state_mut().camera_raw.as_mut().unwrap();
    d.params.exposure = 0.25;
    d.params.color_lookup.amount = 63.0;
    d.output_options.depth = 8;
    d.output_options.resolution = 225.0;
    let expected = d.params.clone();
    h.run();
    assert!(h.query_by_label(tl!("Create Output Copy")).is_none());
    assert!(h.query_by_label(tl!("Import LUT…")).is_none());
    h.get_by_label(tabs::Tab::ColorSpaces.label()).click();
    h.run();
    assert_eq!(h.state().camera_raw.as_ref().unwrap().active_tab, tabs::Tab::ColorSpaces);
    assert!(h.query_by_label(tl!("Create Output Copy")).is_some());
    assert!(h.query_by_label(tl!("Import LUT…")).is_none());
    h.get_by_label(tabs::Tab::ColorLookup.label()).click();
    h.run();
    assert_eq!(h.state().camera_raw.as_ref().unwrap().active_tab, tabs::Tab::ColorLookup);
    assert!(h.query_by_label(tl!("Import LUT…")).is_some());
    assert!(h.query_by_label(tl!("Create Output Copy")).is_none());
    h.get_by_label(tabs::Tab::Edit.label()).click();
    h.run();
    let d = h.state().camera_raw.as_ref().unwrap();
    assert_eq!(d.active_tab, tabs::Tab::Edit);
    assert_eq!(d.params, expected);
    assert_eq!(d.output_options.depth, 8);
    assert_eq!(d.output_options.resolution, 225.0);
    assert!(d.color_geometry.create.is_none(), "hidden output controls must not keep stale hit rectangles");
    assert!(h.query_by_label(tl!("Create Output Copy")).is_none());
    assert!(h.query_by_label(tl!("Import LUT…")).is_none());
}

#[test]
fn raw_tabs_control_navigation_reports_all_pages_and_invalid_tab_is_atomic() {
    let mut app = app();
    let ctx = egui::Context::default();
    open(&mut app, &ctx).unwrap();
    for tab in ["colorSpaces", "colorLookup", "filmSimulation", "masks", "presets", "edit"] {
        let result = menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"tab":tab}})).unwrap().unwrap();
        assert_eq!(result["tab"], tab);
        assert_eq!(result["tabs"]["buttons"].as_array().unwrap().len(), tabs::Tab::ALL.len());
    }
    let previous = app.camera_raw.as_ref().unwrap().params.clone();
    assert!(menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui":{"tab":"bad","set":{"exposure":1.0}}})).unwrap().is_err());
    assert_eq!(app.camera_raw.as_ref().unwrap().active_tab, tabs::Tab::Edit);
    assert_eq!(app.camera_raw.as_ref().unwrap().params, previous);
}

#[test]
fn raw_tabs_v78_collapsible_sections_paint_full_width_theme_borders() {
    for theme in crate::theme::ThemeKind::ALL {
        let mut h = Harness::builder().with_size(vec2(600.0, 300.0)).build_ui(|ui| {
            section(ui, "Effects", false, |_| {});
            section(ui, "Curve", false, |_| {});
            section(ui, "Detail", false, |_| {});
        });
        crate::theme::apply(&h.ctx, theme);
        h.run();
        let tokens = Tokens::get(&h.ctx);
        let count = h
            .output()
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, egui::epaint::Shape::LineSegment { points, stroke }
                if (points[1].x-points[0].x) > 500.0 && (points[1].y-points[0].y).abs() < 0.1
                    && stroke.width == 1.0 && stroke.color == tokens.field_border)
            })
            .count();
        assert_eq!(count, 3, "each section uses a full-width theme border: {theme:?}");
        assert_ne!(tokens.field_border, tokens.dock, "default theme border distinguishes the dock");
    }
}

#[test]
fn film_tuning_reset_and_compact_catalog_v144() {
    use photocraft_algo::camera_raw::FilmSimulation;
    let label = |key| crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", key);
    for height in [330.0, 720.0] {
        let expected = CameraRaw { film_simulation: FilmSimulation::Acros100, exposure: 0.25, grain_amount: 12.0, ..Default::default() };
        let state = (
            CameraRaw {
                film_simulation_amount: 85.0,
                film_tone_amount: 65.0,
                film_color_amount: 25.0,
                film_fade: 12.0,
                film_warmth: -5.0,
                film_highlight_softness: 44.0,
                ..expected.clone()
            },
            false,
            serde_json::Value::Null,
            film::Catalog::default(),
        );
        let mut h = Harness::builder().with_size(vec2(280.0, height)).with_max_steps(64).build_ui_state(
            |ui, state: &mut (CameraRaw, bool, Value, film::Catalog)| {
                // The harness eagerly paints once before setup_context installs the theme fonts.
                if state.2.is_null() {
                    return;
                }
                let mut g = film::Geometry::default();
                let mut cache = film_thumbnails::Cache::default();
                let source = std::sync::Arc::from([]);
                film::panel(ui, &mut state.0, &mut state.1, &mut state.3, &mut g, &mut cache.frame(&source, 0, 0, None));
                state.2 = g.describe();
            },
            state,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::default());
        h.state_mut().2 = json!({});
        h.run_steps(4);
        if height < 400.0 {
            assert!(h.state().2["sliders"]["filmToneAmount"].is_null());
            h.get_by_label(label("Film adjustments")).click();
            h.run_steps(5);
        }
        let info = &h.state().2;
        assert!(info["sliders"]["filmToneAmount"].is_array());
        assert!(info["search"].is_array());
        assert_eq!(info["groups"].as_array().unwrap().len(), 7);
        assert!(info["options"].as_array().unwrap().iter().any(|row| row["stock"] == "acros100" && row["thumbnail"].is_array()));
        if height > 400.0 {
            assert!(info["sliders"]["filmHighlightSoftness"].is_array());
        }
        h.get_by_label(label("Reset sliders")).click();
        h.run_steps(4);
        assert!(h.state().1);
        assert_eq!(h.state().0, expected);
    }
}

#[test]
fn film_favorites_are_personal_and_do_not_apply_or_dirty_a_stock_v146() {
    let mut h = Harness::builder().with_size(vec2(1400.0, 1000.0)).with_max_steps(96).build_ui_state(|ui, app: &mut PhotocraftApp| show(app, ui.ctx()), app());
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::default());
    let ctx = h.ctx.clone();
    open(h.state_mut(), &ctx).unwrap();
    let d = h.state_mut().camera_raw.as_mut().unwrap();
    d.select_tab(tabs::Tab::FilmSimulation);
    d.params.exposure = 0.25;
    let expected = d.params.clone();
    h.run_steps(8);
    let revision = h.state().session.active().unwrap().revision;
    let stock = h.state().camera_raw.as_ref().unwrap().film_geometry.describe()["options"][1].clone();
    let name = stock["label"].as_str().unwrap();
    let id = stock["stock"].as_str().unwrap();
    let tr = |key| crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", key);
    let add = format!("{} · {name}", tr("Add to Film Favorites"));
    let remove = format!("{} · {name}", tr("Remove from Film Favorites"));
    h.get_by_label(&add).click();
    h.run_steps(5);
    let d = h.state().camera_raw.as_ref().unwrap();
    assert_eq!(d.params, expected);
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    assert_eq!(h.state().session.prefs().dialogs["filter.cameraRaw.favoriteFilms"], json!([id]));
    let saved = h.state().session.prefs_to_json();
    let mut fresh = app();
    fresh.session.load_prefs_json(&saved).unwrap();
    assert_eq!(fresh.session.prefs().dialogs["filter.cameraRaw.favoriteFilms"], json!([id]));
    h.get_by_label(tr("Favorites")).click();
    h.run_steps(5);
    let info = h.state().camera_raw.as_ref().unwrap().film_geometry.describe();
    assert_eq!(info["groups"][0]["open"], true);
    assert_eq!(info["groups"][0]["count"], 1);
    assert_eq!(info["options"][1]["group"], "favorites");
    assert!(info["options"][1]["thumbnail"].is_array());
    assert_eq!(info["options"][1]["favorite"], true);
    assert!(info["options"][0]["star"].is_null());
    h.get_all_by_label(&remove).next().unwrap().click();
    h.run_steps(4);
    let d = h.state().camera_raw.as_ref().unwrap();
    assert_eq!(d.params, expected);
    assert_eq!(d.film_geometry.describe()["groups"][0]["count"], 0);
    assert_eq!(h.state().session.prefs().dialogs["filter.cameraRaw.favoriteFilms"], json!([]));
    assert_eq!(h.state().session.active().unwrap().revision, revision);
}
