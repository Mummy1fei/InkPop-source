//! View extras: rulers (⌘R), grid (⌘'), guides (⌘;). Guides are dragged out of the rulers and
//! moved with the Move tool (drag one off the canvas to delete it), all through undoable engine
//! commands (`view.newGuide` / `view.moveGuide` / `view.deleteGuide`).

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use photocraft_doc::Document;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::ViewXform;
use crate::theme::Tokens;

pub const RULER: f32 = 16.0;

/// A `#rrggbb` preference colour.
fn pref_color(s: &str, fallback: Color32) -> Color32 {
    photocraft_engine::prefs::parse_hex(s).map_or(fallback, |c| Color32::from_rgb(c[0], c[1], c[2]))
}

/// Draw a line in a Guides/Grid preference style (lines, dashed lines, dots).
fn styled_line(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, style: photocraft_engine::prefs::LineStyle) {
    use photocraft_engine::prefs::LineStyle;
    match style {
        LineStyle::Lines => {
            painter.line_segment([a, b], stroke);
        }
        LineStyle::Dashed => {
            painter.extend(egui::Shape::dashed_line(&[a, b], stroke, 4.0, 3.0));
        }
        LineStyle::Dots => {
            painter.extend(egui::Shape::dotted_line(&[a, b], stroke.color, 3.0, 0.6));
        }
    }
}

/// Ruler step in units so labelled ticks are at least `min` units apart: …0.1, 0.25, 0.5, 1, 2, 5,
/// 10… (whole steps only for pixels).
fn nice_step(min: f64, whole: bool) -> f64 {
    let mut step = if whole { 1.0 } else { 0.001 };
    loop {
        for m in [1.0, 2.0, 2.5, 5.0] {
            if (m != 2.5 || !whole) && step * m >= min {
                return step * m;
            }
        }
        step *= 10.0;
    }
}

/// A guide being dragged: from a ruler (new) or an existing one (index).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuideDrag {
    pub vertical: bool,
    pub index: Option<usize>,
    pub pos: f64,
}

/// Canvas area left after the rulers.
pub fn content_rect(app: &PhotocraftApp, rect: Rect) -> Rect {
    if app.ui.extras.rulers { Rect::from_min_max(rect.min + vec2(RULER, RULER), rect.max) } else { rect }
}

/// Tick step (document px) so major ticks are at least ~60 screen px apart: 1, 2, 5, 10, 20, 50…
#[cfg(test)]
fn tick_step(zoom: f32) -> f64 {
    nice_step(60.0 / zoom.max(1e-4) as f64, true)
}

/// View › Show › Grid, from Preferences › Guides, Grid & Slices (spacing, subdivisions, colour,
/// style). Photoshop's default is a gridline every inch with 4 subdivisions.
pub fn draw_grid(app: &PhotocraftApp, painter: &egui::Painter, xf: &ViewXform, doc: &Document) {
    let g = &app.session.prefs().guides_grid_and_slices;
    let ppi = app.session.prefs().units_and_rulers.point_size.per_inch();
    let major = g.major_px(doc.resolution_dpi.max(1.0) as f64, doc.size.width as f64, ppi);
    let minor = major / g.subdivisions.max(1) as f64;
    let base = pref_color(&g.grid_color, Color32::from_gray(140));
    let (w, h) = (doc.size.width as f64, doc.size.height as f64);
    for (step, alpha) in [(minor, 0.45f32), (major, 1.0)] {
        if step * (xf.zoom as f64) < 6.0 || (alpha < 1.0 && g.subdivisions <= 1) {
            continue;
        }
        let st = Stroke::new(1.0, base.gamma_multiply(alpha));
        let mut x = step;
        while x < w {
            styled_line(painter, xf.to_screen(x as f32, 0.0), xf.to_screen(x as f32, h as f32), st, g.grid_style);
            x += step;
        }
        let mut y = step;
        while y < h {
            styled_line(painter, xf.to_screen(0.0, y as f32), xf.to_screen(w as f32, y as f32), st, g.grid_style);
            y += step;
        }
    }
}

