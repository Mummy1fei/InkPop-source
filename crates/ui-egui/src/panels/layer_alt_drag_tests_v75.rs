use super::*;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;

fn harness(kind: crate::theme::ThemeKind, gpu: bool) -> Harness<'static, PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"name":"Layer Alt drag","width":64,"height":48,"background":"transparent"})).unwrap();
    for (name, color) in [("A", "#d74430"), ("B", "#3377dd"), ("C", "#44aa66")] {
        app.run("layer.new.layer", json!({"name":name})).unwrap();
        app.run("edit.fill", json!({"color":color})).unwrap();
    }
    app.sync_views();
    let builder = Harness::builder().with_size(vec2(480.0, 760.0)).with_step_dt(1.0 / 60.0).with_max_steps(64);
    let builder = if gpu { builder.wgpu_setup(crate::gpu_canvas::wgpu_setup()) } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| layers(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, kind);
    h.state_mut().run("prefs.set", json!({"path":"interface.theme","value":kind.id()})).unwrap();
    crate::prefs_ui::load(h.state_mut());
    let ctx = h.ctx.clone();
    h.state_mut().set_theme(&ctx, kind);
    h.run_steps(6);
    h
}

fn id(h: &Harness<'_, PhotocraftApp>, name: &str) -> LayerId {
    h.state().session.active().unwrap().doc.walk().iter().find(|(_, _, layer)| layer.name == name).unwrap().2.id
}

fn row(h: &Harness<'_, PhotocraftApp>, layer: LayerId) -> crate::layer_row_ui::RowRects {
    crate::layer_row_ui::recorded(&h.ctx).into_iter().find(|row| row.layer == layer.0).unwrap()
}

fn event(h: &mut Harness<'_, PhotocraftApp>, point: egui::Pos2, pressed: Option<bool>, alt: bool) {
    let modifiers = if alt { Modifiers::ALT } else { Modifiers::NONE };
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(point));
    if let Some(pressed) = pressed {
        h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed, modifiers });
    }
    h.run_steps(1);
}

fn start(h: &mut Harness<'_, PhotocraftApp>, source: LayerId, alt: bool) -> egui::Pos2 {
    let source = row(h, source);
    let from = source.name.unwrap().center();
    event(h, from, None, alt);
    event(h, from, Some(true), alt);
    event(h, from + vec2(10.0, 0.0), None, alt);
    assert!(h.ctx.data(|data| data.get_temp::<u64>(egui::Id::new("layer-drag"))).is_some(), "real row drag armed");
    from
}

fn drop_on(h: &mut Harness<'_, PhotocraftApp>, from: egui::Pos2, target: LayerId, fraction: f32, alt: bool) {
    let target = row(h, target).row;
    let to = pos2(from.x, target.top() + target.height() * fraction);
    for step in 1..=5 {
        event(h, from + (to - from) * (step as f32 / 5.0), None, alt);
    }
    event(h, to, Some(false), alt);
    h.run_steps(3);
}

#[test]
fn layer_alt_drag_v75_real_row_pointer_uses_alt_at_drop_and_preserves_ordinary_reorder() {
    for (press_alt, drop_alt) in [(false, false), (true, true), (false, true), (true, false)] {
        let mut h = harness(crate::theme::ThemeKind::StudioLight, false);
        let a = id(&h, "A");
        let c = id(&h, "C");
        let before = h.state().session.active().unwrap().doc.clone();
        let history = h.state().session.active().unwrap().history.past_len();
        let from = start(&mut h, a, press_alt);
        drop_on(&mut h, from, c, 0.12, drop_alt);
        let state = h.state().session.active().unwrap();
        assert_eq!(state.history.past_len(), history + 1, "one complete drag is one undo");
        assert_eq!(state.doc.layers.len(), before.layers.len() + usize::from(drop_alt));
        if drop_alt {
            assert_eq!(state.doc.layer(a), before.layer(a), "Alt copies must leave the original intact");
            let copy = state.doc.layers.last().unwrap();
            assert_eq!(copy.name, "A copy");
            assert_ne!(copy.id, a);
            assert_eq!(copy.content, before.layer(a).unwrap().content);
            assert_eq!(state.selected_layers(), vec![copy.id]);
        } else {
            assert_eq!(state.doc.layers.last().unwrap().id, a);
            assert!(!state.doc.layers.iter().any(|layer| layer.name.ends_with(" copy")));
        }
        assert!(h.state_mut().session.undo());
        assert_eq!(h.state().session.active().unwrap().doc, before);
    }
}

