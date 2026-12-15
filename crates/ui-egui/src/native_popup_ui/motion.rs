//! Time-based, paint-only transitions for application-owned menu windows.
use std::sync::Arc;

use egui::{Color32, Context, Id, Ui, ViewportBuilder, ViewportCommand, ViewportId, epaint::ClippedShape};

const APPEAR_SECONDS: f64 = 0.16;
const RETIRE_SECONDS: f64 = 0.11;

// An immediate viewport draws through its parent. Redraw the parent only while a
// transition is running so the normal vsync-driven renderer can present each step.
fn progress(ctx: &Context, started: f64, duration: f64) -> f32 {
    progress_at(ctx.input(|input| input.time), started, duration)
}

fn progress_at(now: f64, started: f64, duration: f64) -> f32 {
    ((now - started) / duration).clamp(0.0, 1.0) as f32
}

#[derive(Clone)]
struct PaintedMenu {
    shown_at: f64,
    root_pass: u64,
    shapes: Arc<Vec<ClippedShape>>,
}

#[derive(Clone)]
struct RetiringMenu {
    closed_at: f64,
    last_paint_pass: u64,
    opacity: f32,
    shapes: Arc<Vec<ClippedShape>>,
}

fn painted_id(viewport: ViewportId) -> Id {
    Id::new(("photocraft-menu-paint", viewport))
}

fn retiring_id() -> Id {
    Id::new("photocraft-retiring-menus")
}

type RetiringMenus = Vec<(ViewportId, RetiringMenu)>;

/// Paint with the new menu's live hit targets and focus from its first frame.
/// Visual interpolation happens after layout at the final anchored geometry.
pub(crate) fn draw<R>(ui: &mut Ui, appeared: bool, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let viewport = ctx.viewport_id();
    if viewport == ViewportId::ROOT {
        // Embedded popup tests can run this callback directly in the root layer.
        return contents(ui);
    }
    let now = ctx.input(|input| input.time);
    let key = painted_id(viewport);
    let root_pass = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
    // A different title/cascade reuses the same visible window. Let an in-flight
    // fade finish instead of flashing back to first-open opacity on every hover.
    // For a settled window replay just the final half (80 ms, 93.5% to full).
    let shown_at = match ctx.data(|data| data.get_temp::<PaintedMenu>(key)) {
        Some(menu) if appeared && now - menu.shown_at >= APPEAR_SECONDS => now - APPEAR_SECONDS * 0.5,
        Some(menu) => menu.shown_at,
        None => now,
    };
    if appeared {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<RetiringMenus>(retiring_id()).retain(|(id, _)| *id != viewport));
        ui.ctx().send_viewport_cmd(ViewportCommand::MousePassthrough(false));
    }
    let layer = ui.layer_id();
    let start = ctx.graphics(|graphics| graphics.get(layer).map_or(0, |list| list.all_entries().len()));
    let result = contents(ui);
    let animation = progress_at(now, shown_at, APPEAR_SECONDS);
    let shapes = ctx.graphics(|graphics| graphics.get(layer).map_or_else(Vec::new, |list| list.all_entries().skip(start).cloned().collect()));
    if !shapes.is_empty() {
        ctx.data_mut(|data| data.insert_temp(key, PaintedMenu { shown_at, root_pass, shapes: Arc::new(shapes) }));
    }
    if animation < 1.0 {
        // The practical click position remains stationary and legible from the first frame.
        let opacity = opening_opacity(animation);
        ctx.graphics_mut(|graphics| {
            if let Some(list) = graphics.get_mut(layer) {
                let count = list.all_entries().len();
                for offset in start..count {
                    list.mutate_shape(egui::layers::ShapeIdx(offset), |clipped| {
                        egui::epaint::shape_transform::adjust_colors(&mut clipped.shape, move |color| {
                            if *color != Color32::PLACEHOLDER {
                                *color = color.gamma_multiply(opacity);
                            }
                        });
                    });
                }
            }
        });
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    result
}

fn opening_opacity(animation: f32) -> f32 {
    0.74 + 0.26 * egui::emath::easing::quadratic_out(animation)
}

fn paint(ui: &Ui, shapes: &[ClippedShape], opacity: f32) {
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    for shape in shapes {
        if !matches!(shape.shape, egui::Shape::Callback(_)) {
            painter.with_clip_rect(shape.clip_rect).add(shape.shape.clone());
        }
    }
}