pub fn draw_guides(app: &PhotocraftApp, painter: &egui::Painter, xf: &ViewXform, doc: &Document) {
    let drag = app.guide_drag;
    let g = &app.session.prefs().guides_grid_and_slices;
    let (guide, style) = (pref_color(&g.guide_color, Color32::from_rgb(74, 255, 255)), g.guide_style);
    let line = |vertical: bool, pos: f64, color: Color32| {
        let [a, b] = guide_segment(xf, vertical, pos);
        styled_line(painter, a, b, Stroke::new(1.0, color), style);
    };
    if app.ui.extras.guides {
        for (vertical, list) in [(true, &doc.guides.vertical), (false, &doc.guides.horizontal)] {
            for (i, p) in list.iter().enumerate() {
                if drag.is_some_and(|d| d.vertical == vertical && d.index == Some(i)) {
                    continue;
                }
                line(vertical, *p as f64, guide);
            }
        }
    }
    if let Some(d) = drag {
        line(d.vertical, d.pos, guide);
    }
}

/// Extend a document-axis guide across the visible document bounds, then rotate both endpoints.
/// The painter clips the resulting segment to the viewport, including diagonal guides.
fn guide_segment(xf: &ViewXform, vertical: bool, position: f64) -> [Pos2; 2] {
    let (min, max) = xf.visible_bounds();
    if vertical {
        [xf.to_screen(position as f32, min[1] as f32), xf.to_screen(position as f32, max[1] as f32)]
    } else {
        [xf.to_screen(min[0] as f32, position as f32), xf.to_screen(max[0] as f32, position as f32)]
    }
}

/// Existing guide under a document point (within 4 screen px).
pub fn guide_at(app: &PhotocraftApp, x: f64, y: f64) -> Option<(bool, usize)> {
    if !app.ui.extras.guides || app.ui.extras.lock_guides {
        return None;
    }
    let doc = &app.session.active()?.doc;
    let tol = 4.0 / app.current_zoom().max(0.01) as f64;
    for (i, g) in doc.guides.vertical.iter().enumerate() {
        if (*g as f64 - x).abs() <= tol {
            return Some((true, i));
        }
    }
    for (i, g) in doc.guides.horizontal.iter().enumerate() {
        if (*g as f64 - y).abs() <= tol {
            return Some((false, i));
        }
    }
    None
}

/// Finish a guide drag: create, move, or delete (dropped outside the canvas).
pub fn finish_drag(app: &mut PhotocraftApp, d: GuideDrag) {
    let Some(size) = app.session.active().map(|s| s.doc.size) else { return };
    let extent = if d.vertical { size.width } else { size.height } as f64;
    let orientation = if d.vertical { "vertical" } else { "horizontal" };
    let inside = d.pos >= 0.0 && d.pos <= extent;
    let pos = (d.pos * 1000.0).round() / 1000.0;
    let result = match (d.index, inside) {
        (None, true) => app.run("view.newGuide", json!({"orientation": orientation, "position": pos})),
        (Some(i), true) => app.run("view.moveGuide", json!({"orientation": orientation, "index": i, "position": pos})),
        (Some(i), false) => app.run("view.deleteGuide", json!({"orientation": orientation, "index": i})),
        (None, false) => Ok(serde_json::Value::Null),
    };
    if d.index.is_none() && inside && result.is_ok() {
        app.ui.extras.guides = true;
        crate::prefs_ui::remember_view_settings(app);
    }
}