#[test]
fn layer_top_drag_v132_accepts_the_gap_and_paints_the_top_edge_for_a_selected_block() {
    let mut h = harness(crate::theme::ThemeKind::StudioLight, false);
    let a = id(&h, "A");
    let c = id(&h, "C");
    h.state_mut().run("layer.select", json!({"layer":c.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer":a.0,"mode":"add"})).unwrap();
    h.run_steps(2);
    let state = h.state().session.active().unwrap();
    let before = state.doc.clone();
    let history = state.history.past_len();
    let selected = state.selected_layers();
    let from = start(&mut h, a, false);
    let top = row(&h, c).row;
    let gap = pos2(from.x, top.top() - 4.0);
    event(&mut h, gap, None, false);
    let accent = Tokens::get(&h.ctx).accent;
    assert!(
        h.output().shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::LineSegment { points: [left, right], stroke }
            if stroke.color == accent && stroke.width == 2.0 && (left.y - top.top() - 1.0).abs() < 0.01
                && left.y == right.y && right.x - left.x >= top.width() - 2.0 && shape.clip_rect.contains(*left))
        }),
        "one full-width insert line inside the visible top edge"
    );
    assert_eq!(h.state().session.active().unwrap().doc, before, "holding the pointer previews without editing");
    event(&mut h, gap, Some(false), false);
    let state = h.state().session.active().unwrap();
    let order = state.doc.layers.iter().rev().map(|layer| layer.id).take(2).collect::<Vec<_>>();
    assert_eq!(order, [c, a], "a stationary anchor lets the selected block include the old top row");
    assert_eq!(state.history.past_len(), history + 1);
    assert_eq!(state.selected_layers(), selected);
    assert!(h.state_mut().session.undo());
    assert_eq!(h.state().session.active().unwrap().doc, before);
    assert!(h.state_mut().session.redo());
    let after = h.state().session.active().unwrap().doc.clone();
    h.run_steps(3);
    start(&mut h, a, false);
    event(&mut h, gap, Some(false), false);
    let state = h.state().session.active().unwrap();
    assert_eq!(state.doc, after, "a block already at the top stays put");
    assert_eq!(state.history.past_len(), history + 1, "a no-op brings no extra undo entry");
}

#[test]
fn layer_alt_drag_v75_escape_focus_loss_and_drop_outside_cancel_without_mutation() {
    for cancel in ["escape", "focus", "outside"] {
        let mut h = harness(crate::theme::ThemeKind::ProMedium, false);
        let a = id(&h, "A");
        let c = id(&h, "C");
        let before = h.state().session.active().unwrap().doc.clone();
        let history = h.state().session.active().unwrap().history.past_len();
        let from = start(&mut h, a, true);
        if cancel == "escape" {
            h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT });
            h.run_steps(1);
            drop_on(&mut h, from, c, 0.12, true);
        } else if cancel == "focus" {
            h.event(Event::WindowFocused(false));
            h.run_steps(1);
            assert!(h.ctx.data(|data| data.get_temp::<u64>(egui::Id::new("layer-drag"))).is_none());
            h.event(Event::WindowFocused(true));
            h.run_steps(1);
            drop_on(&mut h, from, c, 0.12, true);
        } else {
            event(&mut h, pos2(800.0, 500.0), Some(false), true);
            h.run_steps(3);
        }
        assert_eq!(h.state().session.active().unwrap().doc, before, "{cancel}");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
        assert!(h.ctx.data(|data| data.get_temp::<u64>(egui::Id::new("layer-drag"))).is_none());
        assert!(crate::layer_transfer::pointer_if_armed(h.state(), &h.ctx).is_none(), "a cancelled panel drag cannot later copy to another document");
    }
}