pub(crate) fn paint_last(ui: &Ui) {
    let key = painted_id(ui.ctx().viewport_id());
    let pass = ui.ctx().cumulative_pass_nr_for(ViewportId::ROOT);
    if let Some(menu) = ui.ctx().data_mut(|data| {
        let mut menu = data.get_temp::<PaintedMenu>(key)?;
        menu.root_pass = pass;
        data.insert_temp(key, menu.clone());
        Some(menu)
    }) {
        paint(ui, &menu.shapes, opening_opacity(progress(ui.ctx(), menu.shown_at, APPEAR_SECONDS)));
    }
}

pub(super) fn is_retiring(ctx: &Context, viewport: ViewportId) -> bool {
    ctx.data(|data| data.get_temp::<RetiringMenus>(retiring_id())).is_some_and(|menus| menus.iter().any(|(id, _)| *id == viewport))
}

/// Remove the active widget before this call. Any retained picture has no hit
/// targets, and Windows sends pointer events through its HWND to the owner.
pub(crate) fn retire(ctx: &Context, viewport: ViewportId) {
    let painted = ctx.data_mut(|data| {
        let painted = data.get_temp::<PaintedMenu>(painted_id(viewport));
        data.remove::<PaintedMenu>(painted_id(viewport));
        painted
    });
    let app_active = ctx.data(|data| data.get_temp::<bool>(Id::new("photocraft-native-app-active"))) != Some(false);
    let has_window = ctx.input(|input| input.raw.viewports.contains_key(&viewport));
    if cfg!(windows)
        && !ctx.embed_viewports()
        && app_active
        && has_window
        && let Some(painted) = painted
    {
        let closed_at = ctx.input(|input| input.time);
        let opacity = opening_opacity(progress_at(closed_at, painted.shown_at, APPEAR_SECONDS));
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<RetiringMenus>(retiring_id())
                .push((viewport, RetiringMenu { closed_at, last_paint_pass: painted.root_pass, opacity, shapes: painted.shapes }));
        });
        ctx.send_viewport_cmd_to(viewport, ViewportCommand::MousePassthrough(true));
        ctx.request_repaint_of(ViewportId::ROOT);
    } else {
        ctx.send_viewport_cmd_to(viewport, ViewportCommand::Visible(false));
    }
}