/// Rulers along the top and left of `full` (the canvas rect before `content_rect`), with the
/// pointer position marked; dragging out of a ruler creates a guide.
pub fn draw_rulers(app: &mut PhotocraftApp, ui: &mut egui::Ui, full: Rect, xf: &ViewXform) {
    let t = Tokens::get(ui.ctx());
    let top = Rect::from_min_max(pos2(full.left() + RULER, full.top()), pos2(full.right(), full.top() + RULER));
    let left = Rect::from_min_max(pos2(full.left(), full.top() + RULER), pos2(full.left() + RULER, full.bottom()));
    let corner = Rect::from_min_size(full.min, vec2(RULER, RULER));
    let p = ui.painter_at(full);
    let bg = t.chrome;
    for r in [top, left, corner] {
        p.rect_filled(r, 0.0, bg);
    }
    p.line_segment([top.left_bottom(), top.right_bottom()], Stroke::new(1.0, t.separator));
    p.line_segment([left.right_top(), left.right_bottom()], Stroke::new(1.0, t.separator));
    let font = egui::FontId::proportional(9.0);
    let tick = Stroke::new(1.0, t.text_faint);
    // Preferences › Units & Rulers: labels in the ruler unit (percent of the document's side).
    let ur = &app.session.prefs().units_and_rulers;
    let (unit, ppi) = (ur.rulers, ur.point_size.per_inch());
    let (dpi, size) =
        app.session.active().map_or((72.0, [1.0, 1.0]), |d| (d.doc.resolution_dpi.max(1.0) as f64, [d.doc.size.width as f64, d.doc.size.height as f64]));
    let whole = unit == photocraft_engine::prefs::Unit::Pixels;
    let label = |v: f64, step: f64| -> String { if step >= 1.0 || whole { format!("{}", v.round() as i64) } else { crate::widgets::fmt_num2(v) } };
    for (vertical, extent) in [(false, size[0]), (true, size[1])] {
        let ruler = if vertical { left } else { top };
        let p = ui.painter_at(ruler);
        let px_per_unit = unit.to_px(1.0, dpi, extent, ppi).max(1e-9);
        // Label the document coordinate where a tick meets the canvas. Under rotation the
        // other document coordinate varies along the ruler, so to_screen(px, 0) is incorrect.
        let Some((d0, d1, s0, s1)) = ruler_axis(xf, ruler, vertical) else { continue };
        let px_per_point = ((d1 - d0) / (s1 - s0) as f64).abs();
        let step = nice_step(60.0 * px_per_point / px_per_unit, whole);
        let (u0, u1) = (d0.min(d1) / px_per_unit, d0.max(d1) / px_per_unit);
        let mut v = (u0 / step).floor() * step;
        while v <= u1 {
            let at = |u: f64| -> f32 { s0 + ((u * px_per_unit - d0) / (d1 - d0)) as f32 * (s1 - s0) };
            let c = at(v);
            if vertical {
                p.line_segment([pos2(left.right() - RULER, c), pos2(left.right(), c)], tick);
                // Labels stacked, as in Photoshop.
                for (i, ch) in label(v, step).chars().enumerate() {
                    p.text(pos2(left.left() + 3.0, c + 2.0 + i as f32 * 8.5), Align2::LEFT_TOP, ch, font.clone(), t.text_dim);
                }
            } else {
                p.line_segment([pos2(c, top.bottom() - RULER), pos2(c, top.bottom())], tick);
                p.text(pos2(c + 2.0, top.top() + 1.0), Align2::LEFT_TOP, label(v, step), font.clone(), t.text_dim);
            }
            for k in 1..10 {
                let m = at(v + step * k as f64 / 10.0);
                let len = if k == 5 { 6.0 } else { 3.0 };
                if vertical {
                    p.line_segment([pos2(left.right() - len, m), pos2(left.right(), m)], tick);
                } else {
                    p.line_segment([pos2(m, top.bottom() - len), pos2(m, top.bottom())], tick);
                }
            }
            v += step;
        }
    }
    // Pointer position markers.
    if let Some(h) = ui.ctx().pointer_hover_pos().filter(|h| full.contains(*h)) {
        let m = Stroke::new(1.0, t.text);
        p.line_segment([pos2(h.x, top.top()), pos2(h.x, top.bottom())], m);
        p.line_segment([pos2(left.left(), h.y), pos2(left.right(), h.y)], m);
    }
    // Drag a new guide out of a ruler.
    for (r, vertical, salt) in [(top, false, "ruler-top"), (left, true, "ruler-left")] {
        let resp = ui.interact(r, ui.id().with(salt), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_image(None);
            ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        }
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.drag_started()) {
            let d = xf.to_doc(pos);
            let pos = crate::snap_ui::snap_guide(app, vertical, if vertical { d[0] } else { d[1] });
            app.guide_drag = Some(GuideDrag { vertical, index: None, pos });
        }
        if resp.drag_stopped()
            && let Some(d) = app.guide_drag.take()
        {
            finish_drag(app, d);
        }
    }
    let _ = Pos2::ZERO;
}