#[test]
fn layer_alt_drag_v75_real_multi_row_copy_into_folder_preserves_sources_and_order() {
    let mut h = harness(crate::theme::ThemeKind::Classic, false);
    let a = id(&h, "A");
    let b = id(&h, "B");
    h.state_mut().run("layer.select", json!({"layer":a.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer":b.0,"mode":"add"})).unwrap();
    let folder = LayerId(h.state_mut().run("layer.new.group", json!({"name":"Target folder","empty":true})).unwrap()["layer"].as_u64().unwrap());
    h.state_mut().run("layer.select", json!({"layer":a.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer":b.0,"mode":"add"})).unwrap();
    h.run_steps(3);
    let before = h.state().session.active().unwrap().doc.clone();
    let from = start(&mut h, a, true);
    drop_on(&mut h, from, folder, 0.5, true);
    let state = h.state().session.active().unwrap();
    for source in [a, b] {
        assert_eq!(state.doc.layer(source), before.layer(source));
    }
    let children = state.doc.layer(folder).unwrap().children().unwrap();
    assert_eq!(children.iter().map(|layer| layer.name.as_str()).collect::<Vec<_>>(), ["A copy", "B copy"]);
    assert_eq!(state.selected_layers(), children.iter().map(|layer| layer.id).collect::<Vec<_>>());
    assert!(h.state_mut().session.undo());
    assert_eq!(h.state().session.active().unwrap().doc, before);
}

#[test]
#[ignore = "writes five themes of actual Alt row dragging and copied Layers panel"]
fn layer_alt_drag_gpu_visual_v75() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/v75/layer-alt-drag-gpu");
    assert!(!out.exists(), "preserve earlier visual candidates");
    std::fs::create_dir_all(&out).unwrap();
    let mut manifest = Vec::new();
    for kind in crate::theme::ThemeKind::ALL {
        let mut h = harness(kind, true);
        let a = id(&h, "A");
        let c = id(&h, "C");
        let from = start(&mut h, a, true);
        let target = row(&h, c).row;
        let to = pos2(from.x, target.top() + target.height() * 0.12);
        event(&mut h, to, None, true);
        h.run_steps(2);
        for phase in ["drag", "copied"] {
            if phase == "copied" {
                event(&mut h, to, Some(false), true);
                h.run_steps(3);
            }
            assert_eq!(h.state().ui.theme, kind);
            assert_eq!(Tokens::get(&h.ctx).kind, kind);
            assert_eq!(h.state().session.prefs_value()["interface"]["theme"], json!(kind.id()));
            let file = format!("{}-{phase}.png", kind.id());
            h.render().unwrap().save(out.join(&file)).unwrap();
            manifest.push(json!({"file":file,"phase":phase,"requestedTheme":kind.id(),"actualTheme":h.state().ui.theme.id(),"tokenTheme":Tokens::get(&h.ctx).kind.id(),"preferenceTheme":h.state().session.prefs_value()["interface"]["theme"]}));
        }
    }
    std::fs::write(out.join("theme-manifest.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
}

fn begin_mask_copy(h: &mut Harness<'_, PhotocraftApp>, source: LayerId, to: egui::Pos2) {
    let from = crate::mask_thumbs_ui::recorded(&h.ctx, source.0).unwrap().0[0].1.center();
    event(h, from, None, true);
    event(h, from, Some(true), true);
    // Jump all the way to the destination before the drag threshold is crossed.
    event(h, to, None, true);
    assert!(h.ctx.data(|data| data.get_temp::<u64>(egui::Id::new("layer-drag"))).is_none());
    assert!(crate::layer_transfer::pointer_if_armed(h.state(), &h.ctx).is_none());
}

#[test]
fn mask_alt_drag_v142_copies_only_the_pixel_mask_in_one_history_step() {
    for target_thumb in [false, true] {
        let mut h = harness(crate::theme::ThemeKind::StudioLight, false);
        let (a, b, c) = (id(&h, "A"), id(&h, "B"), id(&h, "C"));
        let (source, target) = if target_thumb { (a, b) } else { (b, a) };
        h.state_mut().run("layer.layerMask.hideAll", json!({"layer":source.0})).unwrap();
        h.state_mut().run("layer.layerMask.enabled", json!({"layer":source.0,"enabled":false})).unwrap();
        h.state_mut().run("layer.select", json!({"layer":c.0})).unwrap();
        h.run_steps(3);
        let state = h.state().session.active().unwrap();
        let before = state.doc.clone();
        let history = state.history.past_len();
        let row = row(&h, target);
        let to = if target_thumb { row.thumbnail.center() } else { row.name.unwrap().center() };
        begin_mask_copy(&mut h, source, to);
        event(&mut h, to, Some(false), true);
        h.run_steps(2);
        let state = h.state().session.active().unwrap();
        let mut expected = (*before).clone();
        expected.layer_mut(target).unwrap().mask = before.layer(source).unwrap().mask.clone();
        assert_eq!(*state.doc, expected);
        assert_eq!(state.active_layer, Some(target));
        assert!(h.state().ui.mask_target && !h.state().ui.vector_mask_target);
        assert_eq!(state.history.past_len(), history + 1);
        assert!(h.state_mut().session.undo());
        assert_eq!(h.state().session.active().unwrap().doc, before);
        assert!(h.state_mut().session.redo());
        assert_eq!(*h.state().session.active().unwrap().doc, expected);
    }
}

#[test]
fn mask_alt_drag_v142_cancel_and_occupied_drop_never_reorder_or_replace() {
    let mut h = harness(crate::theme::ThemeKind::ProMedium, false);
    let (a, b, c) = (id(&h, "A"), id(&h, "B"), id(&h, "C"));
    h.state_mut().run("layer.layerMask.hideAll", json!({"layer":a.0})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({"layer":b.0})).unwrap();
    h.run_steps(3);
    let state = h.state().session.active().unwrap();
    let before = state.doc.clone();
    let history = state.history.past_len();
    for case in ["self", "occupied", "outside", "escape", "focus"] {
        let to = match case {
            "self" => row(&h, a).name.unwrap().center(),
            "occupied" => row(&h, b).row.center(),
            "outside" => pos2(800.0, 500.0),
            _ => row(&h, c).row.center(),
        };
        begin_mask_copy(&mut h, a, to);
        if case == "escape" {
            h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT });
            h.run_steps(1);
        } else if case == "focus" {
            h.event(Event::WindowFocused(false));
            h.run_steps(1);
            h.event(Event::WindowFocused(true));
        }
        event(&mut h, to, Some(false), true);
        h.run_steps(2);
        let state = h.state().session.active().unwrap();
        assert_eq!(state.doc, before, "{case}");
        assert_eq!(state.history.past_len(), history, "{case}");
    }
}

fn smart_drag_scene_v148() -> (Harness<'static, PhotocraftApp>, LayerId, LayerId, LayerId) {
    let mut h = harness(crate::theme::ThemeKind::StudioLight, false);
    let raster = id(&h, "C");
    let mut converted = Vec::new();
    for (name, radii) in [("A", &[0.3, 0.7][..]), ("B", &[1.1][..])] {
        let layer = id(&h, name);
        h.state_mut().run("layer.select", json!({"layer":layer.0})).unwrap();
        h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        converted.push(h.state().session.active().unwrap().active_layer.unwrap());
        for radius in radii {
            h.state_mut().run("filter.blur.gaussianBlur", json!({"radius":radius})).unwrap();
        }
    }
    h.state_mut().run("layer.select", json!({"layer":raster.0})).unwrap();
    h.run_steps(6);
    (h, converted[0], converted[1], raster)
}

fn filter_origin(h: &Harness<'_, PhotocraftApp>, source: LayerId, index: Option<usize>) -> egui::Pos2 {
    h.state().ui.smart_filters.rows.iter().find(|r| r.layer == source.0 && r.index == index).unwrap().name.unwrap().center()
}

#[test]
fn smart_filter_alt_drag_v148_appends_single_or_stack_and_undoes_once() {
    for index in [Some(0), Some(1), None] {
        let (mut h, source, target, raster) = smart_drag_scene_v148();
        let before = h.state().session.active().unwrap().doc.clone();
        let history = h.state().session.active().unwrap().history.past_len();
        let from = filter_origin(&h, source, index);
        let to = row(&h, target).thumbnail.center();
        event(&mut h, from, None, true);
        event(&mut h, from, Some(true), true);
        event(&mut h, to, None, true);
        assert!(crate::layer_transfer::pointer_if_armed(h.state(), &h.ctx).is_none());
        event(&mut h, to, Some(false), true);
        h.run_steps(3);
        let state = h.state().session.active().unwrap();
        assert_eq!(state.history.past_len(), history + 1, "filter {index:?}");
        assert_eq!(state.doc.layer(source), before.layer(source));
        assert_eq!(state.doc.layers.len(), before.layers.len());
        assert_eq!(state.active_layer, Some(raster));
        let filters = |l: &photocraft_doc::Layer| {
            let photocraft_doc::LayerContent::Smart(s) = &l.content else { panic!("expected smart object") };
            s.smart_filters.clone()
        };
        let src = filters(before.layer(source).unwrap());
        let mut expected = filters(before.layer(target).unwrap());
        if let Some(i) = index {
            expected.push(src[i].clone());
        } else {
            expected.extend(src);
        }
        assert_eq!(filters(state.doc.layer(target).unwrap()), expected);
        assert!(h.state_mut().session.undo());
        assert_eq!(h.state().session.active().unwrap().doc, before);
    }
}

#[test]
fn smart_filter_alt_drag_v148_cancel_invalid_target_and_plain_gestures_do_nothing() {
    let (mut h, source, target, raster) = smart_drag_scene_v148();
    for case in ["plain", "self", "raster", "outside", "escape", "focus", "click", "locked"] {
        if case == "locked" {
            h.state_mut().run("layer.setProps", json!({"layer":target.0,"locks":{"all":true}})).unwrap();
            h.run_steps(2);
        }
        let state = h.state().session.active().unwrap();
        let before = state.doc.clone();
        let history = state.history.past_len();
        let from = filter_origin(&h, source, Some(0));
        let to = match case {
            "self" => row(&h, source).row.center(),
            "raster" => row(&h, raster).row.center(),
            "outside" => pos2(800.0, 500.0),
            "click" => from,
            _ => row(&h, target).row.center(),
        };
        let alt = case != "plain";
        event(&mut h, from, None, alt);
        event(&mut h, from, Some(true), alt);
        event(&mut h, to, None, alt);
        if case == "escape" {
            h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT });
            h.run_steps(1);
        } else if case == "focus" {
            h.event(Event::WindowFocused(false));
            h.run_steps(1);
            h.event(Event::WindowFocused(true));
        }
        event(&mut h, to, Some(false), alt);
        h.run_steps(3);
        let state = h.state().session.active().unwrap();
        assert_eq!(state.doc, before, "{case}");
        assert_eq!(state.history.past_len(), history, "{case}");
    }
}