/// Present the last menu picture without executing any prior widget callbacks.
pub(super) fn show_exits(ctx: &Context) {
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    let menus = ctx.data(|data| data.get_temp::<RetiringMenus>(retiring_id())).unwrap_or_default();
    let inactive = ctx.data(|data| data.get_temp::<bool>(Id::new("photocraft-native-app-active"))) == Some(false);
    let mut remaining = RetiringMenus::new();
    let root_pass = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
    for (viewport, menu) in menus {
        let animation = progress(ctx, menu.closed_at, RETIRE_SECONDS);
        if inactive || animation >= 1.0 {
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Visible(false));
            continue;
        }
        // A click/shortcut may have just painted this HWND in the current root
        // pass. Its picture is already present; avoid a second synchronous submit.
        if menu.last_paint_pass == root_pass {
            remaining.push((viewport, menu));
            continue;
        }
        let opacity = menu.opacity * (1.0 - egui::emath::easing::quadratic_in(animation));
        ctx.show_viewport_immediate(viewport, ViewportBuilder::default(), |ui, _| paint(ui, &menu.shapes, opacity));
        remaining.push((viewport, menu));
    }
    if !remaining.is_empty() {
        ctx.request_repaint();
    }
    ctx.data_mut(|data| data.insert_temp(retiring_id(), remaining));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: Color32 = Color32::from_rgb(17, 107, 219);

    fn marker_alpha(output: &egui::FullOutput) -> Option<u8> {
        output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if rect.rect.size() == egui::vec2(49.0, 37.0) && rect.fill.b() > 1 => Some(rect.fill.a()),
            _ => None,
        })
    }

    fn marker(ui: &mut Ui) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(49.0, 37.0), egui::Sense::click());
        ui.painter().rect_filled(rect, 0.0, MARKER);
        response
    }

    #[test]
    fn menu_motion_uses_elapsed_time_and_yields_frames_at_each_refresh_rate() {
        for (hz, enter, exit) in [(60.0, 10, 7), (120.0, 20, 14), (144.0, 24, 16)] {
            for (duration, expected) in [(APPEAR_SECONDS, enter), (RETIRE_SECONDS, exit)] {
                let samples: Vec<_> = (0..60).map(|n| progress_at(n as f64 / hz, 0.0, duration)).take_while(|&p| p < 1.0).collect();
                assert_eq!(samples.len(), expected, "{hz} Hz");
                assert!(samples.windows(2).all(|p| p[0] < p[1]));
                assert_eq!(progress_at(3.0, 1.0, duration), 1.0);
            }
            println!("{hz} Hz: {enter} opening and {exit} closing sample times before settling");
        }
    }

    #[test]
    fn native_transition_changes_paint_at_multiple_times_with_stationary_hit_targets() {
        let ctx = Context::default();
        let viewport = ViewportId::from_hash_of("native-transition-test");
        let mut hit = egui::Rect::NOTHING;
        let mut frame = |time, appeared, events| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 220.0));
            let mut raw = egui::RawInput { viewport_id: viewport, screen_rect: Some(rect), focused: true, time: Some(time), events, ..Default::default() };
            let info = raw.viewports.entry(viewport).or_default();
            info.parent = Some(ViewportId::ROOT);
            info.focused = Some(true);
            info.inner_rect = Some(rect);
            let mut response = None;
            let mut output = ctx.run_ui(raw, |ui| {
                let drawn = draw(ui, appeared, marker);
                response = Some((drawn.rect, drawn.clicked()));
            });
            output.textures_delta.clear();
            let (rect, clicked) = response.expect("menu is laid out");
            if hit.is_positive() {
                assert_eq!(hit, rect);
            } else {
                hit = rect;
            }
            (rect, clicked, marker_alpha(&output).expect("menu marker is painted"))
        };
        let (rect, _, first) = frame(0.0, true, vec![]);
        let at = rect.center();
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let (_, _, second) = frame(0.02, false, vec![egui::Event::PointerMoved(at)]);
        frame(0.03, false, vec![click(true)]);
        let (_, clicked, third) = frame(0.04, false, vec![click(false)]);
        assert!(clicked, "menu can accept a click while appearing");
        let (_, _, final_alpha) = frame(0.16, false, vec![]);
        assert!(first < second && second < third && third < final_alpha);
        assert_eq!(final_alpha, 255);
        let (_, _, switched) = frame(0.18, true, vec![]);
        assert!(switched > first && switched < final_alpha);
        let (_, _, next) = frame(0.20, true, vec![]);
        assert!(next > switched, "rapid menu switches must not restart the fade");
        assert_eq!(frame(0.27, false, vec![]).2, final_alpha);
        println!("Native menu marker alpha at 0, 20, 40, 160 ms: {first}, {second}, {third}, {final_alpha}; switching: {switched}, {next}");
    }

    #[test]
    fn embedded_transition_retires_only_paint_and_reopening_cancels_it() {
        let ctx = Context::default();
        let frame = |time, open| {
            let mut open = open;
            let mut was_drawn = false;
            let mut output = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
                egui::Popup::new(Id::new("embedded-transition-test"), ctx.clone(), egui::pos2(50.0, 50.0), ui.layer_id())
                    .kind(egui::PopupKind::Menu)
                    .open_bool(&mut open)
                    .show(|ui| {
                        was_drawn = true;
                        marker(ui)
                    });
            });
            output.textures_delta.clear();
            (was_drawn, marker_alpha(&output), output.viewport_output[&ViewportId::ROOT].repaint_delay)
        };
        frame(0.0, true); // invisible sizing pass
        let first = frame(0.02, true).1.expect("menu appears");
        let second = frame(0.07, true).1.expect("menu remains visible");
        let full = frame(0.20, true).1.expect("menu reached its full opacity");
        assert!(first < second && second < full);
        assert_eq!(full, 255);
        frame(0.205, true); // drain the last outstanding repaint
        assert_eq!(frame(0.21, true).2, std::time::Duration::MAX);
        let (closed, ghost, _) = frame(0.22, false);
        assert!(!closed, "closing must stop the widget callback immediately");
        let partial = frame(0.25, false).1.expect("paint-only menu exit");
        let ghost = ghost.expect("exit starts from the prior picture");
        assert!(partial < ghost);
        let (closed, paint, _) = frame(0.34, false);
        assert!(!closed && paint.is_none());
        frame(0.345, false);
        assert_eq!(frame(0.35, false).2, std::time::Duration::MAX);
        frame(0.36, true); // next sizing pass
        assert!(frame(0.38, true).1.is_some());
        frame(0.40, false);
        frame(0.42, true); // reopen before the previous exit ends
        let (active, paint, _) = frame(0.44, true);
        assert!(active && paint.is_some());
        println!("Embedded menu marker alpha: {first}, {second}, {full} entering; {ghost}, {partial}, absent on exit");
    }

    #[cfg(windows)]
    #[test]
    fn native_retiring_picture_is_click_through_and_same_host_reopens_immediately() {
        std::thread::spawn(|| {
            use std::{
                cell::{Cell, RefCell},
                rc::Rc,
            };

            let ctx = Context::default();
            ctx.set_embed_viewports(false);
            let viewport = ViewportId::from_hash_of("native-menu-reopening-test");
            let time = Rc::new(Cell::new(0.0));
            let draw_count = Cell::new(0);
            let presents = Rc::new(RefCell::new(Vec::new()));
            let renderer_time = time.clone();
            let renderer_presents = presents.clone();
            Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                let mut raw = egui::RawInput { viewport_id: viewport.ids.this, time: Some(renderer_time.get()), ..Default::default() };
                raw.viewports.entry(viewport.ids.this).or_default().parent = Some(ViewportId::ROOT);
                let mut output = ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui));
                output.textures_delta.clear();
                renderer_presents.borrow_mut().push(marker_alpha(&output));
            });
            let step = |at, activate, dismiss| {
                time.set(at);
                let mut raw = egui::RawInput { time: Some(at), ..Default::default() };
                raw.viewports.entry(viewport).or_default().parent = Some(ViewportId::ROOT);
                let mut output = ctx.run_ui(raw, |ui| {
                    if let Some(appeared) = activate {
                        ui.ctx().show_viewport_immediate(viewport, ViewportBuilder::default(), |ui, _| {
                            draw(ui, appeared, |ui| {
                                draw_count.set(draw_count.get() + 1);
                                marker(ui);
                            });
                        });
                    }
                    if dismiss {
                        retire(ui.ctx(), viewport);
                    }
                    show_exits(ui.ctx());
                });
                output.textures_delta.clear();
                output
            };
            let opening = step(0.0, Some(true), false);
            assert_eq!(opening.viewport_output[&ViewportId::ROOT].repaint_delay, std::time::Duration::ZERO);
            let closed = step(0.06, None, true);
            assert!(is_retiring(&ctx, viewport));
            assert_eq!(draw_count.get(), 1, "exit has no live controls");
            assert!(closed.viewport_output[&viewport].commands.contains(&ViewportCommand::MousePassthrough(true)));
            let _ = step(0.09, None, false);
            let fading = presents.borrow().last().copied().flatten().expect("retiring menu is still painted");
            assert!(fading < presents.borrow()[1].expect("first retiring paint"));
            let opened = step(0.10, Some(true), false);
            assert!(!is_retiring(&ctx, viewport));
            assert_eq!(draw_count.get(), 2);
            assert!(opened.viewport_output[&viewport].commands.contains(&ViewportCommand::MousePassthrough(false)));
            assert_eq!(presents.borrow().len(), 4, "reopen replaces the old exit picture in the same viewport");
            let _ = step(0.28, Some(false), false);
            let _ = step(0.30, Some(false), false);
            let settled = step(0.32, Some(false), false);
            assert_eq!(settled.viewport_output[&ViewportId::ROOT].repaint_delay, std::time::Duration::MAX);
            let count = presents.borrow().len();
            let _ = step(0.35, Some(false), true);
            assert_eq!(presents.borrow().len(), count + 1, "closing inside the callback must not submit the same viewport twice");
            let _ = step(0.38, None, false);
            assert_eq!(presents.borrow().len(), count + 2, "fade continues on the following frame");
            assert!(presents.borrow()[count + 1] < presents.borrow()[count]);
        })
        .join()
        .expect("native lifecycle harness");
    }
}