/// Document values and screen positions at the two ends of a ruler's inner edge. A ruler
/// parallel to its coordinate isolines (90 degrees) cannot usefully display varying values.
fn ruler_axis(xf: &ViewXform, ruler: Rect, vertical: bool) -> Option<(f64, f64, f32, f32)> {
    let (p0, p1, axis) = if vertical { (ruler.right_top(), ruler.right_bottom(), 1) } else { (ruler.left_bottom(), ruler.right_bottom(), 0) };
    let (d0, d1) = (xf.to_doc(p0)[axis], xf.to_doc(p1)[axis]);
    let (s0, s1) = if vertical { (p0.y, p1.y) } else { (p0.x, p1.x) };
    (d0.is_finite() && d1.is_finite() && s1 > s0 && (d1 - d0).abs() > 1e-3).then_some((d0, d1, s0, s1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_follow_document_axes_in_a_rotated_view() {
        for rotation in [23.0, 90.0, -135.0] {
            for flip in [false, true] {
                let xf = ViewXform { rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), center: [400.0, 300.0], zoom: 1.5, rotation, flip };
                for vertical in [false, true] {
                    let segment = guide_segment(&xf, vertical, 212.0);
                    for p in segment {
                        let doc = xf.to_doc(p);
                        assert!((doc[if vertical { 0 } else { 1 }] - 212.0).abs() < 0.001, "{rotation} degrees, vertical {vertical}");
                    }
                    let middle = segment[0] + (segment[1] - segment[0]) / 2.0;
                    let doc = xf.to_doc(middle);
                    assert!((doc[if vertical { 0 } else { 1 }] - 212.0).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn rotated_ruler_ticks_match_the_document_at_the_canvas_edge() {
        for rotation in [0.0, 23.0, -135.0] {
            for flip in [false, true] {
                let xf = ViewXform { rect: Rect::from_min_size(pos2(16.0, 16.0), vec2(800.0, 600.0)), center: [400.0, 300.0], zoom: 1.5, rotation, flip };
                for vertical in [false, true] {
                    let ruler = if vertical {
                        Rect::from_min_size(pos2(0.0, 16.0), vec2(16.0, 600.0))
                    } else {
                        Rect::from_min_size(pos2(16.0, 0.0), vec2(800.0, 16.0))
                    };
                    let (d0, d1, s0, s1) = ruler_axis(&xf, ruler, vertical).unwrap();
                    let value = d0 * 0.3 + d1 * 0.7;
                    let at = s0 + ((value - d0) / (d1 - d0)) as f32 * (s1 - s0);
                    let p = if vertical { pos2(ruler.right(), at) } else { pos2(at, ruler.bottom()) };
                    assert!((xf.to_doc(p)[usize::from(vertical)] - value).abs() < 0.001);
                }
            }
        }
    }

    #[test]
    fn unit_steps_allow_fractions() {
        assert_eq!(nice_step(0.3, false), 0.5);
        assert_eq!(nice_step(0.2, false), 0.2);
        assert_eq!(nice_step(0.22, false), 0.25);
        assert_eq!(nice_step(0.3, true), 1.0);
        assert_eq!(nice_step(23.0, true), 50.0);
    }

    #[test]
    fn ticks_follow_1_2_5_series() {
        assert_eq!(tick_step(1.0), 100.0);
        assert_eq!(tick_step(0.1), 1000.0);
        assert_eq!(tick_step(4.0), 20.0);
        assert_eq!(tick_step(64.0), 1.0);
        assert_eq!(tick_step(0.25), 500.0);
    }

    #[test]
    fn guide_drags_create_move_and_delete() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.sync_views();
        crate::menus::invoke(&mut app, &egui::Context::default(), "view.show.guides", json!({})).unwrap();
        assert!(!app.session.prefs().view_settings.overlays.guides);
        finish_drag(&mut app, GuideDrag { vertical: true, index: None, pos: 50.0 });
        finish_drag(&mut app, GuideDrag { vertical: false, index: None, pos: 500.0 }); // off canvas: ignored
        assert!(app.session.prefs().view_settings.overlays.guides, "creating a guide reveals it and saves the changed visibility");
        assert_eq!(app.session.active().unwrap().doc.guides.vertical, vec![50.0]);
        assert!(app.session.active().unwrap().doc.guides.horizontal.is_empty());
        assert_eq!(guide_at(&app, 51.0, 10.0), Some((true, 0)));
        finish_drag(&mut app, GuideDrag { vertical: true, index: Some(0), pos: 120.0 });
        assert_eq!(app.session.active().unwrap().doc.guides.vertical, vec![120.0]);
        finish_drag(&mut app, GuideDrag { vertical: true, index: Some(0), pos: -30.0 });
        assert!(app.session.active().unwrap().doc.guides.vertical.is_empty());
        app.ui.extras.lock_guides = true;
        assert_eq!(guide_at(&app, 0.0, 0.0), None);
    }
}
