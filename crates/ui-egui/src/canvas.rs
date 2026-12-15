//! Document canvas: display texture cache, view transform, tool input, extra document windows.
//!
//! Rendering is CPU (`photocraft-compose`) for now, uploaded into an egui texture. Brush strokes
//! update only their damage rectangle (`set_partial`). The wgpu compositor (M5) will replace this
//! with direct GPU rendering behind the same `CanvasCache` interface.

use egui::{Color32, PointerButton, Pos2, Rect, Sense, Stroke, TextureOptions, Vec2, pos2, vec2};
use photocraft_doc::{Document, LayerContent};
use photocraft_geom::Rect as DRect;
use serde_json::json;

mod polygon_close;

use crate::PhotocraftApp;
use crate::state::{ObjectSelectionShape, Tool, View};

#[path = "canvas/move_outline_v75.rs"]
mod move_outline_v75;

#[path = "canvas/marquee_bounds_v80.rs"]
mod marquee_bounds_v80;

/// Largest texture side we upload; bigger documents display downsampled until the GPU path lands.
pub const MAX_TEXTURE: u32 = 4096;

pub struct CanvasCache {
    pub revision: u64,
    pub texture: Option<egui::TextureHandle>,
    /// Display pixels per document pixel of the cached image (≤ 1).
    pub scale: f32,
    /// Hash of the live-adjust preview used for this render (0 = none).
    pub preview_key: u64,
    /// The current image lives in the GPU canvas (`gpu_canvas`) rather than `texture`.
    pub on_gpu: bool,
    /// Revision and preview key `texture` was rendered at. Tracked apart from the GPU canvas's
    /// `revision`, so the Navigator never shows a stale CPU image after GPU-path edits.
    pub tex_revision: u64,
    pub tex_preview_key: u64,
}

/// An in-progress pointer gesture on the canvas.
#[derive(Clone, Debug)]
pub struct Drag {
    pub tool: Tool,
    pub start: [f64; 2],
    pub points: Vec<[f64; 3]>,
    pub modifiers: egui::Modifiers,
    /// A Brush/Eraser stroke that erases: the Eraser, or a right-button Brush drag with
    /// Preferences › Tools › Right-click with painting tools set to Erase.
    pub erase: bool,
    /// ⇧ constraint of a painting stroke (stroke_constraint.rs).
    pub constrain: Option<crate::stroke_constraint::Axis>,
    /// Old endpoint offered by a Shift press; committed only if release is a click.
    /// Crossing the screen-distance threshold permanently clears this candidate.
    pub(crate) pending_connection: Option<[f64; 2]>,
    /// Modifiers held now (updated on every pointer event of the gesture).
    pub live: egui::Modifiers,
    /// Which of the modifiers held at the press have been released since.
    pub released: egui::Modifiers,
    /// The reposition key (Space) is held: pointer moves move the whole gesture instead of
    /// sizing it (marquees, lasso, shapes; `hold_keys`).
    pub reposition: bool,
    /// A marquee or lasso drag that started inside the selection moves it instead of drawing:
    /// `Some(false)` moves the outline, `Some(true)` moves the floating piece (`select.float`).
    pub sel_move: Option<bool>,
    pub lasso: Option<crate::lasso_ui::Lasso>,
}

impl Drag {
    pub fn new(tool: Tool, start: [f64; 2], points: Vec<[f64; 3]>, modifiers: egui::Modifiers, erase: bool) -> Self {
        Self {
            tool,
            start,
            points,
            modifiers,
            erase,
            constrain: None,
            pending_connection: None,
            live: modifiers,
            released: egui::Modifiers::NONE,
            reposition: false,
            sel_move: None,
            lasso: None,
        }
    }

    /// Reposition: move the start and every point so the last one lands on `to` (same size).
    pub fn shift_to(&mut self, to: [f64; 2]) {
        let last = self.points.last().map_or(self.start, |p| [p[0], p[1]]);
        let (dx, dy) = (to[0] - last[0], to[1] - last[1]);
        if !(dx.is_finite() && dy.is_finite()) {
            return;
        }
        self.start = [self.start[0] + dx, self.start[1] + dy];
        for p in &mut self.points {
            p[0] += dx;
            p[1] += dy;
        }
        if self.points.is_empty() {
            self.points.push([to[0], to[1], 1.0]);
        }
    }

    /// Record the modifiers of a pointer event.
    pub(crate) fn track(&mut self, mods: egui::Modifiers) {
        self.live = mods;
        self.released.shift |= !mods.shift;
        self.released.alt |= !mods.alt;
    }

    /// ⇧ (square / circle) and ⌥ (from the centre) for a marquee drag. A modifier held at the press
    /// picks the selection mode instead (add / subtract, #188) until it is released and pressed
    /// again, as in Photoshop.
    pub fn marquee_mods(&self) -> (bool, bool) {
        let fresh = |now: bool, at_press: bool, released: bool| now && (!at_press || released);
        (fresh(self.live.shift, self.modifiers.shift, self.released.shift), fresh(self.live.alt, self.modifiers.alt, self.released.alt))
    }
}

/// The marquee dragged from `d.start` to `end` as two document-space corners: the options-bar
/// style (fixed ratio / fixed size), ⇧ for a square or circle, ⌥ to draw from the centre.
pub fn marquee_corners(o: &crate::state::ToolOptions, d: &Drag, end: [f64; 2]) -> ([f64; 2], [f64; 2]) {
    let (shift, alt) = d.marquee_mods();
    let e = crate::chrome_ui::marquee_end(&o.marquee_style, o.marquee_width as f64, o.marquee_height as f64, shift, d.start, end);
    if !alt {
        return (d.start, e);
    }
    let (dx, dy) = (e[0] - d.start[0], e[1] - d.start[1]);
    // A fixed size is centred on the press point; otherwise the drag is the half extent.
    let (hx, hy) = if o.marquee_style == "fixedSize" { (dx / 2.0, dy / 2.0) } else { (dx, dy) };
    ([d.start[0] - hx, d.start[1] - hy], [d.start[0] + hx, d.start[1] + hy])
}

/// The pixel rectangle `[x0, y0, x1, y1]` a marquee between two corners selects.
pub fn marquee_px(a: [f64; 2], b: [f64; 2]) -> [f64; 4] {
    [a[0].min(b[0]).floor(), a[1].min(b[1]).floor(), a[0].max(b[0]).ceil(), a[1].max(b[1]).ceil()]
}

/// The size readout shown beside the cursor while dragging a marquee: the width and height values.
pub fn marquee_readout(r: [f64; 4]) -> [String; 2] {
    [format!("{} px", r[2] - r[0]), format!("{} px", r[3] - r[1])]
}

/// Draw the marquee size readout below-right of the cursor (kept on screen), like Photoshop's:
/// two rows, `W:` / `H:` labels on the left and the values right-aligned.
fn draw_marquee_readout(ctx: &egui::Context, cursor: Pos2, values: [String; 2]) {
    draw_readout(ctx, "marquee-readout", cursor, ["W:", "H:"], values);
}

/// A two-row readout beside the pointer (labels left, values right-aligned), above everything.
pub(crate) fn draw_readout(ctx: &egui::Context, id: &str, cursor: Pos2, labels: [&str; 2], values: [String; 2]) {
    let t = crate::theme::Tokens::get(ctx);
    let font = egui::FontId::proportional(11.5);
    let width = |text: &str| ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), t.text).size().x);
    let labels = labels.map(|label| tl!(label));
    let (lw, vw) = (labels.map(width), [width(&values[0]), width(&values[1])]);
    let (label_col, value_col) = (lw[0].max(lw[1]), vw[0].max(vw[1]));
    egui::Area::new(egui::Id::new(id)).order(egui::Order::Tooltip).fixed_pos(cursor + vec2(16.0, 18.0)).interactable(false).constrain(true).show(ctx, |ui| {
        egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0, t.card_border)).corner_radius(t.radius_sm).inner_margin(egui::Margin::symmetric(7, 4)).show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                for (i, value) in values.into_iter().enumerate() {
                    // Labels left, values right-aligned on one edge, sharing a baseline.
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(egui::RichText::new(labels[i]).font(font.clone()).color(t.text_dim)).extend());
                        ui.add_space(label_col - lw[i] + 12.0 + value_col - vw[i]);
                        ui.add(egui::Label::new(egui::RichText::new(value).font(font.clone()).color(t.text)).extend());
                    });
                }
            },
        );
    });
}

/// A Brush/Eraser stroke shown while it is drawn: the engine renders the real dabs onto a copy of
/// the document, and the canvas redraws only what each step changed.
pub(crate) struct LiveStroke {
    stroke: photocraft_engine::brush_cmds::LiveStroke,
    doc: photocraft_doc::DocId,
    revision: u64,
    /// Preview key of the stroke; step `n` displays as `key + n`.
    key: u64,
    /// Damage of each step (step 0 = the document before the stroke).
    damage: Vec<DRect>,
    /// Drag points rendered so far.
    fed: usize,
}

impl LiveStroke {
    fn display_key(&self) -> u64 {
        self.key + self.damage.len() as u64
    }

    /// What changed since the canvas showed preview `key` (0 = the document before the stroke).
    fn since(&self, key: u64) -> Option<DRect> {
        let seen = if key == 0 { 0 } else { usize::try_from(key.checked_sub(self.key)?).ok()? };
        Some(self.damage.get(seen..)?.iter().fold(DRect::EMPTY, |a, r| a.union(r)))
    }
}

/// The live stroke on document `idx`, while it is current.
fn live_stroke(app: &PhotocraftApp, idx: usize) -> Option<&LiveStroke> {
    let st = app.session.documents().get(idx)?;
    app.live_stroke.as_ref().filter(|l| app.drag.is_some() && l.doc == st.doc.id && l.revision == st.revision)
}

/// `paint.stroke` params for a Brush/Eraser drag (shared by the live preview and the commit). The
/// stroke smoothing is the session brush's (the options bar's Smoothing %).
fn stroke_params(app: &PhotocraftApp, tool: Tool, erase: bool, points: &[Vec<f64>]) -> serde_json::Value {
    let mut p = json!({ "points": points, "erase": erase, "zoom": app.current_zoom(), "target": paint_target(app) });
    if tool == Tool::Pencil {
        p["autoErase"] = json!(app.ui.tool_options.pencil_auto_erase);
    }
    p
}

/// Tools whose strokes the engine renders while they are drawn (`LiveStroke`).
pub(crate) fn strokes_live(tool: Tool) -> bool {
    matches!(tool, Tool::Brush | Tool::Pencil | Tool::Eraser)
}

/// The command a live-stroking tool commits: the Pencil's `paint.pencil`, else `paint.stroke`.
pub(crate) fn stroke_command(tool: Tool) -> &'static str {
    if tool == Tool::Pencil { "paint.pencil" } else { "paint.stroke" }
}

/// Windows' crosshair cursor inverts the pixels under it, so over mid-grey (the pasteboard, many
/// photos) it vanishes (#737). There the canvas draws a black-and-white crosshair itself, like
/// Photoshop's, and hides the system one.
fn visible_crosshair(icon: egui::CursorIcon, painter: &egui::Painter, p: Pos2, draw: bool) -> egui::CursorIcon {
    if !draw || icon != egui::CursorIcon::Crosshair {
        return icon;
    }
    if crate::native_cursor::crosshair(painter.ctx(), 8.0) {
        return egui::CursorIcon::Crosshair;
    }
    let p = pos2(p.x.round() + 0.5, p.y.round() + 0.5);
    let (gap, len) = (2.0, 8.0);
    for (w, c) in [(3.0, Color32::from_black_alpha(160)), (1.0, Color32::from_white_alpha(235))] {
        for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
            painter.line_segment([p + d * gap, p + d * len], Stroke::new(w, c));
        }
    }
    egui::CursorIcon::None
}

/// Draw the active tool's toolbar glyph at the pointer.
///
/// Painting tools keep their pressure-aware brush tip cursor. Other tools use their embedded
/// glyph. Marquees and lassos accompany the glyph with an arrow that marks the working point.
fn tool_glyph_cursor(ctx: &egui::Context, tool: Tool, p: Pos2) -> egui::CursorIcon {
    let selection_pointer = match tool {
        Tool::RectMarquee => Some("cursor-rect-marquee"),
        Tool::EllipseMarquee => Some("cursor-ellipse-marquee"),
        Tool::PolygonLasso => Some("cursor-polygon-lasso"),
        Tool::Lasso if ctx.input(|i| i.modifiers.ctrl) => Some("cursor-polygon-lasso"),
        Tool::Lasso | Tool::MagneticLasso => Some("cursor-lasso"),
        _ => None,
    };
    if let Some(name) = selection_pointer {
        // The arrow's upper-left tip is exactly the input coordinate.
        crate::icons::cursor(ctx, name, p, vec2(2.0, 2.0) / 32.0, 28.0);
        return egui::CursorIcon::None;
    }
    let hotspot = match tool {
        // These glyphs have a directional tip in their 24×24 view box.
        Tool::Brush => vec2(3.0, 21.0) / 24.0,
        Tool::Pencil => vec2(2.0, 22.0) / 24.0,
        // Its dashed circle, rather than the adjacent brush decoration, is the seed centre.
        Tool::QuickSelection => vec2(9.0, 15.0) / 24.0,
        Tool::Eyedropper => vec2(2.0, 22.0) / 24.0,
        Tool::Zoom | Tool::ObjectSelection | Tool::SliceSelect | Tool::PathSelection | Tool::DirectSelection => vec2(0.08, 0.08),
        _ => vec2(0.5, 0.5),
    };
    crate::icons::cursor(ctx, crate::icons::tool_icon(tool), p, hotspot, 22.0);
    egui::CursorIcon::None
}

/// The Pencil's cursor at `doc` (document pixels): the whole-pixel square its dab fills
/// (`paint::grid_square`), in screen points with its edges on physical pixels (`ppp` = pixels
/// per point), so it lines up with the pixel grid at any zoom.
pub(crate) fn pencil_cursor_rect(xf: &ViewXform, doc: [f64; 2], size: f32, ppp: f32) -> Rect {
    let [x0, y0, x1, y1] = photocraft_engine::paint::grid_square(doc[0], doc[1], size);
    let r = Rect::from_two_pos(xf.to_screen(x0 as f32, y0 as f32), xf.to_screen(x1 as f32, y1 as f32));
    let ppp = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    let snap = |v: f32| (v * ppp).round() / ppp;
    Rect::from_min_max(pos2(snap(r.min.x), snap(r.min.y)), pos2(snap(r.max.x), snap(r.max.y)))
}

/// Whether a brush-tip circle draws its centre mark.
/// The centre cross is opt-in through the cursor preference. Clone Stamp and Healing Brush still
/// show it while Option is held because that mark identifies the sampled source point.
fn brush_tip_centre(tool: Tool, option: bool, show_crosshair: bool, radius: f32) -> bool {
    let _ = radius;
    if tool == Tool::QuickSelection {
        return false;
    }
    if matches!(tool, Tool::CloneStamp | Tool::Healing) {
        return option || show_crosshair;
    }
    show_crosshair
}

fn begin_live_stroke(app: &PhotocraftApp) -> Option<LiveStroke> {
    static STROKES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let st = app.session.active()?;
    let d = app.drag.as_ref()?;
    let p = stroke_params(app, d.tool, d.erase, &app.stylus.stroke_points(&d.points));
    let stroke = photocraft_engine::brush_cmds::LiveStroke::begin_with(&app.session, stroke_command(d.tool), &p).ok()?;
    let n = STROKES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xff_ffff;
    let damage = vec![stroke.bounds()];
    Some(LiveStroke { stroke, doc: st.doc.id, revision: st.revision, key: (1 << 44) | (n << 20), damage, fed: d.points.len() })
}

/// Render the drag points the live stroke hasn't seen yet, with the pen pressure, tilt and
/// rotation the commit's `paint.stroke` gets for them.
fn feed_live_stroke(app: &mut PhotocraftApp) {
    // A batched move replays several samples in one frame and calls this once at the end, so the
    // per-sample calls from `tool_event` are skipped (see `canvas_view`).
    if app.defer_live_stroke {
        return;
    }
    let (Some(l), Some(d)) = (app.live_stroke.as_mut(), app.drag.as_ref()) else { return };
    let pose = &app.stylus.stroke;
    let pts: Vec<_> = (l.fed..d.points.len())
        .filter_map(|i| {
            let p = d.points.get(i)?;
            let t = pose.get(i).or(pose.last()).copied().unwrap_or_default();
            let mut sp = photocraft_engine::paint::StrokePoint::new(p[0], p[1], p[2] as f32);
            (sp.tilt_x, sp.tilt_y, sp.rotation) = (t[0], t[1], t[2]);
            Some(sp)
        })
        .collect();
    if pts.is_empty() {
        return;
    }
    l.fed = d.points.len();
    match l.stroke.push(&pts) {
        Ok(r) => l.damage.push(r),
        Err(_) => app.live_stroke = None,
    }
}

/// Tools whose gesture follows a freehand path (a polyline of the input points), so every pointer
/// sample the OS delivered improves the result. Other tools are driven by the pointer's latest
/// position (endpoints, anchors, guides), so feeding them a whole frame's moves only repeats work.
pub(crate) fn freehand_tool(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Brush
            | Tool::Pencil
            | Tool::MixerBrush
            | Tool::Eraser
            | Tool::BackgroundEraser
            | Tool::HistoryBrush
            | Tool::SpotHealing
            | Tool::Healing
            | Tool::CloneStamp
            | Tool::Blur
            | Tool::Sharpen
            | Tool::Smudge
            | Tool::Dodge
            | Tool::Burn
            | Tool::Sponge
            | Tool::Lasso
            | Tool::MagneticLasso
            | Tool::Patch
            | Tool::ContentAwareMove
            | Tool::QuickSelection
    )
}

/// The pointer moves this frame delivered while `button` was held, in order. `down_at_start` is
/// whether the button was already down when the frame began. A move before a press or after a
/// release in the same frame is dropped, so a gesture never picks up input from outside its own
/// press..release interval.
fn pointer_moves(events: &[egui::Event], button: egui::PointerButton, down_at_start: bool) -> Vec<Pos2> {
    let mut down = down_at_start;
    let mut out = Vec::new();
    for e in events {
        match e {
            egui::Event::PointerButton { button: b, pressed, .. } if *b == button => down = *pressed,
            egui::Event::PointerMoved(p) if down && out.last().is_none_or(|last| *last != *p) => {
                // winit can emit the same position twice when a pen Touch event is followed by
                // its emulated PointerMoved event. Replaying both points costs a paint step and
                // can make a detached viewport appear to flicker, even though the pen did not
                // move. Keep the pressure stream separate (`pointer_pressures`) but collapse
                // consecutive duplicate positions here.
                out.push(*p);
            }
            _ => {}
        }
    }
    out
}

/// egui-winit emits Touch immediately before its emulated pointer event. Preserve each
/// reading instead of applying the frame's final pressure to every recovered position.
fn pointer_pressures(events: &[egui::Event], button: egui::PointerButton, down_at_start: bool, fallback: f32, use_pressure: bool) -> Vec<(Pos2, f32)> {
    let mut contact = None;
    let mut down = down_at_start;
    let mut out = Vec::new();
    for event in events {
        match event {
            egui::Event::Touch { pos, force, phase: egui::TouchPhase::Start | egui::TouchPhase::Move, .. } => {
                contact = force.filter(|f| f.is_finite()).map(|f| (*pos, f.clamp(0., 1.)));
            }
            egui::Event::PointerMoved(pos) => {
                let pressure = contact.take().filter(|(p, _)| p == pos).map_or(fallback, |(_, f)| f);
                if down {
                    out.push((*pos, if use_pressure { pressure } else { 1. }));
                }
            }
            egui::Event::PointerButton { button: b, pressed, .. } if *b == button => {
                down = *pressed;
                contact = None;
            }
            _ => contact = None,
        }
    }
    out
}

fn pointer_start_pressure(events: &[egui::Event], pos: Pos2, fallback: f32, use_pressure: bool) -> f32 {
    if !use_pressure {
        return 1.;
    }
    events
        .iter()
        .find_map(|event| match event {
            egui::Event::Touch { pos: p, phase: egui::TouchPhase::Start, force: Some(f), .. } if *p == pos && f.is_finite() => Some(f.clamp(0., 1.)),
            _ => None,
        })
        .unwrap_or(fallback)
}

/// Modifiers attached to the pointer event itself. Some input sources provide these without a
/// separate `ModifiersChanged` event, so use them for click gestures before falling back to the
/// frame-wide modifier state.
fn pointer_button_modifiers(events: &[egui::Event], button: egui::PointerButton) -> Option<egui::Modifiers> {
    events.iter().rev().find_map(|e| match e {
        egui::Event::PointerButton { button: b, modifiers, .. } if *b == button => Some(*modifiers),
        _ => None,
    })
}

fn selection_context_press(response: &egui::Response) -> Option<(Pos2, egui::Modifiers)> {
    let owns_pointer = response.contains_pointer()
        || response.is_pointer_button_down_on()
        || response.dragged_by(PointerButton::Secondary)
        || response.drag_stopped_by(PointerButton::Secondary);
    if !response.enabled() || !owns_pointer || response.dragged_by(PointerButton::Primary) || response.drag_stopped_by(PointerButton::Primary) {
        return None;
    }
    response.ctx.input(|input| {
        // A secondary press opens immediately. A pen can move past the threshold for a
        // completed click, and a button held too long is also rejected by egui's click path.
        let press = input.events.iter().find_map(|event| match event {
            egui::Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers } if response.interact_rect.contains(*pos) => {
                Some((*pos, *modifiers))
            }
            _ => None,
        });
        if response.long_touched() {
            return response.interact_pointer_pos().map(|point| (point, input.modifiers));
        }
        if input.pointer.primary_down() { None } else { press }
    })
}

/// Abstract tool event, produced by the mouse or by automation (`ui.pointer`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolEvent {
    Down { x: f64, y: f64, pressure: f32 },
    Move { x: f64, y: f64, pressure: f32 },
    Up { x: f64, y: f64 },
}

/// Document ↔ screen mapping for a canvas rect and a view.
#[derive(Clone, Copy, Debug)]
pub struct ViewXform {
    pub rotation: f32,
    pub rect: Rect,
    pub zoom: f32,
    pub center: [f32; 2],
    /// View › Flip Horizontal: the view is mirrored left-right (the document is not).
    pub flip: bool,
}

impl ViewXform {
    /// The main canvas's mapping for the active document as last laid out (inside the rulers).
    pub fn active(app: &PhotocraftApp) -> Option<Self> {
        let v = app.ui.views.get(app.session.active_index()?)?;
        Some(Self {
            rotation: v.rotation,
            rect: crate::rulers::content_rect(app, app.last_canvas_rect),
            zoom: v.zoom,
            center: v.center,
            flip: app.ui.view.flip_horizontal,
        })
    }
    pub fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        let sx = if self.flip { -1.0 } else { 1.0 };
        self.rect.center()
            + egui::emath::Rot2::from_angle(self.rotation.to_radians()) * vec2((x - self.center[0]) * self.zoom * sx, (y - self.center[1]) * self.zoom)
    }
    pub fn to_doc(&self, p: Pos2) -> [f64; 2] {
        let d = self.screen_delta_to_doc(p - self.rect.center());
        [(d.x + self.center[0]) as f64, (d.y + self.center[1]) as f64]
    }

    /// At a reduced display scale, the innermost physical pixel at an image edge can
    /// stand for several document pixels. Give selection gestures the actual edge.
    pub(crate) fn selection_input_point(&self, app: &PhotocraftApp, p: Pos2, tool: Tool, pixels_per_point: f32, press: Option<egui::Modifiers>) -> [f64; 2] {
        let point = self.to_doc(p);
        let scale = f64::from(self.zoom) * f64::from(pixels_per_point);
        if !(0.0 < scale && scale < 1.0)
            || !matches!(tool, Tool::RectMarquee | Tool::Lasso | Tool::PolygonLasso)
            || app.ui.transform.is_some()
            || app.distort.active()
            || app.drag.as_ref().is_some_and(|drag| drag.reposition || drag.sel_move.is_some())
        {
            return point;
        }
        let Some(state) = app.session.active() else { return point };
        let size = [state.doc.size.width, state.doc.size.height];
        let at_edge = |coord: f64, extent: u32| {
            let far = f64::from(extent);
            // Require a distinct nearest edge on tiny zoomed-out documents.
            let margin = (1.0 / scale).min(far / 2.0);
            if coord > 0.0 && coord < far && coord != far / 2.0 {
                if coord <= margin {
                    return 0.0;
                }
                if far - coord <= margin {
                    return far;
                }
            }
            coord
        };
        let corrected = [at_edge(point[0], size[0]), at_edge(point[1], size[1])];
        if corrected == point {
            return point;
        }
        if let Some(mods) = press.map(|mods| crate::workspace_ui::sticky_mods(app, mods))
            && (selection_drag_kind(app, tool, point, mods).is_some() || selection_drag_kind(app, tool, corrected, mods).is_some())
        {
            return point;
        }
        corrected
    }
    pub fn screen_delta_to_doc(&self, d: Vec2) -> Vec2 {
        let d = egui::emath::Rot2::from_angle(-self.rotation.to_radians()) * d / self.zoom.max(0.0001);
        vec2(if self.flip { -d.x } else { d.x }, d.y)
    }
    pub fn doc_corners(&self, r: DRect) -> [Pos2; 4] {
        [
            self.to_screen(r.x0 as f32, r.y0 as f32),
            self.to_screen(r.x1 as f32, r.y0 as f32),
            self.to_screen(r.x1 as f32, r.y1 as f32),
            self.to_screen(r.x0 as f32, r.y1 as f32),
        ]
    }
    pub fn visible_bounds(&self) -> ([f64; 2], [f64; 2]) {
        let corners = [self.rect.left_top(), self.rect.right_top(), self.rect.right_bottom(), self.rect.left_bottom()];
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in corners {
            let d = self.to_doc(p);
            min = [min[0].min(d[0]), min[1].min(d[1])];
            max = [max[0].max(d[0]), max[1].max(d[1])];
        }
        (min, max)
    }
    pub fn doc_rect(&self, r: DRect) -> Rect {
        Rect::from_points(&self.doc_corners(r))
    }
}

pub fn fit_view(view: &mut View, doc: &Document, area: Vec2) {
    let (w, h) = (doc.size.width as f32, doc.size.height as f32);
    let (s, c) = view.rotation.to_radians().sin_cos();
    let zoom = ((area.x - 40.0) / (w * c.abs() + h * s.abs())).min((area.y - 40.0) / (h * c.abs() + w * s.abs())).clamp(0.01, 1.0);
    view.zoom = zoom;
    view.center = [w / 2.0, h / 2.0];
    view.fit_pending = false;
}

/// Zoom steps like Photoshop's (⌘+ / ⌘−).
pub fn zoom_step(z: f32, dir: i32) -> f32 {
    const STEPS: [f32; 22] =
        [0.01, 0.02, 0.03, 0.05, 0.0667, 0.1, 0.125, 0.1667, 0.25, 0.333, 0.5, 0.6667, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 12.0, 16.0, 32.0];
    if dir > 0 { STEPS.iter().copied().find(|s| *s > z * 1.001).unwrap_or(32.0) } else { STEPS.iter().rev().copied().find(|s| *s < z * 0.999).unwrap_or(0.01) }
}

fn checker(app: &mut PhotocraftApp, ctx: &egui::Context) -> egui::TextureId {
    // Preferences › Transparency & Gamut colours (the texture is rebuilt when they change).
    let [ca, cb] = app.session.prefs().transparency_and_gamut.colors();
    if app.prefs_rt.checker_key != Some([ca, cb]) {
        app.prefs_rt.checker_key = Some([ca, cb]);
        app.checker = None;
    }
    app.checker
        .get_or_insert_with(|| {
            let (a, b) = (Color32::from_rgb(ca[0], ca[1], ca[2]), Color32::from_rgb(cb[0], cb[1], cb[2]));
            let img = egui::ColorImage::new([2, 2], vec![a, b, b, a]);
            let opts = TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                minification: egui::TextureFilter::Nearest,
                wrap_mode: egui::TextureWrapMode::Repeat,
                mipmap_mode: None,
            };
            ctx.load_texture("checker", img, opts)
        })
        .id()
}

fn buffer_to_image(buf: &photocraft_compose::Buffer) -> egui::ColorImage {
    let img = buf.to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels)
}

/// A composite as monitor pixels: document profile → monitor profile (nothing to do in the
/// common sRGB-on-sRGB case).
fn display_image(display: Option<&photocraft_engine::display_color::CanvasDisplay>, buf: &photocraft_compose::Buffer) -> egui::ColorImage {
    match display {
        Some(d) if !d.is_identity() => {
            let img = d.to_rgba8(buf);
            egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels)
        }
        _ => buffer_to_image(buf),
    }
}

/// The canvas display of `doc` on `display` (`None`: the main window's) and a key that changes
/// with it (folded into the canvas caches' preview keys, so a monitor or profile change
/// re-renders).
fn canvas_display(app: &PhotocraftApp, doc: &Document, display: Option<u32>) -> (Option<std::sync::Arc<photocraft_engine::display_color::CanvasDisplay>>, u64) {
    match app.session.color.canvas_display_for(doc, display.or(app.session.color.main_display)) {
        Ok(d) => {
            let k = d.key;
            (Some(d), k)
        }
        Err(_) => (None, 0),
    }
}

/// [`canvas_display`]'s key for the GPU canvas texture: what the texture stores, the same on
/// every display (the display LUT holds the monitor profile).
fn texture_key(display: Option<&photocraft_engine::display_color::CanvasDisplay>) -> u64 {
    display.map_or(0, |d| d.texture_key)
}

/// `app.canvases` key: CPU canvas textures are per document and display (they hold monitor
/// values); the GPU canvas state uses [`GPU_OUTPUT`].
fn cache_key(doc: photocraft_doc::DocId, display: Option<u32>) -> (photocraft_doc::DocId, u32) {
    (doc, display.unwrap_or(0))
}

/// `app.canvases` output of the GPU canvas state (one texture per document for all displays).
pub(crate) const GPU_OUTPUT: u32 = u32::MAX;

/// The document to render: the committed one, or a clone with the live adjustment preview applied.
fn display_doc(app: &mut PhotocraftApp, idx: usize) -> (std::sync::Arc<Document>, u64) {
    // Puppet / Perspective Warp previews hide the layer they draw on a mesh.
    if let Some(shown) = crate::distort_ui::display_doc(app, idx) {
        return shown;
    }
    // Image › Adjustments dialog: a temporary adjustment layer clipped to the target.
    if let Some(shown) = crate::adjust_preview::display_doc(app, idx) {
        return shown;
    }
    // Gradient tool (live) drag, or a stop dragged in the Properties panel.
    if let Some(shown) = crate::gradient_ui::display_doc(app, idx) {
        return shown;
    }
    // Move tool drag: the moving layers at the pointer.
    if let Some(shown) = crate::move_ui::display_doc(app, idx) {
        return shown;
    }
    // Patch Tool drag: the selection healed from where the pointer is.
    if let Some(shown) = crate::patch_preview::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::mixer_preview::display_doc(app, idx) {
        return shown;
    }
    if let Some(l) = live_stroke(app, idx) {
        return (l.stroke.doc.clone(), l.display_key());
    }
    if let Some(shown) = crate::transform_tool::display_doc(app, idx) {
        return shown;
    }
    let st = &app.session.documents()[idx];
    // Layer Style dialog: show its effects live (Cancel just drops the preview).
    let style = app.ui.dialogs.iter().find(|d| d.kind == crate::state::DialogKind::LayerStyle);
    // The Preview checkbox off shows the document as it was when the dialog opened;
    // edits still land in the dialog state and OK applies them whatever it says.
    let preview_on = style.and_then(|d| d.fields.get("preview")).and_then(serde_json::Value::as_bool).unwrap_or(true);
    if style.is_none() || !preview_on {
        app.style_preview = None;
    }
    if let Some(d) = style.filter(|_| preview_on)
        && app.session.active_index() == Some(idx)
    {
        let key = (crate::layer_style::preview_hash(&d.fields) ^ st.revision.wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1 << 63;
        if app.style_preview.as_ref().map(|p| p.0) != Some(key) {
            let shown = crate::layer_style::preview_document(&st.doc, &app.session.patterns, &d.fields).map(std::sync::Arc::new);
            if let Err(error) = &shown {
                log::warn!("Layer Style preview: {error}");
            }
            app.style_preview = Some((key, shown));
        }
        if let Some((_, Ok(doc))) = &app.style_preview {
            return (doc.clone(), key);
        }
    }
    if let Some((layer, params)) = &app.live_adjust
        && let Some(l) = st.doc.layer(*layer)
        && let LayerContent::Adjustment(a) = &l.content
    {
        let kind = photocraft_engine::commands::adjustment_kind(a);
        let preview = photocraft_engine::adjust_params::from_params(kind, params, Some(a), st.doc.mode).unwrap_or_else(|_| a.clone());
        let mut doc = (*st.doc).clone();
        if let Some(lm) = doc.layer_mut(*layer) {
            lm.content = LayerContent::Adjustment(preview);
        }
        let key = 1 + params.to_string().bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
        return (std::sync::Arc::new(doc), key);
    }
    // Duotone documents display through their inks.
    if let Some(shown) = photocraft_engine::mode_cmds::display_document(&st.doc) {
        return (std::sync::Arc::new(shown), 1 << 41);
    }
    (st.doc.clone(), 0)
}

/// Longest side of the Navigator panel's image (about twice the panel's width, for HiDPI).
pub const NAVIGATOR_SIDE: u32 = 512;
/// How long adjustment-dialog settings must stay unchanged before the navigator shows them.
const NAVIGATOR_SETTLE_MS: f64 = 200.0;

/// The Navigator panel's image of document `idx`. With the CPU canvas that is the canvas texture
/// itself; with the GPU canvas a thumbnail cached per revision, so an edit to a huge document
/// doesn't also pay a full-resolution CPU composite for the navigator.
pub fn navigator_texture(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize) -> Option<egui::TextureId> {
    if app.gpu.is_none() {
        return ensure_texture(app, ctx, idx, app.session.color.main_display).map(|(t, _)| t);
    }
    // Keyed by the document snapshot, not its revision: selecting a layer changes no pixels.
    let (snapshot, id) = app.session.documents().get(idx).map(|st| (std::sync::Arc::downgrade(&st.doc), st.doc.id))?;
    let (doc, preview_key) = display_doc(app, idx);
    let (display, display_key) = canvas_display(app, &doc, None);
    let preview_key = preview_key ^ display_key;
    let key = egui::Id::new(("navigator", id.0));
    type Cached = (std::sync::Weak<Document>, u64, egui::TextureHandle);
    let cached: Option<Cached> = ctx.data(|d| d.get_temp(key));
    if let Some((r, p, t)) = &cached
        && r.ptr_eq(&snapshot)
        && *p == preview_key
    {
        return Some(t.id());
    }
    // While a Move or Patch drag is under way the navigator keeps its image and catches up on release.
    if let Some((_, _, t)) = &cached
        && (crate::move_ui::showing(app) || crate::patch_preview::showing(app))
    {
        return Some(t.id());
    }
    // While an adjustment dialog's settings are changing, the navigator keeps its image and
    // catches up once they settle (a thumbnail composite per change would cost more than the canvas).
    if let Some((r, _, t)) = &cached
        && r.ptr_eq(&snapshot)
        && crate::adjust_preview::settling(app, NAVIGATOR_SETTLE_MS)
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(NAVIGATOR_SETTLE_MS as u64));
        return Some(t.id());
    }
    let t0 = crate::gpu_canvas::now_ms();
    let image = display_image(display.as_deref(), &photocraft_compose::thumbnail_buffer(&doc, NAVIGATOR_SIDE));
    let tex = match cached {
        Some((_, _, mut t)) => {
            t.set(image, TextureOptions::LINEAR);
            t
        }
        None => ctx.load_texture(format!("navigator-{}", id.0), image, TextureOptions::LINEAR),
    };
    app.perf.span("navigator", crate::gpu_canvas::now_ms() - t0);
    ctx.data_mut(|d| d.insert_temp(key, (snapshot, preview_key, tex.clone())));
    Some(tex.id())
}

/// Make sure the canvas texture for document `idx` on `display` is current; returns (texture
/// id, scale).
pub fn ensure_texture(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize, display: Option<u32>) -> Option<(egui::TextureId, f32)> {
    let output = display;
    let (revision, last_damage, id) = {
        let st = app.session.documents().get(idx)?;
        (st.revision, st.last_damage.map(|r| if r.is_empty() { r } else { r.inflate(effect_reach(&st.doc.layers)) }), st.doc.id)
    };
    let (mut doc, mut preview_key) = display_doc(app, idx);
    // A flipped view draws a GPU machine's canvas through here: an adjustment dialog's preview of
    // a large document (taken by the GPU path) would cost a full-size CPU composite per change.
    if crate::adjust_preview::shown_key(app) == Some(preview_key)
        && let Some(st) = app.session.documents().get(idx)
        && crate::proxy::factor(&st.doc) > 1
    {
        (doc, preview_key) = (st.doc.clone(), 0);
    }
    let (display, display_key) = canvas_display(app, &doc, output);
    let seen = app.canvases.get(&cache_key(id, output)).map(|c| (c.tex_revision, c.tex_preview_key));
    let damage = seen.and_then(|seen| damage_since(app, idx, seen, (revision, preview_key), display_key, last_damage));
    let preview_key = preview_key ^ display_key;
    let cache = app.canvases.entry(cache_key(id, output)).or_insert(CanvasCache {
        revision: 0,
        texture: None,
        scale: 1.0,
        preview_key: 0,
        on_gpu: false,
        tex_revision: 0,
        tex_preview_key: 0,
    });
    if cache.tex_revision != revision || cache.texture.is_none() || cache.tex_preview_key != preview_key {
        let t0 = crate::gpu_canvas::now_ms();
        let longest = doc.size.width.max(doc.size.height);
        let factor = longest.div_ceil(MAX_TEXTURE).max(1);
        let (w, h) = ((doc.size.width / factor).max(1), (doc.size.height / factor).max(1));
        let current = cache.texture.as_mut().filter(|t| t.size() == [w as usize, h as usize]);
        if let (Some(d), Some(t)) = (damage, current) {
            // Only what the edit or stroke touched: the reduced texture's pixels over it, with the
            // values the whole reduction gives them (factor 1 is the plain composite of `d`).
            let buf = photocraft_compose::render_reduced_damage(&doc, w, h, d);
            let r = buf.rect;
            if !r.is_empty() {
                let t1 = crate::gpu_canvas::now_ms();
                t.set_partial([r.x0 as usize, r.y0 as usize], display_image(display.as_deref(), &buf), TextureOptions::LINEAR);
                let px = (r.width() as u64 * r.height() as u64).saturating_mul(u64::from(factor).pow(2));
                app.perf.record("rect", px, t1 - t0, crate::gpu_canvas::now_ms() - t1);
            }
        } else {
            // Reduced in bands straight from the compositor: no full-size composite in memory.
            let full = photocraft_compose::render_reduced(&doc, w, h);
            let t1 = crate::gpu_canvas::now_ms();
            let (img, scale) = (display_image(display.as_deref(), &full), 1.0 / factor as f32);
            match cache.texture.as_mut() {
                Some(t) if t.size() == img.size => t.set(img, TextureOptions::LINEAR),
                _ => cache.texture = Some(ctx.load_texture(format!("canvas-{}-{}", id.0, cache_key(id, output).1), img, TextureOptions::LINEAR)),
            }
            cache.scale = scale;
            app.perf.record("full", doc.size.width as u64 * doc.size.height as u64, t1 - t0, crate::gpu_canvas::now_ms() - t1);
        }
        cache.tex_revision = revision;
        cache.tex_preview_key = preview_key;
    }
    Some((cache.texture.as_ref()?.id(), cache.scale))
}

/// Physical input is resolved after canvas widgets/overlays have established hit targets.
/// Refresh the texture those earlier shapes reference before this frame is submitted. This
/// preserves widget hit ordering while avoiding a whole-frame delay for new painting pixels.
fn refresh_after_canvas_input(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    idx: usize,
    before: &Document,
    xf: &ViewXform,
    output: Option<u32>,
    direct_gpu: Option<bool>,
) {
    #[cfg(test)]
    if ctx.data(|data| data.get_temp::<bool>(egui::Id::new("v84-legacy-paint-input-frame"))).unwrap_or(false) {
        return;
    }
    // A crop or a document switch needs new geometry, not an update of an old image shape.
    if !app.session.documents().get(idx).is_some_and(|st| st.doc.id == before.id && st.doc.size == before.size) {
        ctx.request_repaint();
        return;
    }
    match direct_gpu {
        Some(true) => {
            let _ = ensure_gpu(app, idx, visible_doc_rect(xf));
        }
        Some(false) => {
            let _ = ensure_texture(app, ctx, idx, output);
        }
        // Proxy callbacks use another texture key and own their update protocol.
        None => return,
    }
    // Alpha/Quick Mask views have their own texture, including the just-committed stroke.
    let _ = crate::channel_view::ensure(app, ctx, idx);
}

/// What changed since a canvas cache showed (`revision`, `preview key`) `seen`, when only a
/// rectangle did: the last edit's damage, or the live stroke's dabs since then. Cached keys have
/// the colour display's key folded in (`^ display_key`); `now`'s is still raw.
fn damage_since(app: &PhotocraftApp, idx: usize, seen: (u64, u64), now: (u64, u64), display_key: u64, last_damage: Option<DRect>) -> Option<DRect> {
    if let Some(damage) = crate::transform_damage::damage(app, idx, seen, now, display_key) {
        return Some(damage);
    }
    if seen.1 == now.1 ^ display_key && seen.0 + 1 == now.0 {
        return last_damage;
    }
    // Between an adjustment dialog's previews (and the document): the target's area.
    if seen.0 == now.0
        && let Some(st) = app.session.documents().get(idx)
        && let Some(r) = crate::adjust_preview::switch_region(app, st.doc.id, now.0, seen.1 ^ display_key, now.1)
    {
        return Some(r);
    }
    // Between a Move drag's offsets: where the moving layers were and are (Auto-Select's pick
    // at the press changes no pixels).
    if (seen.0 == now.0 || (seen.0 + 1 == now.0 && last_damage.is_some_and(|r| r.is_empty())))
        && let Some(st) = app.session.documents().get(idx)
        && let Some(r) = crate::move_ui::damage(app, st.doc.id, now.0, seen.1 ^ display_key, now.1)
    {
        return Some(if r.is_empty() { r } else { r.inflate(effect_reach(&st.doc.layers)) });
    }
    // Between a Patch drag's previews: the areas they healed.
    if seen.0 == now.0
        && let Some(st) = app.session.documents().get(idx)
        && let Some(r) = crate::mixer_preview::damage(app, st.doc.id, now.0, seen.1 ^ display_key, now.1)
    {
        return Some(r.inflate(effect_reach(&st.doc.layers)));
    }
    if seen.0 == now.0
        && let Some(st) = app.session.documents().get(idx)
        && let Some(r) = crate::patch_preview::damage(app, st.doc.id, now.0, seen.1 ^ display_key, now.1)
    {
        return Some(if r.is_empty() { r } else { r.inflate(effect_reach(&st.doc.layers)) });
    }
    let l = live_stroke(app, idx).filter(|l| seen.0 == now.0 && l.display_key() == now.1)?;
    let r = l.since(seen.1 ^ display_key)?;
    Some(if r.is_empty() { r } else { r.inflate(effect_reach(&l.stroke.doc.layers)) })
}

/// Document `doc`'s canvas caches showed a preview that the edit just committed reproduces
/// (`was_preview` tells its keys): count it as the document itself, so the commit's damage rect
/// refreshes only that area instead of everything.
pub(crate) fn shown_as_document(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, was_preview: impl Fn(u64) -> bool) {
    let Some(d) = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| st.doc.clone()) else { return };
    // Every display's cache of the document: the GPU state folds in the texture key, CPU
    // textures their display's key.
    let outputs: Vec<u32> = app.canvases.keys().filter(|k| k.0 == doc).map(|k| k.1).collect();
    for out in outputs {
        let (display, key) = canvas_display(app, &d, (out != 0 && out != GPU_OUTPUT).then_some(out));
        let gpu_key = texture_key(display.as_deref());
        let Some(c) = app.canvases.get_mut(&(doc, out)) else { continue };
        if was_preview(c.preview_key ^ gpu_key) {
            c.preview_key = gpu_key;
        }
        if was_preview(c.tex_preview_key ^ key) {
            c.tex_preview_key = key;
        }
    }
}

/// How far beyond an edit's damage rect the composite can change: layer effects (shadows, glows,
/// strokes, …) on the edited layer and on the groups around it reach that far.
pub(crate) fn effect_reach(layers: &[photocraft_doc::Layer]) -> i32 {
    layers
        .iter()
        .filter(|l| l.visible)
        .map(|l| {
            let own = if photocraft_compose::effects::has_effects(l) { photocraft_compose::effects::margin(l) } else { 0 };
            let inner = match &l.content {
                LayerContent::Group(g) => effect_reach(&g.children),
                _ => 0,
            };
            own + inner
        })
        .max()
        .unwrap_or(0)
}

/// GPU path: make sure document `idx` is current in the GPU canvas. Brush strokes re-composite
/// and upload only their damage rect; everything else re-composites the whole document.
/// Returns false if there is no GPU canvas.
fn ensure_gpu(app: &mut PhotocraftApp, idx: usize, visible: DRect) -> bool {
    let Some(gpu) = app.gpu.clone() else { return false };
    let Some((revision, last_damage, id)) = app
        .session
        .documents()
        .get(idx)
        .map(|st| (st.revision, st.last_damage.map(|r| if r.is_empty() { r } else { r.inflate(effect_reach(&st.doc.layers)) }), st.doc.id))
    else {
        return false;
    };
    let (doc, raw_key) = display_doc(app, idx);
    let (display, _) = canvas_display(app, &doc, None);
    // The texture is shared by every display: only what it stores counts, not the monitor.
    let display_key = texture_key(display.as_deref());
    let seen = app.canvases.get(&(id, GPU_OUTPUT)).map(|c| (c.revision, c.preview_key));
    let mut damage = seen.and_then(|seen| damage_since(app, idx, seen, (revision, raw_key), display_key, last_damage));
    // To an adjustment dialog's preview: only what the view shows now (the rest as it moves there).
    if damage.is_some()
        && let Some(r) = seen.filter(|s| s.0 == revision).and_then(|s| crate::adjust_preview::switch_region(app, id, revision, s.1 ^ display_key, raw_key))
    {
        damage = Some(crate::adjust_preview::switch_damage(app, raw_key, r, visible));
    }
    let preview_key = raw_key ^ display_key;
    let size = [doc.size.width, doc.size.height];
    let cache = app.canvases.entry((id, GPU_OUTPUT)).or_insert(CanvasCache {
        revision: 0,
        texture: None,
        scale: 1.0,
        preview_key: 0,
        on_gpu: false,
        tex_revision: 0,
        tex_preview_key: 0,
    });
    let present = cache.on_gpu && gpu.has(id.0, size);
    if present && cache.revision == revision && cache.preview_key == preview_key {
        // An adjustment preview composited where the view was: catch up where it moved to.
        if let Some(r) = crate::adjust_preview::uncovered(app, id, raw_key, visible) {
            let r = gpu.refresh(id.0, &doc, Some(r), display.as_deref());
            app.perf.record(r.kind, r.px, r.composite_ms, r.upload_ms);
        }
        return true;
    }
    let partial = present && damage.is_some();
    gpu_budget(app, &gpu, idx, partial, visible);
    let r = gpu.refresh(id.0, &doc, if partial { damage } else { None }, display.as_deref());
    if r.kind == "lost" {
        // The device is gone: draw this frame on the CPU path; `gpu_status` drops the GPU canvas.
        return false;
    }
    if let Some(e) = &r.fallback
        && app.perf.gpu_fallback.as_deref() != Some(e.as_str())
    {
        log::info!("{e}; using the CPU compositor");
    }
    app.perf.record(r.kind, r.px, r.composite_ms, r.upload_ms);
    if r.kind.starts_with("gpu") {
        app.perf.gpu_uploads = r.uploads;
    } else {
        app.perf.gpu_fallback = r.fallback;
    }
    let Some(cache) = app.canvases.get_mut(&(id, GPU_OUTPUT)) else { return true };
    cache.revision = revision;
    cache.preview_key = preview_key;
    cache.on_gpu = true;
    cache.texture = None;
    true
}

/// Point the wgpu compositor at what the view shows, and size its memory budget from Memory
/// Usage, the document's pixels and History, and physical memory: on full refreshes (pixels
/// counted once per structural change, not per brush dab) and whenever the preference changes.
fn gpu_budget(app: &mut PhotocraftApp, gpu: &crate::gpu_canvas::GpuCanvas, idx: usize, partial: bool, visible: DRect) {
    gpu.set_focus(Some(visible));
    let allowance = u64::from(app.session.prefs().performance.memory_usage_mb).saturating_mul(1 << 20);
    if partial && app.perf.gpu_budget_allowance == allowance && gpu.memory_budget().is_some() {
        return;
    }
    let Some(st) = app.session.documents().get(idx) else { return };
    let pixels = st.history.pixel_bytes(&st.doc) as u64;
    let budget = crate::gpu_canvas::memory_budget(allowance, pixels, crate::gpu_canvas::physical_memory());
    gpu.set_memory_budget(budget);
    app.perf.gpu_budget_mb = budget >> 20;
    app.perf.gpu_budget_allowance = allowance;
}

/// Live preview for an open filter dialog: run the filter on the proxy and upload it.
fn ensure_filter_preview(app: &mut PhotocraftApp, idx: usize) -> Option<(u32, u64)> {
    if crate::adjust_preview::on_layer(app, idx) {
        return None;
    }
    let d = app.ui.dialogs.iter().find(|d| d.fields.contains_key("__filter"))?;
    if d.fields.get("__preview").and_then(serde_json::Value::as_bool) != Some(true) {
        return None;
    }
    let cmd = d.fields.get("__command")?.as_str()?.to_string();
    // Previews edit what the command will: a targeted layer mask included (#780).
    let params = app.with_mask_target(&cmd, crate::filter_dialog::params_of(&d.fields));
    let (doc_id, revision, doc, active) = {
        let st = app.session.documents().get(idx)?;
        (st.doc.id, st.revision, st.doc.clone(), st.active_layer)
    };
    let k = crate::proxy::factor(&doc);
    let hash = format!("{cmd}{params}").bytes().fold(k as u64 ^ revision.wrapping_mul(0x9e37), |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    let key = doc_id.0 ^ (1u64 << 61);
    let fresh = matches!(&app.filter_preview, Some(p) if p.doc == doc_id && p.hash == hash);
    if !fresh {
        let t0 = crate::gpu_canvas::now_ms();
        let result = crate::filter_dialog::preview_document(&doc, active, &cmd, &params, k).map(std::sync::Arc::new);
        if let Some(r) = &result {
            let buf = photocraft_compose::flatten(r);
            let t1 = crate::gpu_canvas::now_ms();
            let (display, _) = canvas_display(app, &doc, None);
            app.gpu.as_ref()?.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buf), doc.depth);
            app.perf.record("filter-preview", r.size.area(), t1 - t0, crate::gpu_canvas::now_ms() - t1);
        }
        app.filter_preview = Some(crate::filter_dialog::FilterPreview { doc: doc_id, revision, hash, k, result });
    }
    app.filter_preview.as_ref().filter(|p| p.result.is_some()).map(|p| (p.k, key))
}

/// The document pixels a (non-rotated) view shows, with a margin for filtering.
fn visible_doc_rect(xf: &ViewXform) -> DRect {
    let (a, b) = xf.visible_bounds();
    let c = |v: f64| v.clamp(-1e9, 1e9) as i32;
    DRect::new(c(a[0].min(b[0]).floor()) - 2, c(a[1].min(b[1]).floor()) - 2, c(a[0].max(b[0]).ceil()) + 2, c(a[1].max(b[1]).ceil()) + 2)
}

/// Zoomed-out Image › Adjustments preview on a large document: the wgpu compositor renders the
/// reduced preview document (`adjust_preview::gpu_proxy`) into its own texture, over the target's
/// area after the first frame. Returns (factor, gpu key) to draw.
fn ensure_adjust_proxy(app: &mut PhotocraftApp, idx: usize, zoom: f32) -> Option<(u32, u64)> {
    let frame = crate::adjust_preview::gpu_proxy(app, idx, zoom)?;
    let key = frame.doc.id.0;
    let size = [frame.doc.size.width, frame.doc.size.height];
    let gpu = app.gpu.clone()?;
    if frame.stale || !gpu.has(key, size) {
        let doc = app.session.documents().get(idx)?.doc.clone();
        let (display, _) = canvas_display(app, &doc, None);
        let r = gpu.refresh(key, &frame.doc, frame.damage, display.as_deref());
        app.perf.record(if r.kind.starts_with("gpu") { "gpu-adjust-proxy" } else { "adjust-proxy" }, r.px, r.composite_ms, r.upload_ms);
        crate::adjust_preview::proxy_drawn(app, &frame);
    }
    Some((frame.k, key))
}

/// If a live adjustment preview is active on a large document, composite it on the proxy and upload
/// it under its own GPU key. Returns (factor, gpu key) when the proxy should be drawn.
fn ensure_proxy_preview(app: &mut PhotocraftApp, idx: usize) -> Option<(u32, u64)> {
    let (layer, params) = app.live_adjust.clone()?;
    let (doc_id, revision, doc) = {
        let st = app.session.documents().get(idx)?;
        (st.doc.id, st.revision, st.doc.clone())
    };
    let k = crate::proxy::factor(&doc);
    if k <= 1 {
        return None;
    }
    let fresh = matches!(&app.proxy, Some((d, r, kk, _)) if *d == doc_id && *r == revision && *kk == k);
    if !fresh {
        app.proxy = Some((doc_id, revision, k, std::sync::Arc::new(crate::proxy::proxy_document(&doc, k))));
    }
    let proxy = app.proxy.as_ref()?.3.clone();
    let key = doc_id.0 ^ (1u64 << 62);
    let hash = params.to_string().bytes().fold(k as u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    if app.proxy_uploaded != Some((doc_id, hash)) {
        let l = proxy.layer(layer)?;
        let LayerContent::Adjustment(a) = &l.content else { return None };
        let kind = photocraft_engine::commands::adjustment_kind(a);
        let preview = photocraft_engine::adjust_params::from_params(kind, &params, Some(a), proxy.mode).unwrap_or_else(|_| a.clone());
        let mut p = (*proxy).clone();
        if let Some(lm) = p.layer_mut(layer) {
            lm.content = LayerContent::Adjustment(preview);
        }
        let t0 = crate::gpu_canvas::now_ms();
        let buf = photocraft_compose::flatten(&p);
        let t1 = crate::gpu_canvas::now_ms();
        let (display, _) = canvas_display(app, &doc, None);
        app.gpu.as_ref()?.upload_buffer_full(key, &texture_buffer(display.as_deref(), &buf), doc.depth);
        app.perf.record("proxy", p.size.area(), t1 - t0, crate::gpu_canvas::now_ms() - t1);
        app.proxy_uploaded = Some((doc_id, hash));
    }
    Some((k, key))
}

/// A CPU composite as the GPU canvas texture stores it (sRGB-encoded for linear documents).
fn texture_buffer<'a>(
    display: Option<&photocraft_engine::display_color::CanvasDisplay>,
    buf: &'a photocraft_compose::Buffer,
) -> std::borrow::Cow<'a, photocraft_compose::Buffer> {
    match display {
        Some(d) => d.texture_buffer(buf),
        None => std::borrow::Cow::Borrowed(buf),
    }
}

pub(crate) fn retain_gpu_documents(app: &mut PhotocraftApp) {
    // Remove a closed adjustment owner's proxy before collecting its live GPU keys.
    crate::adjust_preview::retain_documents(app);
    if let Some(gpu) = &app.gpu {
        // Keep each document's texture plus its preview textures (filter preview, adjustment proxy);
        // retaining only document ids freed the previews every frame (blank canvas while previewing).
        let mut live: Vec<u64> = app.session.documents().iter().flat_map(|st| [st.doc.id.0, st.doc.id.0 ^ (1u64 << 61), st.doc.id.0 ^ (1u64 << 62)]).collect();
        live.extend(crate::adjust_preview::gpu_keys(app));
        gpu.retain(&live);
    }
    // Upload markers must not outlive the resources they describe: native reopen can reuse
    // both the document ID and revision before the next frame while a preview dialog stays open.
    let documents = app.session.documents();
    if app.filter_preview.as_ref().is_some_and(|preview| !documents.iter().any(|st| st.doc.id == preview.doc)) {
        app.filter_preview = None;
    }
    if app.proxy_uploaded.is_some_and(|(doc, _)| !documents.iter().any(|st| st.doc.id == doc)) {
        app.proxy_uploaded = None;
        app.proxy = None;
    }
}

/// Tabs + canvas for the active document, or the start screen; then drops layers dragged onto
/// another document (`layer_transfer`).
#[path = "canvas/root_document_v74.rs"]
pub(crate) mod root_document_v74;

pub fn document_area(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    app.sync_tool_brush();
    let workspace = ui.available_rect_before_wrap();
    documents(app, ui);
    crate::document_window_ui::dock_target(app, ui, workspace);
    crate::layer_transfer::finish(app, ui.ctx());
}

/// Window › Arrange tiles: each document shown with its tile in `rect`, or `None` when the
/// active document fills the area.
pub(crate) fn arranged_cells(app: &PhotocraftApp, rect: Rect) -> Option<Vec<(usize, Rect)>> {
    let idx = app.session.active_index()?;
    let docked: Vec<usize> = (0..app.session.documents().len()).filter(|index| !app.ui.windows.iter().any(|w| w.open && w.contains_document(*index))).collect();
    let n = docked.len();
    if n == 0 {
        return None;
    }
    let start = docked.iter().position(|index| *index == idx).unwrap_or(0);
    let cells = crate::view_cmds::cells(&app.ui.view.arrange, rect, n)?;
    let mut shown: Vec<(usize, Rect)> = docked.iter().cycle().skip(start).take(n).copied().zip(cells).collect();
    shown.sort_by_key(|(d, _)| *d);
    Some(shown)
}

fn documents(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    app.drop_canvas_rect = None;
    app.tab_strip = None;
    retain_gpu_documents(app);
    crate::transform_tool::track_steps(app, ui.ctx());
    let n = app.session.documents().len();
    // Files opening in the background (#210) have tabs before they have documents.
    let root_open = crate::jobs_ui::last_root_open(app);
    let opening = root_open.is_some();
    if !opening && app.ui.chrome.shows_home(n, app.session.prefs().general.auto_show_home_screen) {
        start_screen(app, ui);
        return;
    }
    if n == 0 && !opening {
        // Auto show the Home Screen is off: an empty workspace, like Photoshop.
        paint_dots(ui, ui.available_rect_before_wrap());
        return;
    }
    if !app.ui.view.hides_tabs() || opening {
        app.tab_strip = Some(tabs(app, ui));
        drop_slot_line(app, ui);
    }
    if let Some(job) = app.jobs.focus.or_else(|| (n == 0).then_some(root_open).flatten()) {
        crate::jobs_ui::open_card(app, ui, job);
        return;
    }
    // Editing focus can belong to a floating document while ROOT retains its docked view.
    let Some(idx) = root_document_v74::index(app, ui.ctx()) else {
        paint_dots(ui, ui.available_rect_before_wrap());
        return;
    };
    let rect = ui.available_rect_before_wrap();
    let clicked = ui.rect_contains_pointer(rect) && ui.input(|input| input.pointer.primary_pressed());
    if app.session.active_index() != Some(idx)
        && clicked
        && app.drag.is_none()
        && app.ui.transform.is_none()
        && app.ui.dialogs.is_empty()
        && app.discard.is_none()
        && app.camera_raw.is_none()
    {
        crate::type_tool::commit(app);
        if app.ui.text_edit.is_none() {
            app.session.set_active(idx);
            app.sync_views();
        }
    }
    let primary = app.session.active_index() == Some(idx);
    if primary {
        app.last_canvas_rect = rect;
        app.drop_canvas_rect = Some(rect);
    }
    // Window › Arrange: tiled / n-up layouts show several documents side by side; the active one
    // takes input, a click elsewhere activates that document.
    if let Some(shown) = arranged_cells(app, rect) {
        let t = crate::theme::Tokens::get(ui.ctx());
        let press = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => Some(*pos),
                _ => None,
            })
        });
        for (d, cell) in shown {
            let cell = cell.shrink(1.0);
            let view = app.ui.views[d].clone();
            let active = app.session.active_index() == Some(d);
            let v = canvas_view(app, ui, d, cell, view, active);
            if !active {
                app.ui.views[d] = v;
                // A movement delivered in the same frame as the press must not move
                // ownership to the other tile while the source tool has a gesture.
                if app.drag.is_none() && press.is_some_and(|p| cell.contains(p)) {
                    app.session.set_active(d);
                }
            }
            let stroke = if d == idx { Stroke::new(1.5, t.accent) } else { Stroke::new(1.0, Color32::from_black_alpha(160)) };
            ui.painter().rect_stroke(cell, 0, stroke, egui::StrokeKind::Inside);
        }
        return;
    }
    let view = app.ui.views[idx].clone();
    let view = canvas_view(app, ui, idx, rect, view, primary);
    if !primary && let Some(slot) = app.ui.views.get_mut(idx) {
        *slot = view;
    }
}

/// Maximum document-tab width in logical points, including metadata and the close button.
const DOCUMENT_TAB_MAX_WIDTH: f32 = 280.0;

fn document_tab_ink(ui: &egui::Ui, rect: Rect, t: &crate::theme::Tokens, response: &egui::Response, selected: bool) -> Color32 {
    if t.kind.is_studio() {
        return crate::icons::studio_tab_chrome(ui, rect, t, response, selected, t.text_dim);
    }
    if selected {
        ui.painter().rect_filled(rect, t.radius_sm, t.card);
        ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.card_border), egui::StrokeKind::Inside);
        t.text
    } else {
        if response.hovered() {
            ui.painter().rect_filled(rect, t.radius_sm, t.hover.gamma_multiply(0.5));
        }
        t.text_dim
    }
}

fn document_tab_close(ui: &egui::Ui, tab: Rect, t: &crate::theme::Tokens, id: egui::Id) -> egui::Response {
    let rect = Rect::from_center_size(egui::pos2(tab.right() - 12.0, tab.center().y), egui::vec2(16.0, 16.0));
    let response = ui.interact(rect, id, Sense::click());
    let tint = if t.kind.is_studio() {
        crate::icons::studio_control_chrome(ui, rect, t, &response, false, t.text_dim)
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, t.hover);
        t.text
    } else {
        t.text_faint
    };
    crate::icons::paint(ui, rect, "x", 11.0, tint);
    response
}

/// The tab strip; returns where its document tabs are.
fn tabs(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> TabStrip {
    let t = crate::theme::Tokens::get(ui.ctx());
    if t.pro {
        return pro_tabs(app, ui);
    }
    let active = root_document_v74::index(app, ui.ctx());
    let mut activate = None;
    let mut close = None;
    let mut tab_action = None;
    let tab_count = app.session.documents().len();
    let (mut focus_open, mut cancel_open) = (None, None);
    let focused_open = app.jobs.focus.is_some();
    // Layers dragged over a tab show its document (`layer_transfer`).
    let dragging = crate::layer_transfer::pointer_if_armed(app, ui.ctx());
    let mut drag_over = None;
    let mut drag_start = None;
    let mut doc_tabs = Vec::with_capacity(tab_count);
    let studio = t.kind.is_studio();
    let strip_color = if studio { t.tab_strip } else { t.canvas };
    let meta_color = if studio { t.text_dim } else { t.text_faint };
    let frame = egui::Frame::NONE.fill(strip_color).inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 4 }).show(ui, |ui| {
        if studio {
            ui.set_min_width(ui.available_width());
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, st) in app.session.documents().iter().enumerate() {
                if app.ui.windows.iter().any(|w| w.open && w.contains_document(i)) {
                    continue;
                }
                let sel = Some(i) == active && !focused_open;
                let dirty_g = ui.painter().layout_no_wrap(if st.is_dirty() { " *".into() } else { String::new() }, crate::theme::medium(12.5), t.text);
                let meta = format!("{}/{}", mode_label(&st.doc), st.doc.depth.bits());
                let meta_g = ui.painter().layout_no_wrap(meta, egui::FontId::proportional(10.5), meta_color);
                let name_g = crate::tab_strip::elided(
                    ui,
                    &st.doc.name,
                    crate::theme::medium(12.5),
                    t.text,
                    DOCUMENT_TAB_MAX_WIDTH - meta_g.size().x - dirty_g.size().x - 44.0,
                );
                let name_width = name_g.size().x + dirty_g.size().x;
                let w = name_width + meta_g.size().x + 44.0;
                let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), Sense::click_and_drag());
                if resp.drag_started() {
                    drag_start = Some(i);
                }
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &st.doc.name));
                doc_tabs.push(r);
                let color = document_tab_ink(ui, r, &t, &resp, sel);
                if dragging.is_some_and(|p| r.contains(p)) {
                    drag_over = Some(i);
                    ui.painter().rect_stroke(r, t.radius_sm, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                }
                let ny = r.center().y - name_g.size().y / 2.0;
                ui.painter().galley_with_override_text_color(egui::pos2(r.left() + 10.0, ny), name_g.clone(), color);
                ui.painter().galley_with_override_text_color(egui::pos2(r.left() + 10.0 + name_g.size().x, ny), dirty_g, color);
                ui.painter().galley(egui::pos2(r.left() + 16.0 + name_width, r.center().y - meta_g.size().y / 2.0), meta_g, meta_color);
                let xresp = document_tab_close(ui, r, &t, ui.id().with(("tabx", i)));
                if xresp.clicked() {
                    close = Some(i);
                } else if resp.clicked() {
                    activate = Some(i);
                }
                resp.on_hover_text(&st.doc.name).context_menu(|ui| {
                    tab_action = tab_context_menu(ui, i, tab_count);
                });
            }
            // Files opening in the background: a tab with a progress underline; × cancels.
            for (job, name, frac) in crate::jobs_ui::open_tabs(app) {
                let sel = app.jobs.focus == Some(job);
                let meta_g = ui.painter().layout_no_wrap(format!("{:.0}%", frac * 100.0), egui::FontId::proportional(10.5), meta_color);
                let name_g = crate::tab_strip::elided(ui, &name, crate::theme::medium(12.5), t.text, DOCUMENT_TAB_MAX_WIDTH - meta_g.size().x - 44.0);
                let w = name_g.size().x + meta_g.size().x + 44.0;
                let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), Sense::click());
                let color = document_tab_ink(ui, r, &t, &resp, sel);
                let ny = r.center().y - name_g.size().y / 2.0;
                ui.painter().galley_with_override_text_color(egui::pos2(r.left() + 10.0, ny), name_g.clone(), color);
                ui.painter().galley(egui::pos2(r.left() + 16.0 + name_g.size().x, r.center().y - meta_g.size().y / 2.0), meta_g, meta_color);
                crate::jobs_ui::tab_underline(ui, r, frac, &t);
                let xresp = document_tab_close(ui, r, &t, ui.id().with(("tabjobx", job.0)));
                if xresp.on_hover_text(tl!("Cancel opening")).clicked() {
                    cancel_open = Some(job);
                } else if resp.clicked() {
                    focus_open = Some(job);
                }
                resp.on_hover_text(&name);
            }
        });
    });
    if studio {
        let edge = frame.response.rect;
        ui.painter().line_segment([edge.left_bottom() - egui::vec2(0.0, 0.5), edge.right_bottom() - egui::vec2(0.0, 0.5)], Stroke::new(1.0, t.separator));
    }
    if drag_start.is_some() {
        app.tab_drag = drag_start;
    }
    open_tab_clicks(app, activate, focus_open, cancel_open);
    if let Some(i) = app.tab_drag
        && ui.input(|input| input.pointer.any_released())
    {
        let outside = ui.input(|input| input.pointer.interact_pos()).is_some_and(|p| !frame.response.rect.contains(p));
        app.tab_drag = None;
        if outside {
            if let Some(pointer) = ui.input(|input| input.pointer.interact_pos().or(input.pointer.hover_pos())) {
                crate::document_window_ui::set_initial_position(ui.ctx(), i, pointer);
            }
            let was_active = app.session.active_index() == Some(i);
            crate::view_cmds::float_window(app, i, i);
            if was_active
                && let Some(next) = (0..app.session.documents().len())
                    .find(|candidate| *candidate != i && !app.ui.windows.iter().any(|w| w.open && w.contains_document(*candidate)))
            {
                app.session.set_active(next);
            }
        }
    }
    if let Some(i) = drag_over {
        crate::layer_transfer::over_tab(app, ui.ctx(), i);
    }
    if let Some(i) = close {
        let _ = crate::menus::invoke(app, ui.ctx(), "file.close", json!({"document": i}));
    }
    if let Some((id, params)) = tab_action
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), id, params)
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    TabStrip { rect: frame.response.rect, tabs: doc_tabs }
}

/// All tab actions go through the same guarded File commands as the menu bar, including the
/// unsaved-changes prompt. The clicked tab is explicit even when another document is active.
fn tab_context_items(index: usize, count: usize) -> [(&'static str, &'static str, serde_json::Value, bool); 3] {
    [
        ("Close", "file.close", json!({"document": index}), true),
        ("Close Others", "file.closeOthers", json!({"document": index}), count > 1),
        ("Close All", "file.closeAll", json!({}), true),
    ]
}

fn tab_context_menu(ui: &mut egui::Ui, index: usize, count: usize) -> Option<(&'static str, serde_json::Value)> {
    crate::widgets::menu_scroll(ui, |ui| {
        ui.set_min_width(170.0);
        for (label, id, params, enabled) in tab_context_items(index, count) {
            if ui.add_enabled(enabled, egui::Button::new(tl!(label))).clicked() {
                ui.close();
                return Some((id, params));
            }
        }
        None
    })
}

/// Apply tab-strip clicks: a document tab shows that document, an opening tab its progress, and
/// an opening tab's × cancels the open (closing the half-open tab).
fn open_tab_clicks(
    app: &mut PhotocraftApp,
    activate: Option<usize>,
    focus_open: Option<photocraft_engine::jobs::JobId>,
    cancel_open: Option<photocraft_engine::jobs::JobId>,
) {
    if let Some(i) = activate {
        app.session.set_active(i);
        app.jobs.focus = None;
    }
    if let Some(job) = focus_open {
        app.jobs.focus = Some(job);
    }
    if let Some(job) = cancel_open {
        crate::jobs_ui::cancel(app, job);
    }
}

/// Photoshop document tabs: "name @ 33.3% (RGB/8)" on a dark strip; active tab matches panels.
fn pro_tabs(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> TabStrip {
    let t = crate::theme::Tokens::get(ui.ctx());
    let active = root_document_v74::index(app, ui.ctx()).filter(|_| app.jobs.focus.is_none());
    let (mut activate, mut close) = (None, None);
    let mut tab_action = None;
    let tab_count = app.session.documents().len();
    let dragging = crate::layer_transfer::pointer_if_armed(app, ui.ctx());
    let mut drag_over = None;
    let mut drag_start = None;
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let (strip, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter().rect_filled(strip, 0.0, t.tab_strip);
    let mut x = strip.left();
    let mut doc_tabs = Vec::with_capacity(tab_count);
    for (i, st) in app.session.documents().iter().enumerate() {
        if app.ui.windows.iter().any(|w| w.open && w.contains_document(i)) {
            continue;
        }
        let zoom = app.ui.views.get(i).map_or(100.0, |v| v.zoom * 100.0);
        // Photoshop: "name @ 50% (Layer 1, RGB/8)", "(Layer 1, Layer Mask/8)" when the mask is targeted;
        // the Background layer's name is omitted.
        let active_layer = st.active_layer.and_then(|id| st.doc.layer(id)).filter(|l| !(l.name == "Background" && l.locks.transparency));
        let is_active_doc = app.session.active_index() == Some(i);
        let mask = is_active_doc && app.ui.mask_target && active_layer.is_some_and(|l| l.mask.is_some());
        let model = if mask { tl!("Layer Mask").to_string() } else { mode_label(&st.doc).to_string() };
        let layer = active_layer.map(|l| format!("{}, ", l.name)).unwrap_or_default();
        let title = format!("{} @ {}% ({layer}{model}/{})", st.doc.name, fmt_zoom(zoom), st.doc.depth.bits());
        let dirty = if st.is_dirty() { "*" } else { "" };
        let dirty_g = ui.painter().layout_no_wrap(dirty.into(), egui::FontId::proportional(11.5), t.text);
        let g = crate::tab_strip::elided(ui, &title, egui::FontId::proportional(11.5), t.text, DOCUMENT_TAB_MAX_WIDTH - dirty_g.size().x - 42.0);
        let title = format!("{title}{dirty}");
        let r = Rect::from_min_size(egui::pos2(x, strip.top()), egui::vec2(g.size().x + dirty_g.size().x + 42.0, strip.height()));
        doc_tabs.push(r);
        let resp = ui.interact(r, ui.id().with(("ptab", i)), Sense::click_and_drag());
        if resp.drag_started() {
            drag_start = Some(i);
        }
        let sel = Some(i) == active;
        let fraction = crate::tab_strip::selection(ui, &resp, sel);
        let hovered = if resp.hovered() { t.hover.gamma_multiply(0.35) } else { Color32::TRANSPARENT };
        ui.painter().rect_filled(r, 0.0, crate::tab_strip::blend(hovered, t.chrome, fraction));
        if dragging.is_some_and(|p| r.contains(p)) {
            drag_over = Some(i);
            ui.painter().rect_stroke(r, 0.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        ui.painter().line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0, t.separator));
        let (xr, at) = pro_tab_layout(r, g.size().y, mac);
        let xresp = ui.interact(xr, ui.id().with(("ptabx", i)), Sense::click());
        // Painted: name the tab and its × for accessibility (and so tests and agents can find them).
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &title));
        xresp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tl!("Close")));
        crate::icons::paint(ui, xr, "x", 10.0, if xresp.hovered() { t.text } else { t.text_faint });
        let tint = crate::tab_strip::blend(t.text_faint, t.text, fraction);
        ui.painter().galley_with_override_text_color(at + egui::vec2(g.size().x, 0.0), dirty_g, tint);
        ui.painter().galley_with_override_text_color(at, g, tint);
        if xresp.clicked() {
            close = Some(i);
        } else if resp.clicked() {
            activate = Some(i);
        }
        resp.on_hover_text(&title).context_menu(|ui| {
            tab_action = tab_context_menu(ui, i, tab_count);
        });
        x = r.right();
    }
    // Files opening in the background (#210): "name (Opening… 45%)" with a progress underline.
    let (mut focus_open, mut cancel_open) = (None, None);
    for (job, name, frac) in crate::jobs_ui::open_tabs(app) {
        let title = format!("{name} ({} {:.0}%)", tl!("Opening…"), frac * 100.0);
        let g = crate::tab_strip::elided(ui, &title, egui::FontId::proportional(11.5), t.text, DOCUMENT_TAB_MAX_WIDTH - 42.0);
        let r = Rect::from_min_size(egui::pos2(x, strip.top()), egui::vec2(g.size().x + 42.0, strip.height()));
        let resp = ui.interact(r, ui.id().with(("ptabjob", job.0)), Sense::click());
        let sel = app.jobs.focus == Some(job);
        if sel {
            ui.painter().rect_filled(r, 0.0, t.chrome);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 0.0, t.hover.gamma_multiply(0.35));
        }
        ui.painter().line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0, t.separator));
        crate::jobs_ui::tab_underline(ui, r, frac, &t);
        let (xr, at) = pro_tab_layout(r, g.size().y, mac);
        let xresp = ui.interact(xr, ui.id().with(("ptabjobx", job.0)), Sense::click());
        crate::icons::paint(ui, xr, "x", 10.0, if xresp.hovered() { t.text } else { t.text_faint });
        ui.painter().galley_with_override_text_color(at, g, if sel { t.text } else { t.text_faint });
        if xresp.on_hover_text(tl!("Cancel opening")).clicked() {
            cancel_open = Some(job);
        } else if resp.clicked() {
            focus_open = Some(job);
        }
        resp.on_hover_text(&title);
        x = r.right();
    }
    if drag_start.is_some() {
        app.tab_drag = drag_start;
    }
    open_tab_clicks(app, activate, focus_open, cancel_open);
    if let Some(i) = app.tab_drag
        && ui.input(|input| input.pointer.any_released())
    {
        let outside = ui.input(|input| input.pointer.interact_pos()).is_some_and(|p| !strip.contains(p));
        app.tab_drag = None;
        if outside {
            if let Some(pointer) = ui.input(|input| input.pointer.interact_pos().or(input.pointer.hover_pos())) {
                crate::document_window_ui::set_initial_position(ui.ctx(), i, pointer);
            }
            let was_active = app.session.active_index() == Some(i);
            crate::view_cmds::float_window(app, i, i);
            if was_active
                && let Some(next) = (0..app.session.documents().len())
                    .find(|candidate| *candidate != i && !app.ui.windows.iter().any(|w| w.open && w.contains_document(*candidate)))
            {
                app.session.set_active(next);
            }
        }
    }
    if let Some(i) = drag_over {
        crate::layer_transfer::over_tab(app, ui.ctx(), i);
    }
    if let Some(i) = close {
        let _ = crate::menus::invoke(app, ui.ctx(), "file.close", json!({"document": i}));
    }
    if let Some((id, params)) = tab_action
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), id, params)
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    TabStrip { rect: strip, tabs: doc_tabs }
}

/// Where the document tabs were drawn (opening files' tabs aren't slots): a file dropped on the
/// strip opens at the slot under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct TabStrip {
    pub rect: Rect,
    /// The document tabs, left to right.
    pub tabs: Vec<Rect>,
}

impl TabStrip {
    /// The tab position a drop at `x` opens at: before the first tab whose middle is right of it.
    pub fn slot(&self, x: f32) -> usize {
        self.tabs.iter().filter(|r| r.center().x < x).count()
    }
}

/// While files are dragged over the tab strip, an insertion line where they would open.
fn drop_slot_line(app: &mut PhotocraftApp, ui: &egui::Ui) {
    if ui.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let at = app.services.cursor_pos.as_mut().and_then(|f| f(ui.ctx()));
    let crate::file_open::DropTarget::Tabs(slot) = app.drop_target(ui.ctx(), at) else { return };
    let Some(tabs) = app.tab_strip.as_ref().map(|s| &s.tabs) else { return };
    let Some((r, after)) = tabs.get(slot).map(|r| (*r, false)).or_else(|| tabs.last().map(|r| (*r, true))) else { return };
    crate::widgets::drop_line(ui, r, after, true, &crate::theme::Tokens::get(ui.ctx()));
}

/// A Photoshop-style tab's close button and where its title starts. Photoshop puts the × after the
/// title on Windows (and so Linux) and before it on macOS (#619).
fn pro_tab_layout(tab: Rect, title_height: f32, mac: bool) -> (Rect, egui::Pos2) {
    let (x, title) = if mac { (tab.left() + 13.0, tab.left() + 26.0) } else { (tab.right() - 13.0, tab.left() + 16.0) };
    (Rect::from_center_size(egui::pos2(x, tab.center().y), egui::vec2(14.0, 14.0)), egui::pos2(title, tab.center().y - title_height / 2.0))
}

/// Photoshop-style zoom label: "33.3", "100", "12.5".
pub fn fmt_zoom(pct: f32) -> String {
    if (pct - pct.round()).abs() < 0.05 { format!("{}", pct.round() as i64) } else { format!("{pct:.1}") }
}

/// Repeating dot-grid texture for the canvas surround.
fn dots(ctx: &egui::Context, t: &crate::theme::Tokens) -> Option<egui::TextureId> {
    if t.bevel {
        return None;
    }
    let key = egui::Id::new(("canvas-dots", format!("{:?}", t.kind)));
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return Some(tex.id());
    }
    let n = 22usize;
    let mut px = vec![Color32::TRANSPARENT; n * n];
    for (dx, dy, a) in [(0usize, 0usize, 255u8), (1, 0, 110), (0, 1, 110), (1, 1, 60)] {
        let c = t.canvas_dot;
        px[(n / 2 + dy) * n + n / 2 + dx] = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
    }
    let opts = TextureOptions {
        magnification: egui::TextureFilter::Linear,
        minification: egui::TextureFilter::Linear,
        wrap_mode: egui::TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    let tex = ctx.load_texture("canvas-dots", egui::ColorImage::new([n, n], px), opts);
    let id = tex.id();
    ctx.data_mut(|d| d.insert_temp(key, tex));
    Some(id)
}

fn paint_dots(ui: &egui::Ui, rect: Rect) {
    let t = crate::theme::Tokens::get(ui.ctx());
    if let Some(id) = dots(ui.ctx(), &t) {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(rect.width() / 22.0, rect.height() / 22.0));
        ui.painter_at(rect).image(id, rect, uv, Color32::WHITE);
    }
}

pub fn mode_label(doc: &Document) -> &'static str {
    match doc.mode {
        photocraft_doc::ColorMode::Rgb => "RGB",
        photocraft_doc::ColorMode::Grayscale => "Gray",
        photocraft_doc::ColorMode::Cmyk => "CMYK",
        photocraft_doc::ColorMode::Lab => "Lab",
        photocraft_doc::ColorMode::Indexed => "Indexed",
        photocraft_doc::ColorMode::Bitmap => "Bitmap",
        photocraft_doc::ColorMode::Duotone => "Duotone",
        photocraft_doc::ColorMode::Multichannel => "Multichannel",
    }
}

pub(crate) fn start_screen(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    paint_dots(ui, ui.available_rect_before_wrap());
    crate::home_ui::show(app, ui);
}
/// Lattice size of the canvas display LUT (colour management, Proof Colors, Gamut Warning).
const DISPLAY_LUT: usize = 33;

/// Keep the GPU display LUT under `key` (the document's texture or a preview of it) in step with
/// `doc`'s colour management: document → monitor profile and View › Proof Colors / Gamut
/// Warning (the 32-bit preview is applied by the canvas shader, see [`hdr_preview`]). Returns the canvas `display` mode (0 none — the identity, e.g. sRGB on
/// an sRGB monitor —, 1 LUT, 2 LUT + gamut warning).
fn sync_display_lut(app: &mut PhotocraftApp, doc: &photocraft_doc::Document, key: u64, display: Option<u32>) -> u8 {
    let Some(gpu) = app.gpu.clone() else { return 0 };
    let output = display.unwrap_or(0);
    // Rebuild only when anything feeding the LUT changes.
    let sig = app.session.color.display_signature_for(doc, display);
    if let Some((s, mode)) = gpu.display_lut_signature(key, output)
        && s == sig
    {
        return mode;
    }
    let gamut = app.session.color.proof(doc.id).gamut_warning;
    let mode = match app.session.color.gpu_canvas_lut_for(doc, DISPLAY_LUT, display) {
        Ok(Some(bytes)) => {
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, Some(&bytes));
            if gamut { 2 } else { 1 }
        }
        Ok(None) => {
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, None);
            0
        }
        Err(e) => {
            app.ui.status = format!("Color management: {e}");
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, None);
            0
        }
    };
    gpu.cache_display_lut_signature(key, output, sig, mode);
    mode
}

/// View › 32-bit Preview Options for the GPU canvas shader: (exposure, gamma) when active.
fn hdr_preview(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<[f32; 2]> {
    app.session.color.hdr_preview(doc).map(|h| [h.exposure, h.gamma])
}

fn studio_document_edge(painter: &egui::Painter, xf: &ViewXform, bounds: DRect, rect: Rect, t: &crate::theme::Tokens) {
    let ring = Stroke::new(1.0, t.studio_document_ring());
    if xf.rotation == 0.0 {
        if !t.dark() {
            for (shadow, inset) in crate::theme::STUDIO_DOCUMENT_SHADOWS {
                let contact = rect.shrink(inset);
                if contact.is_positive() {
                    painter.add(shadow.as_shape(contact, 0));
                }
            }
        }
        // Keep the ring outside the document so it cannot tint artwork or its transparency grid.
        painter.rect_stroke(rect, 0.0, ring, egui::StrokeKind::Outside);
    } else {
        let [a, b, c, d] = xf.doc_corners(bounds);
        let dx = (b - a).normalized() * 0.5;
        let dy = (d - a).normalized() * 0.5;
        painter.add(egui::Shape::closed_line(vec![a - dx - dy, b + dx - dy, c + dx + dy, d - dx + dy], ring));
    }
}

/// Draw one canvas view and handle its input. `primary` = editable active document view.
pub fn canvas_view(app: &mut PhotocraftApp, ui: &mut egui::Ui, idx: usize, rect: Rect, mut view: View, primary: bool) -> View {
    let ctx = ui.ctx().clone();
    let full = rect;
    let rect = if primary { crate::rulers::content_rect(app, rect) } else { rect };
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    if app.session.active_index() == Some(idx) {
        cancel_stale_polygon(app);
        let keyboard_available = response.has_focus() || !ctx.egui_wants_keyboard_input();
        if polygon_close::modifier_tap(app, &ctx, primary && ui.is_enabled(), keyboard_available) {
            commit_polygon(app);
            ctx.request_repaint();
        }
    }
    // The display this window is on: its monitor profile (#569). A document window on a display
    // the last reading didn't know asks for a new one.
    let output = crate::monitor_status::view_display(app, &ctx);
    if !primary {
        crate::monitor_status::check_window(app, &ctx);
    }
    let doc = app.session.documents()[idx].doc.clone();
    let size = [doc.size.width, doc.size.height];
    if view.doc_size != size {
        // Like Photoshop: keep the zoom level, re-centre the resized document.
        if view.doc_size != [0, 0] {
            view.center = [size[0] as f32 / 2.0, size[1] as f32 / 2.0];
        }
        view.doc_size = size;
    }
    if view.fit_pending && rect.width() > 50.0 {
        fit_view(&mut view, &doc, rect.size());
    }
    // Preferences › Tools › Overscroll off: clamp before anything is drawn (scrollbars.rs).
    if !app.session.prefs().tools.overscroll && crate::scrollbars::clamp_view(&mut view, rect.size(), app.ui.view.flip_horizontal) {
        ctx.request_repaint();
    }
    let flip = app.ui.view.flip_horizontal;
    let xf = ViewXform { rotation: view.rotation, rect, zoom: view.zoom, center: view.center, flip };
    let pixel_grid = app.ui.view.shows(app.ui.view.show.pixel_grid);
    let painter = ui.painter_at(rect);
    crate::layer_transfer::cancel_canvas_move(app, &ctx, doc.id);

    match crate::prefs_ui::pasteboard_color(app) {
        Some(c) => {
            ui.painter_at(rect).rect_filled(rect, 0.0, c);
        }
        None => paint_dots(ui, rect),
    }
    let border = app.session.prefs().interface.canvas_border;
    let drop_shadow = border == photocraft_engine::prefs::CanvasBorder::DropShadow;
    let t = crate::theme::Tokens::get(&ctx);
    let studio = t.kind.is_studio();
    // Drop shadow, checkerboard, document image.
    let img_rect = xf.doc_rect(doc.bounds());
    if studio && drop_shadow && img_rect.is_positive() && !doc.has_artboards() {
        studio_document_edge(&painter, &xf, doc.bounds(), img_rect, &t);
    }
    let legacy_shadow = !studio && !t.bevel && drop_shadow;
    // Live adjustment previews on big documents use a downsampled proxy (see proxy.rs).
    let mut on_gpu = false;
    let mut direct_gpu = false;
    // A flipped view draws through the CPU path (the GPU canvas shader has no mirroring).
    if app.gpu.is_some()
        && !flip
        && let Some((k, key)) = ensure_adjust_proxy(app, idx, view.zoom * ctx.pixels_per_point())
            .or_else(|| ensure_filter_preview(app, idx))
            .or_else(|| ensure_proxy_preview(app, idx))
    {
        on_gpu = true;
        let params = crate::gpu_canvas::ViewParams {
            rotation: view.rotation,
            doc: key,
            doc_size: [doc.size.width.div_ceil(k), doc.size.height.div_ceil(k)],
            zoom: view.zoom * k as f32,
            center: [view.center[0] / k as f32, view.center[1] / k as f32],
            shadow: legacy_shadow && !t.pro,
            pixel_grid: false,
            view_key: egui::Id::new(("pc-canvas-proxy", ctx.viewport_id(), idx)).value(),
            display: sync_display_lut(app, &doc, key, output),
            output: output.unwrap_or(0),
            hdr: hdr_preview(app, &doc),
        };
        crate::gpu_canvas::GpuCanvas::paint(&painter, rect, params);
    } else if !flip && ensure_gpu(app, idx, visible_doc_rect(&xf)) {
        on_gpu = true;
        direct_gpu = true;
        app.perf.gpu = true;
        // Shadow, checkerboard, document and pixel grid in one custom shader (gpu_canvas.rs).
        let params = crate::gpu_canvas::ViewParams {
            rotation: view.rotation,
            doc: doc.id.0,
            doc_size: [doc.size.width, doc.size.height],
            zoom: view.zoom,
            center: view.center,
            shadow: legacy_shadow && !t.pro,
            pixel_grid,
            view_key: egui::Id::new(("pc-canvas", ctx.viewport_id(), idx)).value(),
            display: sync_display_lut(app, &doc, doc.id.0, output),
            output: output.unwrap_or(0),
            hdr: hdr_preview(app, &doc),
        };
        crate::gpu_canvas::GpuCanvas::paint(&painter, rect, params);
    } else {
        if legacy_shadow && view.rotation == 0.0 {
            painter.add(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(150) }.as_shape(img_rect, 0));
        }
        match app.session.prefs().transparency_and_gamut.square() {
            Some(square) => {
                let checker_id = checker(app, &ctx);
                let tiles = vec2(doc.size.width as f32, doc.size.height as f32) * view.zoom / (2.0 * square);
                crate::rotate_view::image(&painter, &xf, doc.bounds(), checker_id, Rect::from_min_max(Pos2::ZERO, pos2(tiles.x, tiles.y)));
            }
            None => {
                painter.add(egui::Shape::convex_polygon(xf.doc_corners(doc.bounds()).to_vec(), Color32::WHITE, Stroke::NONE));
            }
        }
        if let Some((tex, _scale)) = ensure_texture(app, &ctx, idx, output) {
            crate::rotate_view::image(&painter, &xf, doc.bounds(), tex, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        }
    }
    // Channels panel: alpha / Quick Mask overlays and single-channel views (channel_view.rs).
    if let Some(tex) = crate::channel_view::ensure(app, &ctx, idx) {
        crate::rotate_view::image(&painter, &xf, doc.bounds(), tex, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
    }
    // Artboards: pasteboard between the boards, outlines and names (artboard_ui.rs).
    if doc.has_artboards() {
        let t = crate::theme::Tokens::get(&ctx);
        let pasteboard = crate::prefs_ui::pasteboard_color(app);
        if view.rotation != 0.0 {
            crate::artboard_ui::draw_pasteboard(&painter, &xf, &doc, pasteboard.unwrap_or(t.canvas));
        } else {
            let dot_tex = dots(&ctx, &t);
            for r in crate::artboard_ui::pasteboard_rects(&xf, &doc) {
                let r = r.intersect(rect);
                if !r.is_positive() {
                    continue;
                }
                match pasteboard {
                    Some(c) => {
                        painter.rect_filled(r, 0.0, c);
                    }
                    None => {
                        painter.rect_filled(r, 0.0, t.canvas);
                        if let Some(id) = dot_tex {
                            // Same phase as the dots around the document.
                            let uv = Rect::from_min_max(((r.min - rect.min) / 22.0).to_pos2(), ((r.max - rect.min) / 22.0).to_pos2());
                            painter.image(id, r, uv, Color32::WHITE);
                        }
                    }
                }
            }
        }
        if primary {
            crate::artboard_ui::draw_frames(app, &painter, &xf);
        }
    }

    // Pixel grid at high zoom (the GPU path draws its own).
    if !on_gpu && pixel_grid && view.zoom >= 12.0 {
        let (a, b) = xf.visible_bounds();
        let grid = Stroke::new(1.0, Color32::from_white_alpha(40));
        for x in (a[0].floor().max(0.0) as i32)..=(b[0].ceil().min(doc.size.width as f64) as i32) {
            painter.line_segment([xf.to_screen(x as f32, 0.0), xf.to_screen(x as f32, doc.size.height as f32)], grid);
        }
        for y in (a[1].floor().max(0.0) as i32)..=(b[1].ceil().min(doc.size.height as f64) as i32) {
            painter.line_segment([xf.to_screen(0.0, y as f32), xf.to_screen(doc.size.width as f32, y as f32)], grid);
        }
    }

    // Passive/modal views have no editing pass below. Editable views draw layer edges
    // after Auto-Select and movement, using the same frame's current target and offset.
    if !primary || !app.ui.dialogs.is_empty() {
        move_outline_v75::draw_layer_edges(app, &painter, &xf, idx, false);
    }

    // Selection outline: true boundary, animated marching ants (cached per revision).
    if let Some(sel) = doc.selection.as_ref().filter(|_| app.ui.view.shows(app.ui.view.show.selection_edges) && !polygon_replaces_selection(app)) {
        // Trace at display resolution over the visible part only; key by the mask's tile identity
        // (not the document revision) so unrelated edits don't re-trace it.
        let step = (1.0 / view.zoom.max(1e-3)).log2().floor().exp2().clamp(1.0, 64.0) as u32;
        let (tl, br) = xf.visible_bounds();
        let q = 256 * step as i32; // quantise the region so small pans reuse the cache
        let vis = photocraft_geom::Rect::new(
            (tl[0].floor() as i32).div_euclid(q) * q - q,
            (tl[1].floor() as i32).div_euclid(q) * q - q,
            ((br[0].ceil() as i32).div_euclid(q) + 2) * q,
            ((br[1].ceil() as i32).div_euclid(q) + 2) * q,
        );
        let key = crate::surface_fingerprint(sel)
            ^ (step as u64) << 56
            ^ doc.id.0.rotate_left(17)
            ^ (vis.x0 as u64) << 8
            ^ (vis.y0 as u64) << 24
            ^ (vis.x1 as u64) << 36
            ^ (vis.y1 as u64) << 48;
        let fresh = matches!(&app.outline_cache, Some((d, k, _)) if *d == doc.id && *k == key);
        if !fresh {
            let t0 = crate::gpu_canvas::now_ms();
            let b = app.cached_bounds(u64::MAX - doc.id.0, sel).intersect(&vis);
            let segs = crate::outline::outline_scaled(sel, b, step);
            app.perf.span("outline", crate::gpu_canvas::now_ms() - t0);
            app.outline_cache = Some((doc.id, key, std::sync::Arc::new(segs)));
        }
        if let Some((_, _, segs)) = &app.outline_cache {
            let time = ui.input(|i| i.time);
            // A floating piece (and a selection being dragged) draws its ants where it is shown.
            let mut shown = xf;
            if let Some((dx, dy)) = selection_shown_offset(app) {
                shown.center = [xf.center[0] - dx as f32, xf.center[1] - dy as f32];
            }
            marching_ants_segments(&painter, &shown, segs, time);
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    // Under an open dialog the canvas widget is inert, but the image still pans and zooms.
    let under_dialog = !app.ui.dialogs.is_empty();
    let dialog_canvas = under_dialog && primary && crate::dialogs::canvas_input_allowed(app, &ctx);
    let free_hover = dialog_canvas && crate::dialogs::free_pointer_over(&ctx, rect).is_some();
    // Navigation (wheel_nav.rs): scroll pans; pinch, ⌘-scroll and ⌥-scroll zoom around the pointer.
    let controls = &app.session.prefs().enhanced_controls;
    let wheel = crate::wheel_nav::read_with_preferences(&ctx, app.session.prefs().general.zoom_with_scroll_wheel, controls);
    let gesture_rotation = crate::wheel_nav::rotation(&ctx, controls);
    // Native document windows use the canvas up to the surrounding window frame, without
    // internal scrollbar tracks. Keep the docked workspace bars and all wheel/Hand navigation.
    let show_bars = ctx.viewport_id() == egui::ViewportId::ROOT;
    let bars_key = egui::Id::new(("pc-canvas", ctx.viewport_id(), idx));
    // A docked view's old hover/drag must not leak into another viewport of the same document.
    let bars_id = bars_key.with("bars-hover");
    let over_bars = show_bars && ctx.data(|d| d.get_temp::<bool>(bars_id)).unwrap_or(false);
    if (!under_dialog || dialog_canvas) && (response.hovered() || free_hover || over_bars) {
        let pointer = ui.input(|i| i.pointer.hover_pos());
        match (wheel, pointer) {
            (Some(crate::wheel_nav::Wheel::Zoom(f)), Some(p)) => {
                let nz = (view.zoom * f).clamp(0.01, 64.0);
                zoom_about(&mut view, &xf, p, nz);
            }
            (Some(crate::wheel_nav::Wheel::Pan(scroll)), _) => {
                let d = xf.screen_delta_to_doc(scroll);
                view.center[0] -= d.x;
                view.center[1] -= d.y;
            }
            _ => {}
        }
        if gesture_rotation != 0.0 {
            view.rotation = (view.rotation + gesture_rotation.to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
            view.fit_pending = false;
            if app.ui.rotate_all_windows {
                for v in &mut app.ui.views {
                    v.rotation = view.rotation;
                }
                for w in &mut app.ui.windows {
                    w.view.rotation = view.rotation;
                }
            }
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    if under_dialog {
        // This is intentionally separate from the editing-tool pipeline below.
        // Native HWND input is enabled only so forms can navigate/sample the
        // active image; it must never start a brush stroke or edit a layer.
        if dialog_canvas {
            let picking = crate::color_picker_ui::top(app).is_some();
            let hand = app.ui.tool == Tool::Hand && !picking;
            let space_pan = ctx.input(|input| input.key_down(egui::Key::Space));
            if let Some(delta) = crate::dialogs::pan_delta(&ctx, rect, hand) {
                let delta = xf.screen_delta_to_doc(delta);
                view.center[0] -= delta.x;
                view.center[1] -= delta.y;
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if free_hover && (space_pan || hand) {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
            } else if picking && let Some(point) = crate::dialogs::free_pointer_over(&ctx, rect) {
                if app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise {
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                } else {
                    crate::icons::cursor(&ctx, "pipette", point, vec2(2.0, 22.0) / 24.0, 20.0);
                    ctx.set_cursor_icon(if ctx.output(|output| output.cursor_image.is_some()) { egui::CursorIcon::Crosshair } else { egui::CursorIcon::None });
                }
                if let Some(point) = crate::dialogs::free_press(&ctx, rect) {
                    let point = xf.to_doc(point);
                    crate::color_picker_ui::sample_at(app, point[0], point[1]);
                    if let Some(dialog) = crate::dialogs::native_dialog_viewport(app) {
                        ctx.request_repaint_of(dialog);
                    }
                }
            }
        }
        if app.ui.extras.grid && app.ui.view.extras {
            crate::rulers::draw_grid(app, &painter, &xf, &doc);
        }
        if app.ui.view.shows(app.ui.view.show.canvas_guides) {
            crate::rulers::draw_guides(app, &painter, &xf, &doc);
        }
        if border == photocraft_engine::prefs::CanvasBorder::Line {
            painter.rect_stroke(img_rect, 0.0, Stroke::new(1.0, Color32::from_gray(20)), egui::StrokeKind::Outside);
        }
        let over_bars = show_bars && crate::scrollbars::show(ui, rect, &mut view, flip, bars_key);
        ctx.data_mut(|data| data.insert_temp(bars_id, over_bars));
        if primary && app.ui.extras.rulers {
            // Rulers remain visible, but creating or moving guides is an edit.
            ui.add_enabled_ui(false, |ui| crate::rulers::draw_rulers(app, ui, full, &xf));
        }
        if primary {
            app.hover_doc = crate::dialogs::free_pointer_over(&ctx, rect).map(|point| xf.to_doc(point));
            app.ui.views[idx] = view.clone();
        }
        return view;
    }

    crate::layer_transfer::record_canvas(app, ui, doc.id, xf);
    // Passive windows must not alter shared tool/pen/gesture state for the active document.
    if !primary {
        // Alt is already meaningful over the document the next click can activate.
        // Show its tool cursor without changing the Layers panel or sampling the old document.
        if app.drag.is_none()
            && app.ui.transform.is_none()
            && app.brush_resize.is_none()
            && !crate::hold_keys::keyboard_protected(app, &ctx)
            && crate::hold_keys::held_tool(app, &ctx).is_none()
            && !ui.input(|i| i.pointer.middle_down())
            && alt_sample_tool(app.ui.tool)
            && let Some(p) = response.hover_pos()
            && alt_samples(app.ui.tool, crate::hold_keys::eyedropper_hover_modifiers(app, &ctx, ui.input(|i| i.modifiers)))
        {
            let icon = tool_glyph_cursor(&ctx, Tool::Eyedropper, p);
            ctx.set_cursor_icon(if ctx.output(|o| o.cursor_image.is_some()) { egui::CursorIcon::Crosshair } else { icon });
        }
        crate::rotate_view::input(app, &response, &xf, idx, &mut view, app.ui.tool == Tool::RotateView && !under_dialog);
        if app.ui.tool == Tool::Hand && response.dragged() {
            let delta = xf.screen_delta_to_doc(response.drag_delta());
            view.center[0] -= delta.x;
            view.center[1] -= delta.y;
            // A detached viewport is event driven. Keep it repainting while the pointer is held
            // so a pen/mouse drag does not wait for an unrelated OS event to display the next pan.
            ctx.request_repaint();
        }
        let over_bars = show_bars && crate::scrollbars::show(ui, rect, &mut view, flip, bars_key);
        ctx.data_mut(|d| d.insert_temp(bars_id, over_bars));
        return view;
    }

    crate::panel_workspace::native::return_focus_on_canvas_hover(app, &response);

    // Pen pressure/tilt for this frame's tool events (mouse = 1.0), unless Preferences › Tools ›
    // Use Tablet Pressure is off; the pen's eraser end selects the Eraser.
    app.stylus.use_pressure = app.session.prefs().tools.use_tablet_pressure;
    app.stylus.update_for_frame(&ctx, &ui.input(|i| i.events.clone()));
    crate::stylus::Stylus::sync_eraser_tool(app);
    // A Magnetic Lasso border left behind by a tool or document switch is dropped.
    crate::magnetic_lasso_ui::frame(app);
    // Held keys (hold_keys.rs): Space repositions a crop frame, marquee, lasso or shape being
    // drawn; otherwise Space is the Hand and ⌘Space / ⌘⌥Space the Zoom tool while held.
    let reposition = crate::hold_keys::reposition_held(app, &ctx);
    crate::crop_ui::set_space(app, reposition);
    crate::crop_ui::ensure_frame(app);
    let mut drawing = crate::crop_ui::active(app);
    if let Some(d) = app.drag.as_mut().filter(|d| crate::hold_keys::repositions(d.tool)) {
        d.reposition = reposition;
        drawing = true;
    }
    let temporary = crate::hold_keys::for_frame(app, &ctx, drawing);
    let middle = ui.input(|i| i.pointer.middle_down());
    let transform_pointer = crate::transform_tool::owns_canvas_pointer(app, &ctx, temporary, middle);
    let tool = match temporary {
        _ if transform_pointer => Tool::Move,
        Some(t) => t.tool(),
        None if middle => Tool::Hand,
        None => app.ui.tool,
    };
    // Zoom direction: the temporary zoom key decides, else ⌥ (Zoom tool).
    let zoom_out = |alt: bool| match temporary {
        Some(crate::hold_keys::Temporary::ZoomOut) => true,
        Some(crate::hold_keys::Temporary::ZoomIn) => false,
        _ => alt,
    };

    crate::rotate_view::input(app, &response, &xf, idx, &mut view, tool == Tool::RotateView && !under_dialog);
    if tool == Tool::Hand && response.dragged() {
        let d = xf.screen_delta_to_doc(response.drag_delta());
        view.center[0] -= d.x;
        view.center[1] -= d.y;
    } else if primary && tool != Tool::RotateView {
        let mods = ui.input(|i| i.modifiers);
        let pixels_per_point = ctx.pixels_per_point();
        // Tools follow the left button; the right one opens the Brush Preset picker or erases
        // (Preferences › Tools, `paint_mouse`).
        crate::paint_mouse::sync_tool_smoothing(app);
        let mut buttons = crate::paint_mouse::canvas_buttons(app, &response, tool);
        // Right-click while transforming: switch the box's mode (Free Transform, Scale, Rotate,
        // Skew, Distort, Perspective).
        let transforming = app.ui.transform.as_ref().is_some_and(|t| t.warp.is_none());
        if response.secondary_clicked()
            && transforming
            && let Some(p) = response.interact_pointer_pos()
        {
            crate::canvas_tool_menu::open_transform(app, [p.x, p.y]);
        }
        if tool == Tool::Lasso {
            crate::lasso_ui::canvas_input(app, &ctx, &xf, &response);
            (buttons.started, buttons.dragged, buttons.stopped, buttons.clicked) = (false, false, false, false);
        }
        // Right-click with the Move tool, or ⌘/Ctrl+right-click: the layers under the pointer.
        if response.secondary_clicked()
            && !transforming
            && crate::layer_pick_ui::is_gesture(tool, mods)
            && let Some(p) = response.interact_pointer_pos()
        {
            let d = xf.to_doc(p);
            app.ui.canvas_tool_menu = None;
            crate::layer_pick_ui::open(app, [p.x, p.y], d[0], d[1]);
        }
        if !transforming
            && tool != Tool::Pen
            && crate::canvas_tool_menu::applies(tool)
            && let Some((p, press_mods)) = selection_context_press(&response)
            && !crate::layer_pick_ui::is_gesture(tool, press_mods)
        {
            crate::canvas_tool_menu::open_selection_on_press(app, &ctx, tool, p);
        }
        if response.secondary_clicked()
            && !transforming
            && tool == Tool::Pen
            && !crate::layer_pick_ui::is_gesture(tool, mods)
            && let Some(p) = response.interact_pointer_pos()
        {
            crate::canvas_tool_menu::open(app, tool, [p.x, p.y]);
        }
        // The (temporary) Hand pans above; its gestures never reach the tool underneath.
        if tool == Tool::Hand {
            (buttons.started, buttons.dragged, buttons.stopped) = (false, false, false);
        }
        // Zoom tool drags: scrubby zoom or a zoom rectangle (zoom_tool.rs); clicks step below.
        if tool == Tool::Zoom && crate::zoom_tool::drag(app, &ctx, &mut view, &xf, &buttons, response.interact_pointer_pos()) {
            (buttons.started, buttons.dragged, buttons.stopped) = (false, false, false);
        }
        // A drag is only recognised once the pointer has moved past egui's click distance: the
        // gesture starts where the button went down, not where it is now (#123).
        let gesture_frame = buttons.started || buttons.dragged || buttons.stopped || buttons.clicked;
        let gesture_active_before = app.drag.is_some();
        let recover_eyedropper = alt_sample_tool(tool) && app.ui.transform.is_none() && !crate::hold_keys::keyboard_protected(app, &ctx);
        let primary_press = crate::hold_keys::canvas_primary_press_modifiers(
            app,
            &response,
            (doc.id, tool),
            matches!(tool, Tool::Move | Tool::PolygonLasso) || alt_sample_tool(tool),
            recover_eyedropper,
        );
        let raw_alt_move = if tool == Tool::Move && !buttons.started {
            crate::layer_transfer::canvas_move_press(app, &response).filter(|(p, _)| {
                let [x, y] = xf.to_doc(*p);
                crate::rulers::guide_at(app, x, y).is_none()
                    && !transform_controls_rect_for(app, &xf, tool).is_some_and(|r| transform_controls_hit(r, unrotate_screen_point(&xf, *p)))
            })
        } else {
            None
        };
        let drag_start = raw_alt_move.map(|(p, modifiers)| (p, Some(modifiers))).or_else(|| {
            if !buttons.started {
                return None;
            }
            let p = ui.input(|i| i.pointer.press_origin()).filter(|p| rect.contains(*p)).or(response.interact_pointer_pos())?;
            Some((p, primary_press.filter(|_| response.drag_started_by(PointerButton::Primary))))
        });
        if !crate::move_mods::duplicate_deferred(app)
            && let Some((p, press)) = drag_start
        {
            if tool == Tool::Move && app.ui.transform.is_none() {
                begin_transform_controls_at(app, &ctx, &xf, p);
            }
            let pressure = ui.input(|i| pointer_start_pressure(&i.events, p, app.stylus.pressure_at_press(p), app.stylus.use_pressure));
            let start_mods = if tool == Tool::Move { press.unwrap_or(mods) } else { sampling_start_modifiers(app, tool, press, mods) };
            let d = xf.selection_input_point(app, p, tool, pixels_per_point, Some(start_mods));
            tool_event_for_canvas(app, ToolEvent::Down { x: d[0], y: d[1], pressure }, start_mods, tool, temporary == Some(crate::hold_keys::Temporary::Move));
            crate::layer_transfer::arm_canvas_move(app, &ctx, doc.id);
        }
        // Native capture sends the release to the source HWND even when the pointer
        // is over another viewport. Prefer its event position to egui's hover state.
        let move_release = if crate::move_mods::duplicate_deferred(app) {
            ui.input(|input| {
                input.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => Some(*pos),
                    _ => None,
                })
            })
        } else {
            None
        };
        let transferred = (buttons.stopped || move_release.is_some())
            && crate::layer_transfer::release_canvas_move(app, &ctx, doc.id, move_release.or_else(|| response.interact_pointer_pos()));
        if transferred {
            let backend = if on_gpu { direct_gpu.then_some(true) } else { Some(false) };
            refresh_after_canvas_input(app, &ctx, idx, &doc, &xf, output, backend);
            return view;
        }
        if buttons.dragged || buttons.stopped {
            // Feed every pointer move the OS delivered this frame, not just the latest position, so
            // a fast stroke is sampled densely and renders as a smooth curve instead of a coarse
            // polyline. egui-winit pushes one `PointerMoved` per `CursorMoved`, and they accumulate
            // while a frame is slow, so reading them all recovers the moves a per-frame
            // `interact_pointer_pos()` would drop. Only freehand tools take the whole batch; the
            // rest follow the pointer's latest position. The moves are bounded to the gesture's own
            // press..release interval (`pointer_moves`), so the start and stop frames keep their
            // valid samples without leaking a move from outside the gesture.
            let events = ui.input(|i| i.events.clone());
            let button = if response.dragged_by(PointerButton::Secondary)
                || response.drag_started_by(PointerButton::Secondary)
                || response.drag_stopped_by(PointerButton::Secondary)
            {
                PointerButton::Secondary
            } else {
                PointerButton::Primary
            };
            let press_this_frame = events.iter().any(|e| matches!(e, egui::Event::PointerButton { button: b, pressed: true, .. } if *b == button));
            let down_at_start = !press_this_frame && (gesture_active_before || buttons.started);
            let mut positions = if freehand_tool(tool) {
                pointer_moves(&events, button, down_at_start)
            } else if buttons.dragged {
                response.interact_pointer_pos().into_iter().collect()
            } else {
                Vec::new()
            };
            // A frame with no raw move still tracks a held gesture (a still pointer, a modifier
            // change): fall back to the latest position, as the old code always did.
            if positions.is_empty()
                && buttons.dragged
                && let Some(p) = response.interact_pointer_pos()
            {
                positions.push(p);
            }
            // Alt sampling observes the newest color, never a stroke through intermediate pixels.
            // Coalesce every temporary eyedropper (not only Mixer Brush), so input bursts don't
            // composite and journal each old position before the current one. Ordinary painting
            // still replays every raw sample with its pressure and original order.
            if app.alt_sampling
                && let Some(last) = positions.last().copied()
            {
                positions.clear();
                positions.push(last);
            }
            app.defer_live_stroke = true;
            let samples = pointer_pressures(&events, button, down_at_start, app.stylus.pressure(), app.stylus.use_pressure);
            // `pointer_moves` removes consecutive duplicate positions, while pressure events
            // remain one-for-one so a pen's force changes are still observed. Index the latest
            // force by position instead of consuming a positional iterator that would drift
            // after a duplicate was removed.
            let mut pressure_by_pos = std::collections::HashMap::with_capacity(samples.len());
            for (pos, pressure) in samples {
                pressure_by_pos.insert((pos.x.to_bits(), pos.y.to_bits()), pressure);
            }
            for p in positions {
                let d = xf.selection_input_point(app, p, tool, pixels_per_point, None);
                let pressure = pressure_by_pos.get(&(p.x.to_bits(), p.y.to_bits())).copied().unwrap_or_else(|| app.stylus.pressure());
                tool_event_for_canvas(app, ToolEvent::Move { x: d[0], y: d[1], pressure }, mods, tool, temporary == Some(crate::hold_keys::Temporary::Move));
            }
            app.defer_live_stroke = false;
            // One live-stroke update for the whole frame, not one per recovered sample.
            feed_live_stroke(app);
            crate::magnetic_lasso_ui::flush(app);
            // Floating viewports may not get another wake-up after a tablet sample has been
            // consumed. Explicitly schedule the next frame while a gesture is alive so the live
            // stroke follows the pen at the display rate instead of in bursts.
            ctx.request_repaint();
        }
        if buttons.stopped || move_release.is_some() {
            let p = move_release
                .or_else(|| response.interact_pointer_pos())
                .map(|p| xf.selection_input_point(app, p, tool, pixels_per_point, None))
                .or_else(|| app.drag.as_ref().and_then(|d| d.points.last().map(|q| [q[0], q[1]])));
            if let Some(d) = p {
                tool_event_for_canvas(app, ToolEvent::Up { x: d[0], y: d[1] }, mods, tool, temporary == Some(crate::hold_keys::Temporary::Move));
            }
        }
        if buttons.clicked
            && move_release.is_none()
            && let Some(p) = response.interact_pointer_pos()
        {
            let click_button = if app.secondary_erase { PointerButton::Secondary } else { PointerButton::Primary };
            let click_mods = ui.input(|i| pointer_button_modifiers(&i.events, click_button)).unwrap_or(mods);
            let click_mods = match (click_button, tool) {
                (PointerButton::Primary, Tool::PolygonLasso) => primary_press.unwrap_or(click_mods),
                (PointerButton::Primary, _) => sampling_start_modifiers(app, tool, primary_press, click_mods),
                _ => click_mods,
            };
            let d = xf.selection_input_point(app, p, tool, pixels_per_point, Some(click_mods));
            match tool {
                Tool::Zoom => {
                    let nz = zoom_step(view.zoom, if zoom_out(click_mods.alt) { -1 } else { 1 });
                    if app.session.prefs().tools.zoom_clicked_point_to_center {
                        crate::zoom_tool::anchor_view(&mut view, &xf, xf.rect.center(), d, nz);
                    } else {
                        zoom_about(&mut view, &xf, p, nz);
                    }
                }
                // A click with the (temporary) Hand does nothing, never the tool underneath.
                Tool::Hand => {}
                // Double-clicking closes the polygonal lasso: the first click placed the last
                // vertex (or already closed it), so the second never starts a new polygon. egui
                // reports it as a triple click when a vertex went down shortly before.
                Tool::PolygonLasso if !polygon_close::only_control(click_mods) && (response.double_clicked() || response.triple_clicked()) => {
                    commit_polygon(app);
                }
                // The same for the Magnetic Lasso: along the edges, or straight with ⌥.
                Tool::MagneticLasso if response.double_clicked() || response.triple_clicked() => crate::magnetic_lasso_ui::close(app, mods.alt),
                _ => {
                    if tool == Tool::Move && app.ui.transform.is_none() {
                        begin_transform_controls_at(app, &ctx, &xf, p);
                    }
                    let pressure = ui.input(|i| pointer_start_pressure(&i.events, p, app.stylus.pressure_at_press(p), app.stylus.use_pressure));
                    tool_event_for_canvas(
                        app,
                        ToolEvent::Down { x: d[0], y: d[1], pressure },
                        click_mods,
                        tool,
                        temporary == Some(crate::hold_keys::Temporary::Move),
                    );
                    tool_event_for_canvas(app, ToolEvent::Up { x: d[0], y: d[1] }, click_mods, tool, temporary == Some(crate::hold_keys::Temporary::Move));
                }
            }
        }
        // Magnetic Lasso: between clicks the border follows the pointer with the button up.
        if tool == Tool::MagneticLasso && app.ui.magnetic.active() && !(buttons.started || buttons.dragged || buttons.stopped) && response.hovered() {
            let moves: Vec<Pos2> = ui.input(|i| i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).collect());
            app.defer_live_stroke = true;
            for p in moves.into_iter().filter(|p| rect.contains(*p)) {
                let d = xf.to_doc(p);
                tool_event_for_canvas(
                    app,
                    ToolEvent::Move { x: d[0], y: d[1], pressure: app.stylus.pressure() },
                    mods,
                    tool,
                    temporary == Some(crate::hold_keys::Temporary::Move),
                );
            }
            app.defer_live_stroke = false;
            crate::magnetic_lasso_ui::flush(app);
        }
        if app.ui.transform.is_some() && response.double_clicked() {
            crate::transform_tool::commit(app);
        }
        if tool.is_type() && response.double_clicked() {
            crate::type_tool::select_word(app);
        }
        if gesture_frame {
            // The existing ensure functions compare their revision/preview keys before doing
            // uploads. Let them resolve the preview once rather than hashing long Mixer/Smudge
            // strokes in separate before/after checks as well as in the refresh itself.
            let backend = if on_gpu { direct_gpu.then_some(true) } else { Some(false) };
            refresh_after_canvas_input(app, &ctx, idx, &doc, &xf, output, backend);
        }
        if app.ui.extras.grid && app.ui.view.extras {
            crate::rulers::draw_grid(app, &painter, &xf, &doc);
        }
        if app.ui.view.shows(app.ui.view.show.canvas_guides) {
            crate::rulers::draw_guides(app, &painter, &xf, &doc);
        }
        draw_drag_preview(app, &painter, &xf);
        crate::zoom_tool::draw(&ctx, &painter);
        let resizing = crate::brush_resize::draw(app, &painter, &xf);
        draw_transform_controls(app, &painter, &xf);
        crate::paint_mouse::show_picker(app, &ctx);
        crate::layer_pick_ui::show(app, &ctx);
        crate::canvas_tool_menu::show(app, &ctx);
        crate::snap_ui::draw(app, &painter, &xf);
        if border == photocraft_engine::prefs::CanvasBorder::Line {
            painter.rect_stroke(img_rect, 0.0, Stroke::new(1.0, Color32::from_gray(20)), egui::StrokeKind::Outside);
        }
        crate::type_tool::draw_overlay(app, &painter, &xf);
        crate::transform_tool::draw_overlay(app, &painter, &xf);
        crate::distort_ui::draw_overlay(app, &painter, &xf);
        crate::retouch_ui::draw_source_marker(app, &painter, &xf);
        crate::vector_ui::draw_overlay(app, &painter, &xf, &doc);
        crate::analysis_ui::draw_overlay(app, &painter, &xf);
        crate::gradient_ui::draw_overlay(app, &painter, &xf);
        crate::slice_ui::draw_overlay(app, &painter, &xf);
        // Tool cursors (Photoshop-style).
        let guide_hover = response.hover_pos().filter(|_| tool == Tool::Move && !transform_pointer).and_then(|p| {
            let d = xf.to_doc(p);
            crate::rulers::guide_at(app, d[0], d[1])
        });
        // Newly opened context areas can cover the canvas before its Response
        // hover state catches up. Respect their current rectangles on that pass.
        let over_menu = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| {
            [
                (app.ui.layer_menu.is_some(), "canvas-layer-menu"),
                (app.ui.canvas_tool_menu.is_some(), "canvas-selection-menu"),
                (ctx.embed_viewports() && app.ui.brush_picker.is_some(), "canvas-brush-picker"),
            ]
            .into_iter()
            .any(|(open, name)| open && ctx.memory(|m| m.area_rect(egui::Id::new(name))).is_some_and(|r| r.contains(p)))
        });
        if over_menu {
            ctx.set_cursor_image(None);
            ctx.set_cursor_icon(egui::CursorIcon::Default);
        } else if let Some((vertical, _)) = guide_hover {
            ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        } else if let Some(c) =
            response.hover_pos().filter(|_| transform_pointer).and_then(|p| crate::transform_tool::cursor(app, &ctx, &xf, p, ui.input(|i| i.modifiers.alt)))
        {
            ui.ctx().set_cursor_icon(c);
        } else if let Some(c) = response.hover_pos().filter(|_| tool == Tool::Crop).and_then(|p| crate::crop_ui::cursor(app, xf.to_doc(p))) {
            ui.ctx().set_cursor_icon(c);
        } else if app.drag.as_ref().is_some_and(|d| d.sel_move.is_some())
            || response.hover_pos().is_some_and(|p| app.drag.is_none() && selection_drag_kind(app, tool, xf.to_doc(p), ui.input(|i| i.modifiers)).is_some())
        {
            // Over the ants with a marquee or lasso: a press drags the selection.
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        } else if let Some(p) = response.hover_pos() {
            let alt = ui.input(|i| i.modifiers.alt);
            let icon = match tool {
                // Resizing the brush: the circle stays where the drag began (`brush_resize`).
                t if resizing && crate::brush_resize::applies(t) => egui::CursorIcon::None,
                // ⌥ turns a painting tool into the Eyedropper (`alt_eyedropper`).
                t if app.alt_sampling
                    || (app.drag.is_none()
                        && alt_sample_tool(t)
                        && alt_samples(t, crate::hold_keys::eyedropper_hover_modifiers(app, &ctx, ui.input(|i| i.modifiers)))) =>
                {
                    tool_glyph_cursor(ui.ctx(), Tool::Eyedropper, p)
                }
                Tool::QuickSelection => {
                    use photocraft_engine::prefs::PaintingCursor;
                    let cur = &app.session.prefs().cursors;
                    if cur.painting == PaintingCursor::Standard {
                        tool_glyph_cursor(ui.ctx(), tool, p)
                    } else {
                        let precise = cur.painting == PaintingCursor::Precise || (app.drag.is_some() && cur.show_only_crosshair_while_painting);
                        crate::tool_cursor_ui::quick_selection(&painter, p, app.session.tools.brush.size, view.zoom, precise)
                    }
                }
                t if t.is_brushlike() => {
                    // Preferences › Cursors: brush tip outline (normal = the 50% contour, or
                    // full size), precise crosshair, or the standard tool glyph.
                    use photocraft_engine::prefs::PaintingCursor;
                    let cur = app.session.prefs().cursors.clone();
                    let painting = app.drag.is_some();
                    let brush = &app.session.tools.brush;
                    let full = (brush.size / 2.0 * view.zoom).max(1.0);
                    let r = if cur.painting == PaintingCursor::NormalTip { (full * (0.5 + 0.5 * brush.hardness.clamp(0.0, 1.0))).max(1.0) } else { full };
                    let crosshair = |len: f32| {
                        if crate::native_cursor::crosshair(ui.ctx(), len) {
                            return;
                        }
                        for (w, c) in [(2.5, Color32::from_black_alpha(140)), (1.0, Color32::from_white_alpha(220))] {
                            painter.line_segment([p - vec2(len, 0.0), p + vec2(len, 0.0)], Stroke::new(w, c));
                            painter.line_segment([p - vec2(0.0, len), p + vec2(0.0, len)], Stroke::new(w, c));
                        }
                    };
                    match cur.painting {
                        PaintingCursor::Standard => tool_glyph_cursor(ui.ctx(), tool, p),
                        PaintingCursor::Precise => {
                            crosshair(6.0);
                            egui::CursorIcon::None
                        }
                        _ if painting && cur.show_only_crosshair_while_painting => {
                            crosshair(5.0);
                            egui::CursorIcon::None
                        }
                        // The Pencil: the square of whole pixels its dab fills, on the pixel grid.
                        _ if tool == Tool::Pencil => {
                            let ppp = painter.ctx().pixels_per_point();
                            let sq = pencil_cursor_rect(&xf, xf.to_doc(p), brush.size, ppp);
                            let px = 1.0 / ppp;
                            painter.rect_stroke(sq, 0.0, Stroke::new(px, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
                            painter.rect_stroke(sq, 0.0, Stroke::new(px, Color32::from_white_alpha(230)), egui::StrokeKind::Inside);
                            // Too small to see where it is: the hotspot as well.
                            if crate::native_cursor::enabled(ui.ctx()) || cur.show_crosshair_in_brush_tip || sq.width() < 6.0 {
                                crosshair(4.0);
                            }
                            egui::CursorIcon::None
                        }
                        _ if !crate::tool_cursor_ui::uses_preset_outline(tool) => {
                            let centre = brush_tip_centre(tool, alt || app.ui.shell.sticky_alt, cur.show_crosshair_in_brush_tip, full);
                            crate::tool_cursor_ui::area_circle(&painter, p, tool, brush.size, view.zoom, centre)
                        }
                        _ => {
                            let centre = brush_tip_centre(tool, alt || app.ui.shell.sticky_alt, cur.show_crosshair_in_brush_tip, r);
                            if !crate::native_cursor::brush(ui.ctx(), brush, &xf, cur.painting == PaintingCursor::NormalTip, centre.then_some(3.0)) {
                                if !crate::brush_cursor_ui::paint(&painter, p, brush, &xf, cur.painting == PaintingCursor::NormalTip, app.session.journal.len())
                                {
                                    painter.circle_stroke(p, r + 0.5, Stroke::new(1.0, Color32::from_black_alpha(140)));
                                    painter.circle_stroke(p, r, Stroke::new(1.0, Color32::from_white_alpha(220)));
                                }
                                // Giant footprints cannot be OS cursors. Keep their exact outline,
                                // plus an OS-driven hotspot so pointer movement stays responsive.
                                if centre || crate::native_cursor::enabled(ui.ctx()) {
                                    crosshair(3.0);
                                }
                            }
                            egui::CursorIcon::None
                        }
                    }
                }
                // Non-painting tools use the same function glyph as the left toolbar. This keeps
                // the pointer and tool palette visually consistent across platforms and DPI
                // settings; painting/retouch tools above retain their pressure-aware tip.
                _ => tool_glyph_cursor(ui.ctx(), tool, p),
            };
            let icon = visible_crosshair(icon, &painter, p, cfg!(target_os = "windows"));
            let native = ui.ctx().output(|o| o.cursor_image.is_some());
            ui.ctx().set_cursor_icon(if native { egui::CursorIcon::Crosshair } else { icon });
            // Selection tools: + / − / × badge for the effective mode (#170). A gesture keeps the
            // mode it started with (⇧ then constrains the marquee instead of adding).
            let held = crate::workspace_ui::sticky_mods(app, ui.input(|i| i.modifiers));
            let mods = app.drag.as_ref().map_or(held, |d| d.modifiers);
            let centred = tool == Tool::QuickSelection && app.session.prefs().cursors.painting != photocraft_engine::prefs::PaintingCursor::Standard;
            if let Some(b) = crate::tool_feedback::badge(app, tool, mods)
                && !crate::native_cursor::badge(ui.ctx(), b, centred)
            {
                crate::tool_feedback::draw_badge(&painter, p, b, centred);
            }
            // Shift previews a click-to-connect line; a drag instead starts its own axis lock.
            crate::sampling_ui::draw_ring(app, &painter, p);
            crate::stroke_constraint::draw_line_preview(app, &painter, &xf, p, tool, crate::stroke_constraint::connection_requested(held));
        }
    }
    move_outline_v75::draw_layer_edges(app, &painter, &xf, idx, true);
    // Scrollbars (scrollbars.rs): drawn over the canvas edges, they take the pointer there.
    let t0 = crate::gpu_canvas::now_ms();
    let before = view.center;
    let over_bars = show_bars && crate::scrollbars::show(ui, rect, &mut view, flip, bars_key);
    ctx.data_mut(|d| d.insert_temp(bars_id, over_bars));
    if view.center != before {
        ctx.request_repaint();
    }
    if primary {
        app.perf.span("scrollbars", crate::gpu_canvas::now_ms() - t0);
        app.hover_doc = response.hover_pos().map(|p| xf.to_doc(p));
    }
    if primary && app.ui.extras.rulers {
        crate::rulers::draw_rulers(app, ui, full, &xf);
    }
    if primary {
        app.ui.views[idx] = view.clone();
    }
    view
}

fn zoom_about(view: &mut View, xf: &ViewXform, p: Pos2, new_zoom: f32) {
    let before = xf.to_doc(p);
    view.zoom = new_zoom;
    let d = ViewXform { zoom: new_zoom, ..*xf }.screen_delta_to_doc(p - xf.rect.center());
    view.center = [before[0] as f32 - d.x, before[1] as f32 - d.y];
}

/// Draw boundary segments as marching ants: white base, black dashes phased along x + y.
fn marching_ants_segments(painter: &egui::Painter, xf: &ViewXform, segs: &[crate::outline::Segment], time: f64) {
    let dash = 4.0f32;
    let phase = ((time * 10.0) % (dash as f64 * 2.0)) as f32;
    let white = Stroke::new(1.0, Color32::WHITE);
    let black = Stroke::new(1.0, Color32::BLACK);
    let clip = painter.clip_rect();
    for (a, b) in segs {
        let pa = xf.to_screen(a[0] as f32, a[1] as f32);
        let pb = xf.to_screen(b[0] as f32, b[1] as f32);
        if !clip.intersects(Rect::from_two_pos(pa, pb).expand(1.0)) {
            continue;
        }
        let pa = pos2(pa.x.round() + 0.5, pa.y.round() + 0.5);
        let pb = pos2(pb.x.round() + 0.5, pb.y.round() + 0.5);
        painter.line_segment([pa, pb], white);
        let len = pa.distance(pb);
        if len < 0.5 {
            continue;
        }
        let dir = (pb - pa) / len;
        // Phase by screen position so dashes line up across joined segments.
        let start = (pa.x + pa.y + phase).rem_euclid(dash * 2.0);
        let mut t = -start;
        while t < len {
            let s0 = t.max(0.0);
            let s1 = (t + dash).min(len);
            if s1 > s0 {
                painter.line_segment([pa + dir * s0, pa + dir * s1], black);
            }
            t += dash * 2.0;
        }
    }
}

#[allow(dead_code)]
fn marching_ants(painter: &egui::Painter, r: Rect, time: f64) {
    let dash = 4.0;
    let offset = ((time * 8.0) % (dash as f64 * 2.0)) as f32;
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Middle);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = a.distance(b);
        let dir = (b - a) / len.max(1e-3);
        let mut t = -offset;
        while t < len {
            let s = t.max(0.0);
            let e = (t + dash).min(len);
            if e > s {
                painter.line_segment([a + dir * s, a + dir * e], Stroke::new(1.0, Color32::BLACK));
            }
            t += dash * 2.0;
        }
    }
}

fn rotate_screen_point(xf: &ViewXform, p: Pos2) -> Pos2 {
    xf.rect.center() + egui::emath::Rot2::from_angle(xf.rotation.to_radians()) * (p - xf.rect.center())
}

fn unrotate_screen_point(xf: &ViewXform, p: Pos2) -> Pos2 {
    xf.rect.center() + egui::emath::Rot2::from_angle(-xf.rotation.to_radians()) * (p - xf.rect.center())
}

fn rotated_rect_points(xf: &ViewXform, r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|p| rotate_screen_point(xf, p))
}

/// Crop overlay geometry lives in unrotated screen points so its handles keep their physical
/// size; every point, including the outside mask, is then rotated with the document.
fn crop_overlay(painter: &egui::Painter, r: Rect, xf: &ViewXform) {
    let screen_clip = painter.clip_rect();
    let clip = Rect::from_points(
        &[screen_clip.left_top(), screen_clip.right_top(), screen_clip.right_bottom(), screen_clip.left_bottom()].map(|p| unrotate_screen_point(xf, p)),
    );
    let line = |points: [Pos2; 2], stroke: Stroke| {
        painter.line_segment(points.map(|p| rotate_screen_point(xf, p)), stroke);
    };
    let dim = Color32::from_black_alpha(130);
    for band in [
        Rect::from_min_max(clip.min, egui::pos2(clip.max.x, r.min.y)),
        Rect::from_min_max(egui::pos2(clip.min.x, r.max.y), clip.max),
        Rect::from_min_max(egui::pos2(clip.min.x, r.min.y), egui::pos2(r.min.x, r.max.y)),
        Rect::from_min_max(egui::pos2(r.max.x, r.min.y), egui::pos2(clip.max.x, r.max.y)),
    ] {
        if band.is_positive() {
            painter.add(egui::Shape::convex_polygon(rotated_rect_points(xf, band).to_vec(), dim, Stroke::NONE));
        }
    }
    painter.add(egui::Shape::closed_line(rotated_rect_points(xf, r).to_vec(), Stroke::new(1.0, Color32::WHITE)));
    let thin = Stroke::new(1.0, Color32::from_white_alpha(90));
    for i in 1..3 {
        let fx = r.left() + r.width() * i as f32 / 3.0;
        let fy = r.top() + r.height() * i as f32 / 3.0;
        line([egui::pos2(fx, r.top()), egui::pos2(fx, r.bottom())], thin);
        line([egui::pos2(r.left(), fy), egui::pos2(r.right(), fy)], thin);
    }
    let h = Stroke::new(3.0, Color32::WHITE);
    let l = 14.0f32.min(r.width() / 3.0).min(r.height() / 3.0);
    for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
        line([c, c + vec2(l * dx, 0.0)], h);
        line([c, c + vec2(0.0, l * dy)], h);
    }
    // Edge handles: short bars at the middle of each side.
    let (lx, ly) = (l.min(r.width() / 4.0) / 2.0, l.min(r.height() / 4.0) / 2.0);
    for (c, horizontal) in [(r.center_top(), true), (r.center_bottom(), true), (r.left_center(), false), (r.right_center(), false)] {
        let e = if horizontal { vec2(lx, 0.0) } else { vec2(0.0, ly) };
        line([c - e, c + e], h);
    }
}

/// Overlays that persist between gestures: polygonal or magnetic lasso in progress, pending crop box.
fn draw_tool_state(app: &PhotocraftApp, painter: &egui::Painter, xf: &ViewXform, hover: Option<Pos2>) {
    crate::magnetic_lasso_ui::draw(app, painter, xf, hover);
    if !app.ui.polygon.is_empty() {
        let mut pts: Vec<Pos2> = app.ui.polygon.iter().map(|p| xf.to_screen(p[0] as f32, p[1] as f32)).collect();
        if let Some(h) = hover {
            let [x, y] = xf.selection_input_point(app, h, Tool::PolygonLasso, painter.ctx().pixels_per_point(), None);
            pts.push(xf.to_screen(x as f32, y as f32));
        }
        crate::tool_feedback::draw_ants(painter, &pts, false);
        for p in pts.iter().take(app.ui.polygon.len()) {
            painter.rect_filled(Rect::from_center_size(*p, vec2(5.0, 5.0)), 0.0, Color32::WHITE);
            painter.rect_stroke(Rect::from_center_size(*p, vec2(5.0, 5.0)), 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
        }
    }
    if let Some(c) = app.ui.crop_rect {
        let flat = ViewXform { rotation: 0.0, ..*xf };
        let r = Rect::from_two_pos(flat.to_screen(c[0] as f32, c[1] as f32), flat.to_screen(c[2] as f32, c[3] as f32));
        crop_overlay(painter, r, xf);
    }
}

/// Move tool › Show Transform Controls: bounds in unrotated screen points. Keeping the
/// hit-test rectangle in this space avoids collapsing its diagonal at 45-degree view rotation.
#[cfg(test)]
fn transform_controls_rect(app: &PhotocraftApp, xf: &ViewXform) -> Option<Rect> {
    transform_controls_rect_for(app, xf, app.ui.tool)
}

fn transform_controls_rect_for(app: &PhotocraftApp, xf: &ViewXform, tool: Tool) -> Option<Rect> {
    if tool != Tool::Move || !app.ui.tool_options.move_show_transform || app.ui.transform.is_some() || app.drag.is_some() {
        return None;
    }
    let st = app.session.active()?;
    let l = st.active_layer.and_then(|id| st.doc.layer(id))?;
    if crate::doc_props_ui::is_background(&st.doc, l) {
        return None;
    }
    let b = photocraft_engine::transform_cmds::transform_bounds(&st.doc, l);
    if b.is_empty() {
        return None;
    }
    let flat = ViewXform { rotation: 0.0, ..*xf };
    Some(Rect::from_two_pos(flat.to_screen(b.x0 as f32, b.y0 as f32), flat.to_screen(b.x1 as f32, b.y1 as f32)))
}

/// A visible handle starts scaling; the narrow band just outside the box starts rotation.
/// The interior stays the normal Move-tool drag target.
fn transform_controls_hit(r: Rect, p: Pos2) -> bool {
    let handles = [r.left_top(), r.center_top(), r.right_top(), r.right_center(), r.right_bottom(), r.center_bottom(), r.left_bottom(), r.left_center()];
    let grab = crate::transform_tool::HANDLE_PX as f32;
    handles.iter().any(|h| h.distance(p) <= grab) || (r.expand(18.0).contains(p) && !r.expand(5.0).contains(p))
}

/// Enter the existing Free Transform session when a Move-tool transform control is pressed.
fn begin_transform_controls_at(app: &mut PhotocraftApp, ctx: &egui::Context, xf: &ViewXform, p: Pos2) -> bool {
    let Some(r) = transform_controls_rect_for(app, xf, crate::hold_keys::effective_tool(app, ctx)) else { return false };
    if !move_outline_v75::controls_match_pick_at(app, ctx, xf, p) {
        return false;
    }
    if !transform_controls_hit(r, unrotate_screen_point(xf, p)) {
        return false;
    }
    match crate::transform_tool::begin(app, ctx) {
        Ok(()) => true,
        Err(e) => {
            app.ui.status = e;
            false
        }
    }
}

/// Move tool › Show Transform Controls: the active layer's bounding box with its eight handles.
fn draw_transform_controls(app: &mut PhotocraftApp, painter: &egui::Painter, xf: &ViewXform) {
    let Some(r) = transform_controls_rect_for(app, xf, crate::hold_keys::effective_tool(app, painter.ctx())) else { return };
    if !move_outline_v75::controls_match_pick(app, painter.ctx(), xf) {
        return;
    }
    let accent = crate::theme::Tokens::get(painter.ctx()).accent;
    painter.add(egui::Shape::closed_line(rotated_rect_points(xf, r).to_vec(), Stroke::new(1.0, accent)));
    for p in [r.left_top(), r.center_top(), r.right_top(), r.right_center(), r.right_bottom(), r.center_bottom(), r.left_bottom(), r.left_center()] {
        let p = rotate_screen_point(xf, p);
        let h = Rect::from_center_size(p, vec2(7.0, 7.0));
        painter.rect_filled(h, 0.0, Color32::WHITE);
        painter.rect_stroke(h, 0.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
    }
}

fn draw_drag_preview(app: &mut PhotocraftApp, painter: &egui::Painter, xf: &ViewXform) {
    draw_tool_state(app, painter, xf, painter.ctx().input(|i| i.pointer.hover_pos()));
    let Some(d) = &app.drag else {
        app.trail = None;
        return;
    };
    // Dragging the selection: its own ants follow the pointer (`selection_shown_offset`).
    if d.sel_move.is_some() {
        return;
    }
    let last = d.points.last().map(|p| [p[0], p[1]]).unwrap_or(d.start);
    let marquee = if matches!(d.tool, Tool::RectMarquee | Tool::EllipseMarquee) {
        let Some(state) = app.session.active() else { return };
        Some(marquee_bounds_v80::bounded_corners(&app.ui.tool_options, d, last, [state.doc.size.width, state.doc.size.height]))
    } else {
        None
    };
    if let Some(corners) = marquee
        && let Some(state) = app.session.active()
    {
        let size = [state.doc.size.width, state.doc.size.height];
        draw_marquee_readout(painter.ctx(), xf.to_screen(last[0] as f32, last[1] as f32), marquee_readout(marquee_bounds_v80::clipped_readout(corners, size)));
    }
    match d.tool {
        // The canvas shows the live stroke itself (`LiveStroke`).
        Tool::Brush | Tool::Pencil | Tool::Eraser | Tool::MixerBrush => {}
        t if t.is_brushlike() || t == Tool::QuickSelection => {
            // Retouching strokes preview as a translucent trail of the brush footprint: a mask,
            // not a brush-wide egui polyline (which zoomed in tessellates into wedges, #189).
            if t == Tool::Smudge {
                return;
            }
            let clear_area = matches!(t, Tool::SpotHealing | Tool::Healing | Tool::QuickSelection);
            let col = if clear_area { crate::theme::Tokens::get(painter.ctx()).area_feedback() } else { Color32::from_white_alpha(60) };
            let Some(st) = app.session.active() else { return };
            let size = [st.doc.size.width, st.doc.size.height];
            let trail =
                app.trail.get_or_insert_with(|| if clear_area { crate::stroke_trail::Trail::local(size) } else { crate::stroke_trail::Trail::new(size) });
            let diameter = if t == Tool::QuickSelection { app.session.tools.brush.size.clamp(1.0, 5000.0) } else { app.session.tools.brush.size };
            trail.feed(&d.points, diameter);
            trail.draw(painter, xf, col);
        }
        t if crate::vector_ui::is_shape_tool(t) => crate::vector_ui::draw_shape_preview(app, painter, xf, t, d.start, last, d.live),
        Tool::ObjectSelection if app.ui.tool_options.object_selection_shape == ObjectSelectionShape::ForegroundStroke => {
            // Foreground Stroke is a paint-inside hint, not an enclosing lasso.  Reuse the
            // retouch trail so the user sees the same red, round, 30%-opacity footprint that
            // Quick Selection and Healing use while dragging.
            let Some(st) = app.session.active() else { return };
            let size = [st.doc.size.width, st.doc.size.height];
            let trail = app.trail.get_or_insert_with(|| crate::stroke_trail::Trail::local(size));
            trail.feed(&d.points, app.session.tools.brush.size.clamp(1.0, 5000.0));
            trail.draw(painter, xf, crate::theme::Tokens::get(painter.ctx()).area_feedback());
        }
        Tool::ObjectSelection if app.ui.tool_options.object_selection_shape == ObjectSelectionShape::Lasso => {
            // Lasso remains an enclosing outline; its path is never sent as foreground points.
            let pts: Vec<Pos2> = d.points.iter().map(|p| xf.to_screen(p[0] as f32, p[1] as f32)).collect();
            if pts.len() > 1 {
                crate::tool_feedback::draw_ants(painter, &pts, true);
            } else if let Some(p) = pts.first() {
                painter.circle_stroke(*p, 5.0, Stroke::new(1.0, Color32::WHITE));
            }
        }
        Tool::RectMarquee => {
            let (Some(corners), Some(state)) = (marquee, app.session.active()) else { return };
            let [x0, y0, x1, y1] = marquee_bounds_v80::clipped_readout(corners, [state.doc.size.width, state.doc.size.height]);
            let bounds = DRect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
            if !bounds.is_empty() {
                crate::tool_feedback::draw_ants(painter, &xf.doc_corners(bounds), true);
            }
        }
        Tool::EllipseMarquee | Tool::ObjectSelection => {
            // Marching ants, visible on any pixels (#172).
            let (mut a, mut b) = marquee.unwrap_or((d.start, last));
            if d.tool == Tool::ObjectSelection
                && let Some(state) = app.session.active()
            {
                let bounds = state.doc.bounds();
                let clip = |p: [f64; 2]| [p[0].clamp(bounds.x0 as f64, bounds.x1 as f64), p[1].clamp(bounds.y0 as f64, bounds.y1 as f64)];
                a = clip(a);
                b = clip(b);
            }
            let flat = ViewXform { rotation: 0.0, ..*xf };
            let r = Rect::from_two_pos(flat.to_screen(a[0] as f32, a[1] as f32), flat.to_screen(b[0] as f32, b[1] as f32));
            let r = Rect::from_min_max(r.min.round() + vec2(0.5, 0.5), r.max.round() + vec2(0.5, 0.5));
            let pts = if d.tool == Tool::EllipseMarquee {
                crate::tool_feedback::ellipse_points(r)
            } else {
                vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
            };
            let pts: Vec<_> = if marquee.is_some() {
                let Some(state) = app.session.active() else { return };
                let size = [state.doc.size.width, state.doc.size.height];
                let document_points = pts.into_iter().map(|point| flat.to_doc(point)).collect();
                marquee_bounds_v80::clip_polygon(document_points, size).into_iter().map(|point| xf.to_screen(point[0] as f32, point[1] as f32)).collect()
            } else {
                pts.into_iter().map(|point| rotate_screen_point(xf, point)).collect()
            };
            crate::tool_feedback::draw_ants(painter, &pts, true);
        }
        // Patch / Content-Aware Move dragging the selection: its outline follows the pointer.
        Tool::Patch | Tool::ContentAwareMove if crate::retouch_ui::patch_drags_selection(app, d.start, d.modifiers) => {
            let start = d.start;
            let [dx, dy] = crate::retouch_ui::patch_offset(app, start, last);
            if let Some((_, _, segs)) = &app.outline_cache {
                let moved: Vec<crate::outline::Segment> = segs.iter().map(|(a, b)| ([a[0] + dx, a[1] + dy], [b[0] + dx, b[1] + dy])).collect();
                marching_ants_segments(painter, xf, &moved, painter.ctx().input(|i| i.time));
            }
        }
        Tool::Lasso | Tool::Patch | Tool::ContentAwareMove => {
            let mut pts: Vec<Pos2> = d.points.iter().map(|p| xf.to_screen(p[0] as f32, p[1] as f32)).collect();
            if let Some(lasso) = &d.lasso {
                pts.push(xf.to_screen(lasso.cursor[0] as f32, lasso.cursor[1] as f32));
            }
            crate::tool_feedback::draw_ants(painter, &pts, false);
        }
        Tool::Gradient => {
            let a = xf.to_screen(d.start[0] as f32, d.start[1] as f32);
            let b = xf.to_screen(last[0] as f32, last[1] as f32);
            painter.line_segment([a, b], Stroke::new(3.0, Color32::from_black_alpha(140)));
            painter.line_segment([a, b], Stroke::new(1.0, Color32::WHITE));
            painter.circle_filled(a, 3.0, Color32::WHITE);
            painter.circle_filled(b, 3.0, Color32::WHITE);
        }
        Tool::Type | Tool::VerticalType => {
            let flat = ViewXform { rotation: 0.0, ..*xf };
            let r = Rect::from_two_pos(flat.to_screen(d.start[0] as f32, d.start[1] as f32), flat.to_screen(last[0] as f32, last[1] as f32));
            let [a, b, c, d] = rotated_rect_points(xf, r);
            let pts = [a, b, c, d, a];
            painter.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.0, Color32::WHITE)));
            painter.add(egui::Shape::dashed_line(&pts, Stroke::new(1.0, Color32::BLACK), 3.0, 3.0));
        }
        // The layers themselves follow the pointer (`move_ui`); the arrow only when they can't.
        Tool::Move if !crate::move_ui::showing(app) => {
            let off = xf.to_screen(last[0] as f32, last[1] as f32) - xf.to_screen(d.start[0] as f32, d.start[1] as f32);
            painter.arrow(xf.to_screen(d.start[0] as f32, d.start[1] as f32), off, Stroke::new(2.0, crate::theme::Tokens::get(painter.ctx()).accent));
        }
        _ => {}
    }
}

/// Tools on which holding ⌥ (Alt) switches to the Eyedropper: a click or drag sets the
/// foreground colour, as with the Eyedropper itself (#417).
fn alt_sample_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Brush | Tool::Pencil | Tool::MixerBrush | Tool::Gradient | Tool::PaintBucket)
}

fn alt_samples(tool: Tool, mods: egui::Modifiers) -> bool {
    // Control+Alt is the brush-resize drag (`brush_resize`), not sampling.
    mods.alt && !mods.ctrl && alt_sample_tool(tool)
}

fn sampling_start_modifiers(app: &PhotocraftApp, tool: Tool, press: Option<egui::Modifiers>, fallback: egui::Modifiers) -> egui::Modifiers {
    let samples = |mods| alt_samples(tool, crate::workspace_ui::sticky_mods(app, mods));
    press.filter(|&mods| samples(mods) || samples(fallback)).unwrap_or(fallback)
}

/// Decided when the press starts, so ⌥ pressed or released mid-stroke never switches between
/// painting and sampling.
fn alt_eyedropper(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers) -> bool {
    if matches!(ev, ToolEvent::Down { .. }) {
        app.alt_sampling = alt_samples(app.ui.tool, mods);
        if app.alt_sampling && app.ui.tool != Tool::MixerBrush {
            crate::sampling_ui::begin(app, false);
        }
    }
    if !app.alt_sampling {
        return false;
    }
    match ev {
        // Without ⌥: the sample sets the foreground colour, whatever the Eyedropper would do.
        ToolEvent::Down { x, y, .. } | ToolEvent::Move { x, y, .. } => {
            if app.ui.tool == Tool::MixerBrush {
                let _ = app.run(
                    "tools.mixer.load",
                    json!({"at":[x,y],"sampleSize":app.ui.sampling.mixer_size,
                    "sampleAllLayers":app.ui.sampling.mixer_sample_all_layers}),
                );
            } else {
                sample_eyedropper(app, x, y, egui::Modifiers::NONE);
            }
        }
        ToolEvent::Up { .. } => {
            app.alt_sampling = false;
            crate::sampling_ui::end(app);
        }
    }
    true
}

fn sample_eyedropper(app: &mut PhotocraftApp, x: f64, y: f64, mods: egui::Modifiers) {
    if let Some([r, g, b]) = crate::sampling_ui::color(app, x, y) {
        crate::sampling_ui::sampled(app, [r, g, b]);
        let key = if mods.alt { "background" } else { "foreground" };
        // PointerMoved can repeat a pixel while a pen is held still. Avoid dispatching a
        // journaled colour command when the sampled colour already matches the target; this is
        // both cheaper and prevents a stationary eyedropper from growing the action journal.
        let current = if mods.alt { app.session.tools.background } else { app.session.tools.foreground };
        if current == [r, g, b, 1.0] {
            return;
        }
        let _ = app.run("tools.setColors", json!({ key: [r, g, b, 1.0] }));
    }
}

/// The active document's composite colour at document point (x, y): what the Eyedropper picks.
/// `None` off the image or over transparency.
pub(crate) fn composite_color(app: &mut PhotocraftApp, x: f64, y: f64) -> Option<[f32; 3]> {
    if !(x.is_finite() && y.is_finite()) {
        return None;
    }
    let (px, py) = (x.floor() as i32, y.floor() as i32);
    let revision = app.session.active().map(|st| st.revision)?;
    let rgba = if let Some(((cx, cy, cr), v)) = app.info_sample
        && (cx, cy, cr) == (px, py, revision)
    {
        v
    } else {
        let value = app.run("document.pixel", json!({"x": px, "y": py})).ok()?;
        let v: Vec<f32> = serde_json::from_value(value).ok()?;
        let rgba = [*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?];
        app.info_sample = Some(((px, py, revision), rgba));
        rgba
    };
    (rgba[3] > 0.0).then_some([rgba[0], rgba[1], rgba[2]])
}

/// The body of a `Move` for every tool: tracked position, ⇧ constraint, the moving layer, and so
/// on. It does not feed the live stroke, so the canvas can push a whole frame's recovered samples
/// and update the live stroke once (see `canvas_view`).
fn tool_move(app: &mut PhotocraftApp, x: f64, y: f64, pressure: f32, mods: egui::Modifiers) {
    let tool = app.ui.tool;
    if tool.is_type() && app.drag.is_none() {
        crate::type_tool::pointer_move(app, x, y);
    }
    if tool == Tool::Pen {
        crate::vector_ui::pen_move(app, x, y);
    }
    let zoom = app.current_zoom();
    if let Some(d) = app.drag.as_mut().filter(|d| d.reposition) {
        d.track(mods);
        d.shift_to([x, y]);
    } else if let Some(d) = &mut app.drag {
        d.track(mods);
        if !crate::stroke_constraint::connection_requested(mods) || !crate::stroke_constraint::within_click(d.start, [x, y], zoom) {
            d.pending_connection = None;
        }
        // ⇧: horizontal/vertical strokes, 45° gradient angles (stroke_constraint.rs).
        let last = d.points.last().map_or(d.start, |p| [p[0], p[1]]);
        let [x, y] = crate::stroke_constraint::constrain(d.tool, &mut d.constrain, d.start, last, [x, y], mods.shift, zoom);
        if d.points.last().is_none_or(|p| (p[0] - x).abs() + (p[1] - y).abs() > 0.25) {
            d.points.push([x, y, pressure as f64]);
            app.stylus.record_point();
        }
    }
}

/// Tool state machine for document-coordinate input without a widget context.
pub fn tool_event(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers) {
    let temporary = crate::hold_keys::ctrl_move_requested(app, mods);
    let tool = if temporary { Tool::Move } else { app.ui.tool };
    tool_event_for_canvas(app, ev, mods, tool, temporary);
}

/// Native/control input also honours keyboard focus and the Space navigation chord.
pub(crate) fn tool_event_in_context(app: &mut PhotocraftApp, ctx: &egui::Context, ev: ToolEvent, mods: egui::Modifiers) {
    let temporary = !crate::hold_keys::keyboard_protected(app, ctx)
        && !ctx.input(|input| input.key_down(egui::Key::Space))
        && crate::hold_keys::ctrl_move_requested(app, mods);
    let tool = if temporary { Tool::Move } else { app.ui.tool };
    tool_event_for_canvas(app, ev, mods, tool, temporary);
}

/// Preserve an API-specified Space/reposition chord instead of treating its Ctrl as Move.
pub(crate) fn tool_event_with_base_tool(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers) {
    let tool = app.ui.tool;
    tool_event_for_canvas(app, ev, mods, tool, false);
}

/// The canvas already resolved held/latched modifiers before egui delayed a click
/// or drag. Keep that choice until Up, and restore the saved tool on every return.
fn tool_event_for_canvas(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers, requested: Tool, auto_select: bool) {
    let base = app.ui.tool;
    let tool = if app.ui.transform.is_some() || app.distort.active() { base } else { app.drag.as_ref().map_or(requested, |drag| drag.tool) };
    let saved_auto_select = app.ui.tool_options.move_auto_select;
    let saved_history_suspended = app.tool_history_suspended;
    if tool != base {
        app.sync_tool_brush();
        app.tool_history_suspended = true;
        app.ui.tool = tool;
    }
    if tool == Tool::Move && auto_select {
        app.ui.tool_options.move_auto_select = true;
    }
    tool_event_inner(app, ev, mods);
    app.ui.tool_options.move_auto_select = saved_auto_select;
    app.ui.tool = base;
    app.tool_history_suspended = saved_history_suspended;
    if tool != base {
        app.sync_tool_brush();
    }
}

fn tool_event_inner(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers) {
    // An Alt+right-drag armed for this press (`paint_mouse`): taken before anything else can
    // consume the event, so it never outlives the press it was armed for (#297).
    let armed = std::mem::take(&mut app.brush_resize_armed);
    crate::transform_tool::end_if_left(app);
    // View › Snap / Snap To and smart guides (snap_ui.rs).
    let raw = ev;
    // A press anywhere but on the floating piece (or with ⇧ / ⌥, to draw) drops it first.
    if let ToolEvent::Down { x, y, .. } = raw
        && app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some())
        && selection_drag_kind(app, app.ui.tool, [x, y], mods) != Some(true)
    {
        let _ = app.run("select.drop", json!({}));
    }
    let ev = crate::snap_ui::filter_event(app, ev, mods);
    // Free Transform picks the handle under the press where the user clicked: the snapped press
    // can land outside the corner's grab area and turn a corner drag into a move of the whole box.
    let transform_ev = if matches!(raw, ToolEvent::Down { .. }) { raw } else { ev };
    if crate::transform_tool::pointer(app, transform_ev, mods) {
        return;
    }
    if crate::distort_ui::pointer(app, ev, mods) {
        return;
    }
    // Window › Modifier Keys: sticky Shift/⌘/⌥ act as held keys.
    let mods = crate::workspace_ui::sticky_mods(app, mods);
    // ⌘⌥⌃-click with any tool selects the topmost layer with pixels there (quick_pick.rs); it
    // must run before the ⌃⌥ brush resize below, which the same keys would trigger.
    if crate::quick_pick::pointer(app, ev, mods) {
        return;
    }
    // Control+Alt-drag or Alt+right-drag with a painting tool resizes the brush instead of
    // painting (#231, #297).
    if crate::brush_resize::pointer(app, ev, mods, armed) {
        return;
    }
    // ⌥ (Alt) with a painting tool is the Eyedropper for that press.
    if alt_eyedropper(app, ev, mods) {
        return;
    }
    // Move tool: ⇧ locks the axis, ⌥ duplicates (move_mods.rs).
    let ev = crate::move_mods::filter_event(app, ev, mods);
    // Direct Selection, and the Pen's ⌘ (Direct Selection) and ⌥ (Convert Point) modes (#790).
    if crate::direct_select::pointer(app, ev, mods) {
        return;
    }
    // Ruler, Count and Note tools.
    if crate::analysis_ui::pointer(app, ev, mods) {
        return;
    }
    // Slice and Slice Select tools.
    if crate::slice_ui::pointer(app, ev, mods) {
        return;
    }
    // Crop tool: draw, move and resize the frame.
    if crate::crop_ui::pointer(app, ev, mods) {
        return;
    }
    // Gradient tool, live mode: draw and edit Gradient Fill layers.
    if crate::gradient_ui::pointer(app, ev, mods) {
        return;
    }
    if crate::lasso_ui::pointer(app, ev, mods) {
        return;
    }
    // Magnetic Lasso: fastening points and the border following the pointer.
    if crate::magnetic_lasso_ui::pointer(app, ev, mods) {
        return;
    }
    let tool = app.ui.tool;
    if tool == Tool::Eyedropper {
        match ev {
            ToolEvent::Down { x, y, .. } => {
                crate::sampling_ui::begin(app, mods.alt);
                sample_eyedropper(app, x, y, mods);
                return;
            }
            ToolEvent::Move { x, y, .. } => {
                sample_eyedropper(app, x, y, mods);
                return;
            }
            ToolEvent::Up { .. } => {
                crate::sampling_ui::end(app);
                return;
            }
        }
    }
    // Move tool over a guide drags the guide (off the canvas deletes it).
    match ev {
        ToolEvent::Down { x, y, pressure } if tool == Tool::Move => {
            if let Some((vertical, i)) = crate::rulers::guide_at(app, x, y) {
                app.guide_drag = Some(crate::rulers::GuideDrag { vertical, index: Some(i), pos: if vertical { x } else { y } });
                return;
            }
            // A pixel selection belongs to the current layer. Never auto-pick another
            // layer or fall back to a whole-layer translation when it cannot be moved.
            if app.session.active().is_some_and(|st| st.doc.selection.is_some()) {
                if let Err(error) = app.run("select.float", json!({"dx":0,"dy":0,"copy":mods.alt})) {
                    app.ui.status = error;
                    app.ui.status_error = true;
                    return;
                }
                let mut drag = Drag::new(tool, [x, y], vec![[x, y, f64::from(pressure)]], mods, false);
                drag.sel_move = Some(true);
                app.drag = Some(drag);
                app.move_preview = None;
                crate::snap_ui::retarget_move(app, [x, y]);
                return;
            }
            // Ctrl/Command temporarily enables Auto-Select; an enabled base never toggles off.
            if crate::hold_keys::auto_select(app, mods) {
                let target = app.ui.tool_options.move_target.clone();
                let mode = if mods.shift { "add" } else { "replace" };
                if app.run("layer.pickAt", json!({"x": x, "y": y, "target": target, "mode": mode})).is_ok() {
                    crate::snap_ui::retarget_move(app, [x, y]);
                }
            }
        }
        ToolEvent::Move { x, y, .. } => {
            if let Some(d) = app.guide_drag.as_mut().filter(|d| d.index.is_some()) {
                d.pos = if d.vertical { x } else { y };
                return;
            }
        }
        ToolEvent::Up { x, y } => {
            if let Some(mut d) = app.guide_drag.filter(|d| d.index.is_some()) {
                app.guide_drag = None;
                d.pos = if d.vertical { x } else { y };
                crate::rulers::finish_drag(app, d);
                return;
            }
        }
        _ => {}
    }
    match ev {
        ToolEvent::Down { x, y, pressure } => {
            crate::mixer_preview::invalidate(app);
            // Painting a type, shape, Smart Object or fill layer asks to rasterize it first
            // (⌥-click with the Clone Stamp or Healing Brush only sets the source).
            let sets_source = matches!(tool, Tool::CloneStamp | Tool::Healing) && mods.alt;
            if !sets_source && crate::rasterize_prompt::intercept(app, tool, x, y, pressure) {
                return;
            }
            // Marquee / lasso inside the selection: drag the outline, or ⌘-drag to cut the selected
            // pixels into a floating piece (`select.float`) and drag that.
            if let Some(cut) = selection_drag_kind(app, tool, [x, y], mods) {
                if cut
                    && app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_none())
                    && let Err(e) = app.run("select.float", json!({"dx": 0, "dy": 0}))
                {
                    app.ui.status = e;
                    app.ui.status_error = true;
                    return;
                }
                let mut d = Drag::new(tool, [x, y], vec![[x, y, pressure as f64]], mods, false);
                d.sel_move = Some(cut);
                app.drag = Some(d);
                return;
            }
            match tool {
                Tool::Pen => {
                    crate::vector_ui::pen_down(app, x, y);
                    return;
                }
                Tool::CloneStamp | Tool::Healing if mods.alt => {
                    crate::retouch_ui::set_source(app, x, y);
                    return;
                }
                Tool::MagicWand => {
                    let o = app.ui.tool_options.clone();
                    let mode = selection_mode(app, mods);
                    let _ = app.run("select.magicWand", json!({"x": x.floor(), "y": y.floor(), "tolerance": o.tolerance, "contiguous": o.contiguous, "antiAlias": o.anti_alias, "sampleAllLayers": o.sample_all_layers, "mode": mode}));
                    return;
                }
                Tool::MagicEraser => {
                    crate::eraser_ui::click(app, tool, x, y);
                    return;
                }
                Tool::PaintBucket => {
                    let o = app.ui.tool_options.clone();
                    let contents = if o.bucket_fill_pattern { "pattern" } else { "foreground" };
                    let _ = app.run("paint.bucket", json!({"x": x.floor(), "y": y.floor(), "tolerance": o.tolerance, "contiguous": o.contiguous, "antiAlias": o.anti_alias, "opacity": o.fill_opacity, "contents": contents, "target": paint_target(app)}));
                    return;
                }
                Tool::PolygonLasso => {
                    polygon_click(app, x, y, mods);
                    return;
                }
                Tool::Type | Tool::VerticalType if crate::type_tool::pointer_down(app, x, y, mods.shift) => return,
                _ => {}
            }
            crate::paint_mouse::sync_tool_smoothing(app);
            let erase = tool == Tool::Eraser || std::mem::take(&mut app.secondary_erase);
            // Offer a Shift-click connector without inserting it into the live stroke.
            // Move/release first distinguish a click from a new constrained drag.
            let active = app.session.active().map(|st| st.doc.id);
            let from = app
                .last_stroke_end
                .filter(|(doc, _)| crate::stroke_constraint::connection_requested(mods) && crate::stroke_constraint::connects(tool) && Some(*doc) == active)
                .map(|(_, p)| p);
            let mut drag = Drag::new(tool, [x, y], vec![[x, y, pressure as f64]], mods, erase);
            drag.pending_connection = from;
            app.drag = Some(drag);
            app.trail = None;
            app.stylus.begin_stroke();
            app.live_stroke = if strokes_live(tool) { begin_live_stroke(app) } else { None };
        }
        ToolEvent::Move { x, y, pressure } => {
            tool_move(app, x, y, pressure, mods);
            feed_live_stroke(app);
        }
        ToolEvent::Up { x, y } => {
            if tool.is_type()
                && let Some(e) = app.ui.text_edit.as_mut()
            {
                e.dragging = false;
                e.resize = None;
            }
            if tool == Tool::Pen {
                crate::vector_ui::pen_up(app);
            }
            let zoom = app.current_zoom();
            let Some(mut d) = app.drag.take() else { return };
            d.track(mods);
            if let Some(from) = d
                .pending_connection
                .take()
                .filter(|_| crate::stroke_constraint::connection_requested(mods) && crate::stroke_constraint::within_click(d.start, [x, y], zoom))
            {
                // A confirmed click owns the entire gesture: no axis-projected endpoint
                // and no live dab/connector commit as a separate history operation.
                let pressure = d.points.first().map_or(1.0, |p| p[2]);
                d.start = from;
                d.points = vec![[from[0], from[1], pressure], [x, y, pressure]];
                d.constrain = None;
                app.stylus.stroke.truncate(1);
                app.stylus.record_point();
                app.live_stroke = None;
                finish_gesture(app, d);
                crate::move_mods::finish(app);
                return;
            }
            if d.reposition {
                d.shift_to([x, y]);
            }
            let last = d.points.last().map_or(d.start, |p| [p[0], p[1]]);
            let [x, y] = crate::stroke_constraint::constrain(d.tool, &mut d.constrain, d.start, last, [x, y], mods.shift, zoom);
            // A Move-tool click (released where it was pressed) selects, it never moves: snapping
            // the release point would otherwise nudge the layer onto a nearby edge.
            if d.tool == Tool::Move && d.points.len() < 2 && matches!(raw, ToolEvent::Up { x, y } if [x, y] == d.start) {
                app.move_preview = None;
                if d.sel_move == Some(true) {
                    let _ = app.run("select.drop", json!({}));
                }
                crate::move_mods::finish(app);
                return;
            }
            if d.points.last().is_none_or(|p| p[0] != x || p[1] != y) {
                d.points.push([x, y, d.points.last().map_or(1.0, |p| p[2])]);
                app.stylus.record_point();
            }
            finish_gesture(app, d);
            crate::move_mods::finish(app);
        }
    }
}

/// Is document point `p` inside the active document's selection?
fn inside_selection(app: &PhotocraftApp, p: [f64; 2]) -> bool {
    let Some(sel) = app.session.active().and_then(|st| st.doc.selection.as_ref()) else { return false };
    let mut v = [0.0f32];
    sel.read_pixel(p[0].floor() as i32, p[1].floor() as i32, &mut v);
    v[0] > 0.0
}

/// Does a press with `tool` at `p` drag the selection rather than draw a new one? `Some(true)`
/// moves the floating piece (⌘ cuts one first; a floating piece moves with a plain drag),
/// `Some(false)` just the outline (no ⇧ / ⌥ and the options bar on New Selection, so a combining
/// drag still draws).
pub fn selection_drag_kind(app: &PhotocraftApp, tool: Tool, p: [f64; 2], mods: egui::Modifiers) -> Option<bool> {
    if !matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::Lasso) {
        return None;
    }
    // Physical Ctrl temporarily draws polygonal segments with the freehand Lasso.
    // On Windows it is also `command`; don't silently cut/move the selection here.
    if tool == Tool::Lasso && mods.ctrl {
        return None;
    }
    if let Some(f) = app.session.active().and_then(photocraft_engine::float_cmds::floating) {
        let on = inside_selection(app, [p[0] - f64::from(f.offset.0), p[1] - f64::from(f.offset.1)]);
        return (on && !mods.shift && !mods.alt).then_some(true);
    }
    if !inside_selection(app, p) {
        return None;
    }
    if mods.command && !mods.shift && !mods.alt {
        return Some(true);
    }
    (!mods.command && selection_mode(app, mods) == "replace").then_some(false)
}

/// Whole-pixel offset of a selection drag in progress (`Drag::sel_move`).
pub(crate) fn selection_drag_delta(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let d = app.drag.as_ref().filter(|d| d.sel_move.is_some())?;
    let end = d.points.last().map_or(d.start, |p| [p[0], p[1]]);
    Some(((end[0] - d.start[0]).round().clamp(-1e7, 1e7) as i32, (end[1] - d.start[1]).round().clamp(-1e7, 1e7) as i32))
}

/// Where the selection is drawn relative to where it is: a floating piece's offset plus a drag
/// in progress.
fn selection_shown_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    crate::move_ui::floating_offset(app).or_else(|| selection_drag_delta(app))
}

/// End of a selection drag: move the outline, or the floating piece. A click without moving
/// deselects, like a marquee click (a click on a floating piece leaves it floating).
fn finish_selection_drag(app: &mut PhotocraftApp, floating: bool, start: [f64; 2], end: [f64; 2]) {
    let (dx, dy) = ((end[0] - start[0]).round(), (end[1] - start[1]).round());
    let r = match (floating, dx == 0.0 && dy == 0.0) {
        (true, true) => return,
        (false, true) if app.session.is_enabled("select.deselect") => app.run("select.deselect", json!({})),
        (false, true) => return,
        (true, false) => app.run("select.float", json!({"dx": dx, "dy": dy})),
        (false, false) => app.run("select.transformSelection", json!({"dx": dx, "dy": dy})),
    };
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

pub(crate) fn finish_gesture(app: &mut PhotocraftApp, d: Drag) {
    let end = d.points.last().copied().unwrap_or([d.start[0], d.start[1], 1.0]);
    if let Some(floating) = d.sel_move {
        finish_selection_drag(app, floating, d.start, [end[0], end[1]]);
        if d.tool == Tool::Move {
            if let Err(error) = app.run("select.drop", json!({})) {
                app.ui.status = error;
                app.ui.status_error = true;
            }
            app.move_preview = None;
        }
        return;
    }
    // Where the next Shift-click line starts.
    if crate::stroke_constraint::connects(d.tool)
        && let Some(st) = app.session.active()
    {
        app.last_stroke_end = Some((st.doc.id, [end[0], end[1]]));
    }
    if crate::eraser_ui::finish_stroke(app, d.tool, &d.points) || crate::retouch_ui::finish_stroke(app, d.tool, &d.points, d.modifiers) {
        return;
    }
    match d.tool {
        Tool::ObjectSelection => crate::retouch_ui::finish_object_selection(app, d.start, [end[0], end[1]], &d.points, d.modifiers),
        t if crate::vector_ui::is_shape_tool(t) => crate::vector_ui::finish_shape(app, t, d.start, [end[0], end[1]], d.live),
        Tool::PathSelection => crate::vector_ui::path_selection_finish(app, d.start, [end[0], end[1]]),
        Tool::Type | Tool::VerticalType => crate::type_tool::pointer_up(app, d.start, [end[0], end[1]]),
        Tool::Brush | Tool::Pencil | Tool::Eraser => {
            let live = app.live_stroke.take();
            let mut p = stroke_params(app, d.tool, d.erase, &app.stylus.stroke_points(&d.points));
            if let Some(l) = &live {
                p["seed"] = json!(l.stroke.seed);
            }
            // Keep preview damage after handing its final pixels to the engine.
            let shown = live.map(|l| {
                let LiveStroke { stroke, doc, key, damage, .. } = l;
                let _ = stroke.prepare(&mut app.session, &p);
                (doc, key, damage)
            });
            // The regular command still validates, journals and creates undo history.
            if app.run(stroke_command(d.tool), p).is_ok()
                && let Some((doc, key, damage)) = shown
            {
                shown_as_document(app, doc, |k| {
                    let seen = if k == 0 { Some(0) } else { k.checked_sub(key).and_then(|v| usize::try_from(v).ok()) };
                    seen.is_some_and(|seen| damage.get(seen..).is_some())
                });
            }
        }
        Tool::RectMarquee | Tool::EllipseMarquee => {
            let Some(state) = app.session.active() else { return };
            let (a, b) = marquee_bounds_v80::bounded_corners(&app.ui.tool_options, &d, [end[0], end[1]], [state.doc.size.width, state.doc.size.height]);
            let [x0, y0, x1, y1] = marquee_px(a, b);
            if x1 - x0 < 2.0 || y1 - y0 < 2.0 {
                if app.session.is_enabled("select.deselect") {
                    let _ = app.run("select.deselect", json!({}));
                }
                return;
            }
            let mode = selection_mode(app, d.modifiers);
            let (aa, feather) = (app.ui.tool_options.anti_alias, app.ui.tool_options.feather);
            let _ = app.run("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0, "mode": mode, "ellipse": d.tool == Tool::EllipseMarquee, "antiAlias": aa, "feather": feather}));
        }
        Tool::Patch if crate::retouch_ui::patch_drags_selection(app, d.start, d.modifiers) => crate::retouch_ui::finish_patch(app, d.start, [end[0], end[1]]),
        Tool::ContentAwareMove if crate::retouch_ui::patch_drags_selection(app, d.start, d.modifiers) => {
            crate::retouch_ui::finish_content_aware_move(app, d.start, [end[0], end[1]])
        }
        Tool::Lasso | Tool::Patch | Tool::ContentAwareMove => {
            let pts: Vec<[f64; 2]> = d.points.iter().map(|p| [p[0], p[1]]).collect();
            if pts.len() >= 3 {
                let mode = selection_mode(app, d.modifiers);
                let o = &app.ui.tool_options;
                // The Patch and Content-Aware Move tools have no Feather in their options bar.
                let feather = if d.tool == Tool::Lasso { o.feather } else { 0.0 };
                let _ = app.run("select.lasso", json!({"points": pts, "mode": mode, "antiAlias": o.anti_alias, "feather": feather}));
            } else if app.session.is_enabled("select.deselect") {
                let _ = app.run("select.deselect", json!({}));
            }
        }
        Tool::Gradient => {
            if (end[0] - d.start[0]).abs() + (end[1] - d.start[1]).abs() >= 2.0 {
                let o = app.ui.tool_options.clone();
                let fg = app.session.tools.foreground;
                let bg = app.session.tools.background;
                let _ = app.run(
                    "paint.gradient",
                    json!({"from": [d.start[0], d.start[1]], "to": [end[0], end[1]], "style": o.gradient_style, "reverse": o.gradient_reverse, "dither": o.gradient_dither, "colors": [hex(fg), hex(bg)], "opacity": o.fill_opacity, "mode": o.gradient_blend_mode.label(), "target": paint_target(app)}),
                );
            }
        }
        Tool::Move => {
            let (dx, dy) = ((end[0] - d.start[0]).round(), (end[1] - d.start[1]).round());
            crate::move_ui::finish(app, dx, dy);
        }
        _ => {}
    }
}

/// Extra OS windows showing documents (multi-window / multi-monitor).
pub fn extra_windows(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::document_window_ui::show(app, ctx);
}

/// Selection mode from the options bar, overridden by modifier keys (⇧ add, ⌥ subtract, ⇧⌥ intersect).
/// The cursor badge announces the same mode (`tool_feedback`).
pub(crate) fn selection_mode(app: &PhotocraftApp, m: egui::Modifiers) -> &'static str {
    crate::tool_feedback::selection_mode(Tool::Lasso, app.ui.selection_mode, m)
}

/// A polygonal lasso click adds a vertex; clicking near the first vertex closes the polygon. The
/// first click fixes the selection mode; a new-selection polygon hides the old outline while it is
/// drawn, and replaces it in one history step when it closes.
fn polygon_click(app: &mut PhotocraftApp, x: f64, y: f64, mods: egui::Modifiers) {
    cancel_stale_polygon(app);
    let close = app
        .ui
        .polygon
        .first()
        .is_some_and(|p0| app.ui.polygon.len() >= 3 && ((p0[0] - x).powi(2) + (p0[1] - y).powi(2)).sqrt() < 8.0 / app.current_zoom().max(0.01) as f64);
    if close {
        commit_polygon(app);
        return;
    }
    if app.ui.polygon.is_empty() {
        app.ui.polygon_mode = selection_mode(app, mods).into();
        app.polygon_document = app.session.active().map(|st| st.doc.id);
    }
    let point = [x, y];
    // Ctrl-click is a click at the final endpoint followed by closure. With only the
    // start point placed it still adds a second point so the outline can continue.
    if polygon_close::only_control(mods) && app.ui.polygon.len() >= 2 {
        if app.ui.polygon.last() != Some(&point) && app.ui.polygon.first() != Some(&point) {
            app.ui.polygon.push(point);
        }
        if app.ui.polygon.len() >= 3 {
            commit_polygon(app);
        }
    } else {
        app.ui.polygon.push(point);
    }
}

pub(crate) fn cancel_polygon(app: &mut PhotocraftApp) {
    app.ui.polygon.clear();
    app.ui.polygon_mode.clear();
    app.polygon_document = None;
}

pub(crate) fn cancel_stale_polygon(app: &mut PhotocraftApp) {
    if app.polygon_document.is_some() && (app.ui.tool != Tool::PolygonLasso || app.polygon_document != app.session.active().map(|st| st.doc.id)) {
        cancel_polygon(app);
    }
}

/// A new-selection polygonal (or magnetic) lasso is being drawn, so the selection it will replace
/// is hidden.
pub fn polygon_replaces_selection(app: &PhotocraftApp) -> bool {
    (!app.ui.polygon.is_empty() && app.ui.polygon_mode == "replace") || crate::magnetic_lasso_ui::replaces_selection(app)
}

/// Close the polygonal lasso and make the selection in the mode it started in.
pub fn commit_polygon(app: &mut PhotocraftApp) {
    cancel_stale_polygon(app);
    let pts = std::mem::take(&mut app.ui.polygon);
    let mode = std::mem::take(&mut app.ui.polygon_mode);
    app.polygon_document = None;
    if pts.len() >= 3 {
        let mode = if mode.is_empty() { selection_mode(app, egui::Modifiers::NONE).to_owned() } else { mode };
        let o = &app.ui.tool_options;
        let _ = app.run("select.lasso", json!({"points": pts, "mode": mode, "antiAlias": o.anti_alias, "feather": o.feather}));
    }
}

/// Apply the crop tool's rectangle.
pub fn commit_crop(app: &mut PhotocraftApp) {
    let Some(r) = app.ui.crop_rect.take() else { return };
    // The untouched default frame crops nothing (Photoshop's ↵ on it does nothing).
    if std::mem::take(&mut app.crop.default_frame) {
        return;
    }
    let (x, y) = (r[0].round(), r[1].round());
    let (w, h) = ((r[2] - r[0]).round().max(1.0), (r[3] - r[1]).round().max(1.0));
    let delete = app.ui.tool_options.crop_delete;
    if app.run("image.crop", json!({"x": x, "y": y, "width": w, "height": h, "deleteCroppedPixels": delete})).is_ok()
        && let Some(i) = app.session.active_index()
    {
        app.ui.views[i].fit_pending = true;
    }
}

/// "mask" when the Layers panel targets (or the canvas shows) the active layer's mask, else "pixels".
pub fn paint_target(app: &PhotocraftApp) -> serde_json::Value {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let Some(st) = app.session.active() else { return json!("pixels") };
    // A targeted alpha channel (Channels panel) or Quick Mask mode wins over the layer.
    match st.channel_view.target {
        ChannelTarget::Alpha(i) if i < st.doc.channels.len() => return json!({ "channel": i }),
        ChannelTarget::Composite if st.doc.quick_mask.is_some() => return json!("quickMask"),
        _ => {}
    }
    let has_mask = st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.mask.is_some());
    // Viewing the mask (⌥-click its thumbnail, #196) paints the mask.
    let viewing = photocraft_engine::mask_view_cmds::current(st).is_some();
    json!(if (app.ui.mask_target || viewing) && has_mask { "mask" } else { "pixels" })
}

/// `#rrggbb` for an sRGB colour (the engine's colour parameter notation).
fn hex(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

#[cfg(test)]
#[path = "canvas/document_tabs_tests_v95.rs"]
mod document_tabs_tests_v95;

#[cfg(test)]
mod tests {
    #[test]
    fn windows_draws_its_own_crosshair() {
        // #737: Windows' inverting crosshair vanishes over mid-grey; the canvas draws one instead.
        let ctx = egui::Context::default();
        let painter = egui::Painter::new(ctx, egui::LayerId::background(), egui::Rect::EVERYTHING);
        let p = egui::pos2(10.0, 10.0);
        assert_eq!(super::visible_crosshair(egui::CursorIcon::Crosshair, &painter, p, true), egui::CursorIcon::None);
        assert_eq!(super::visible_crosshair(egui::CursorIcon::Crosshair, &painter, p, false), egui::CursorIcon::Crosshair);
        assert_eq!(super::visible_crosshair(egui::CursorIcon::Move, &painter, p, true), egui::CursorIcon::Move);
    }

    use super::*;

    fn scrollbar_test_frame(
        app: &mut PhotocraftApp,
        ctx: &egui::Context,
        viewport: egui::ViewportId,
        view: &mut View,
        primary: bool,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let rect = Rect::from_min_size(pos2(32.0, 32.0), vec2(200.0, 150.0));
        let mut input =
            egui::RawInput { viewport_id: viewport, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 250.0))), events, ..Default::default() };
        input.viewports.entry(viewport).or_default().focused = Some(true);
        let mut out = ctx.run_ui(input, |ui| {
            *view = canvas_view(app, ui, 0, rect, view.clone(), primary);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn native_canvas_omits_scrollbar_tracks_but_docked_canvas_keeps_them() {
        let rect = Rect::from_min_size(pos2(32.0, 32.0), vec2(200.0, 150.0));
        let (horizontal, vertical) = crate::scrollbars::bar_rects(rect, true, true);
        for primary in [false, true] {
            for viewport in [egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("native-scrollbar-test")] {
                let ctx = egui::Context::default();
                PhotocraftApp::setup_context(&ctx, Default::default());
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
                app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
                app.ui.extras.rulers = false;
                let mut view = View { rotation: 0.0, center: [200.0, 150.0], zoom: 2.0, doc_size: [400, 300], fit_pending: false };
                let out = scrollbar_test_frame(&mut app, &ctx, viewport, &mut view, primary, vec![]);
                let tracks =
                    out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if Some(r.rect) == horizontal || Some(r.rect) == vertical)).count();
                assert_eq!(tracks, if viewport == egui::ViewportId::ROOT { 2 } else { 0 }, "viewport={viewport:?}, primary={primary}");
            }
        }
    }

    #[test]
    fn native_canvas_without_scrollbars_still_pans_and_zooms() {
        for primary in [false, true] {
            let ctx = egui::Context::default();
            PhotocraftApp::setup_context(&ctx, Default::default());
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
            app.ui.extras.rulers = false;
            let viewport = egui::ViewportId::from_hash_of("native-scrollbar-navigation-test");
            let mut view = View { rotation: 0.0, center: [200.0, 150.0], zoom: 2.0, doc_size: [400, 300], fit_pending: false };
            let pointer = egui::Event::PointerMoved(pos2(100.0, 100.0));
            scrollbar_test_frame(&mut app, &ctx, viewport, &mut view, primary, vec![pointer.clone()]);
            let before = view.center;
            scrollbar_test_frame(
                &mut app,
                &ctx,
                viewport,
                &mut view,
                primary,
                vec![
                    pointer.clone(),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, 20.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(view.center[1] < before[1], "wheel must pan without scrollbar widgets, primary={primary}");
            let before = view.zoom;
            scrollbar_test_frame(&mut app, &ctx, viewport, &mut view, primary, vec![pointer, egui::Event::Zoom(1.2)]);
            assert!(view.zoom > before, "pinch must zoom without scrollbar widgets, primary={primary}");
        }
    }

    /// #569: displays 1 (sRGB) and 4 (Display P3) side by side, and a document filled with an
    /// sRGB colour.
    fn app_on_two_displays() -> PhotocraftApp {
        use photocraft_engine::color_cmds::resolve_profile;
        use photocraft_engine::display_color::Display;
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("edit.fill", json!({"color": "#cc8040"})).unwrap();
        let icc = |id: &str| Some(resolve_profile(id, None, None).unwrap().to_bytes());
        app.session.color.set_displays(Ok(vec![
            Display { id: 1, name: "A".into(), frame: [0.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("srgb") },
            Display { id: 4, name: "B".into(), frame: [100.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("display-p3") },
        ]));
        app
    }

    #[test]
    fn cpu_canvas_textures_are_per_display() {
        // Two windows of one document on different displays: each has its own texture of
        // monitor values, and drawing them in turn re-renders neither.
        let mut app = app_on_two_displays();
        let ctx = egui::Context::default();
        let id = app.session.documents()[0].doc.id;
        let a = ensure_texture(&mut app, &ctx, 0, Some(1)).unwrap().0;
        let b = ensure_texture(&mut app, &ctx, 0, Some(4)).unwrap().0;
        assert_ne!(a, b);
        app.perf.last_refresh = "";
        for _ in 0..3 {
            assert_eq!(ensure_texture(&mut app, &ctx, 0, Some(1)).unwrap().0, a);
            assert_eq!(ensure_texture(&mut app, &ctx, 0, Some(4)).unwrap().0, b);
        }
        assert_eq!(app.perf.last_refresh, "", "no re-render");
        let doc = app.session.documents()[0].doc.clone();
        assert!(canvas_display(&app, &doc, Some(1)).0.unwrap().is_identity());
        assert!(!canvas_display(&app, &doc, Some(4)).0.unwrap().is_identity());
        assert_ne!(app.canvases[&(id, 1)].tex_preview_key, app.canvases[&(id, 4)].tex_preview_key);
        // An edit updates both.
        app.run("edit.fill", json!({"color": "#2060c0"})).unwrap();
        ensure_texture(&mut app, &ctx, 0, Some(1));
        ensure_texture(&mut app, &ctx, 0, Some(4));
        let rev = app.session.documents()[0].revision;
        assert_eq!((app.canvases[&(id, 1)].tex_revision, app.canvases[&(id, 4)].tex_revision), (rev, rev));
    }

    #[test]
    fn gpu_display_luts_are_per_display() {
        let Ok(rs) = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let mut app = app_on_two_displays();
        app.set_wgpu(rs);
        let doc = app.session.documents()[0].doc.clone();
        let key = doc.id.0;
        // sRGB on the sRGB display needs no LUT; on the P3 display it does.
        assert_eq!(sync_display_lut(&mut app, &doc, key, Some(1)), 0);
        assert_eq!(sync_display_lut(&mut app, &doc, key, Some(4)), 1);
        let gpu = app.gpu.clone().unwrap();
        let (s1, s4) = (gpu.display_lut_signature(key, 1).unwrap(), gpu.display_lut_signature(key, 4).unwrap());
        assert_ne!(s1.0, s4.0);
        assert!(gpu.has_display_lut(key, 4) && !gpu.has_display_lut(key, 1));
        // Drawing one window leaves the other's LUT alone.
        for _ in 0..3 {
            assert_eq!(sync_display_lut(&mut app, &doc, key, Some(1)), 0);
            assert_eq!(sync_display_lut(&mut app, &doc, key, Some(4)), 1);
        }
        assert_eq!((gpu.display_lut_signature(key, 1), gpu.display_lut_signature(key, 4)), (Some(s1), Some(s4)));
        assert!(gpu.has_display_lut(key, 4));
        // The shared texture's key is the same for both displays.
        assert_eq!(texture_key(canvas_display(&app, &doc, Some(1)).0.as_deref()), texture_key(canvas_display(&app, &doc, Some(4)).0.as_deref()));
    }

    #[test]
    fn tab_context_uses_clicked_document_and_existing_close_commands() {
        let items = tab_context_items(2, 3);
        assert_eq!(items.iter().map(|(_, id, _, _)| *id).collect::<Vec<_>>(), ["file.close", "file.closeOthers", "file.closeAll"]);
        assert_eq!(items[0].2, json!({"document": 2}));
        assert_eq!(items[1].2, json!({"document": 2}));
        assert_eq!(items[2].2, json!({}));
        assert!(!tab_context_items(0, 1)[1].3);
        assert!(items.iter().all(|(_, id, _, _)| photocraft_engine::commands::find(id).is_some()));
    }

    /// Photoshop's document tab × is after the title on Windows and Linux, before it on macOS (#619).
    #[test]
    fn document_tab_close_button_sits_on_the_platform_side() {
        use egui::os::OperatingSystem as Os;
        use egui_kittest::kittest::Queryable;
        for (os, after_title) in [(Os::Windows, true), (Os::Nix, true), (Os::Mac, false)] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.sync_views();
            // Drawn from the second frame, once the Pro theme is set.
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(600.0, 40.0)).build_ui_state(
                |ui, (app, ready): &mut (PhotocraftApp, bool)| {
                    if *ready {
                        tabs(app, ui);
                    }
                },
                (app, false),
            );
            PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Pro);
            h.ctx.set_os(os);
            h.state_mut().1 = true;
            h.run_steps(2);
            let tab = h.get_by_label_contains("Untitled @").rect();
            let x = h.get_by_label("Close").rect();
            assert!(tab.contains_rect(x), "{os:?}: the × is inside its tab");
            assert_eq!(x.center().x > tab.center().x, after_title, "{os:?}: × at {x:?} in tab {tab:?}");
            h.get_by_label("Close").click();
            h.run_steps(2);
            assert!(h.state().0.session.documents().is_empty(), "{os:?}: the × closes the document");
        }
    }

    #[test]
    fn tab_close_others_prompts_for_unsaved_nonactive_document() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8, "name": "Keep"})).unwrap();
        app.run("file.new", json!({"width": 8, "height": 8, "name": "Edited"})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        assert_eq!(app.session.active_index(), Some(1));
        let (_, id, params, _) = tab_context_items(0, 2)[1].clone();
        crate::menus::invoke(&mut app, &egui::Context::default(), id, params).unwrap();
        assert!(app.discard.is_some(), "close others must ask before discarding the edited tab");
        assert_eq!(app.session.documents().len(), 2);
    }

    #[test]
    fn wayland_start_screen_hint_does_not_claim_file_drop_works() {
        assert_ne!(crate::home_ui::drop_hint(true), crate::home_ui::drop_hint(false));
    }

    #[test]
    fn coalesced_pen_moves_keep_individual_pressure_and_gesture_boundaries() {
        use egui::{Event, PointerButton, TouchPhase, pos2};
        let p = pos2(5., 8.);
        let touch = |phase, force| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: p, force: Some(force) };
        let button = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let events = vec![
            touch(TouchPhase::Start, 0.1),
            Event::PointerMoved(p),
            button(true),
            touch(TouchPhase::Move, 0.25),
            Event::PointerMoved(p),
            touch(TouchPhase::Move, 0.9),
            Event::PointerMoved(p),
            touch(TouchPhase::Move, 0.3),
            Event::PointerMoved(p),
            button(false),
            Event::PointerMoved(p),
        ];
        assert_eq!(pointer_start_pressure(&events, p, 0.3, true), 0.1);
        assert_eq!(pointer_pressures(&events, PointerButton::Primary, false, 0.3, true), vec![(p, 0.25), (p, 0.9), (p, 0.3)]);
        assert_eq!(pointer_pressures(&events, PointerButton::Primary, false, 0.3, false), vec![(p, 1.); 3]);
        assert_eq!(pointer_pressures(&[Event::PointerMoved(p)], PointerButton::Primary, true, 1., true), vec![(p, 1.)]);
    }

    #[test]
    fn pointer_moves_are_bounded_by_the_press_and_release() {
        use egui::{Event, PointerButton, pos2};
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let events = [
            Event::PointerMoved(pos2(1.0, 0.0)),
            button(pos2(2.0, 0.0), true),
            Event::PointerMoved(pos2(3.0, 0.0)),
            Event::PointerMoved(pos2(4.0, 0.0)),
            button(pos2(5.0, 0.0), false),
            Event::PointerMoved(pos2(6.0, 0.0)),
        ];
        // The press is in this frame: only the moves between press and release count.
        assert_eq!(pointer_moves(&events, PointerButton::Primary, false), vec![pos2(3.0, 0.0), pos2(4.0, 0.0)]);
        // The button was already down when the frame began: the move before the release counts,
        // the one after it does not.
        assert_eq!(pointer_moves(&events, PointerButton::Primary, true), vec![pos2(1.0, 0.0), pos2(3.0, 0.0), pos2(4.0, 0.0)]);
    }

    #[test]
    fn duplicate_emulated_pen_moves_are_coalesced() {
        use egui::{Event, PointerButton, pos2};
        let p = pos2(4.0, 7.0);
        let button = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let events = [
            button(true),
            Event::PointerMoved(p),
            Event::PointerMoved(p),
            Event::PointerMoved(pos2(5.0, 7.0)),
            Event::PointerMoved(pos2(5.0, 7.0)),
            button(false),
        ];
        assert_eq!(pointer_moves(&events, PointerButton::Primary, false), vec![p, pos2(5.0, 7.0)]);
    }

    #[test]
    fn freehand_tools_are_the_ones_that_follow_a_path() {
        for t in [
            Tool::Brush,
            Tool::Pencil,
            Tool::MixerBrush,
            Tool::Eraser,
            Tool::BackgroundEraser,
            Tool::CloneStamp,
            Tool::Smudge,
            Tool::Dodge,
            Tool::Lasso,
            Tool::QuickSelection,
        ] {
            assert!(freehand_tool(t), "{t:?} paints or retouches along a path");
        }
        for t in [Tool::Move, Tool::Eyedropper, Tool::Gradient, Tool::Crop, Tool::RectMarquee, Tool::Type, Tool::Hand] {
            assert!(!freehand_tool(t), "{t:?} is driven by the pointer's latest position");
        }
    }

    #[test]
    fn clone_stamp_centre_appears_only_with_option() {
        assert!(!brush_tip_centre(Tool::CloneStamp, false, false, 20.0));
        assert!(brush_tip_centre(Tool::CloneStamp, true, false, 20.0));
        assert!(brush_tip_centre(Tool::Healing, true, false, 20.0));
        assert!(!brush_tip_centre(Tool::Healing, false, false, 20.0));
        assert!(brush_tip_centre(Tool::CloneStamp, false, true, 20.0));
        assert!(!brush_tip_centre(Tool::QuickSelection, false, false, 20.0));
        assert!(!brush_tip_centre(Tool::BackgroundEraser, false, false, 2.0));
        assert!(!brush_tip_centre(Tool::Brush, false, false, 20.0));
    }

    #[test]
    fn view_transform_roundtrip() {
        for flip in [false, true] {
            let xf = ViewXform { rotation: 0.0, rect: Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0)), zoom: 2.5, center: [320.0, 240.0], flip };
            let s = xf.to_screen(10.0, 20.0);
            let d = xf.to_doc(s);
            assert!((d[0] - 10.0).abs() < 1e-3 && (d[1] - 20.0).abs() < 1e-3);
            assert_eq!(xf.to_screen(320.0, 240.0), xf.rect.center());
            // Flipped, document x grows to the left.
            assert_eq!(xf.to_screen(330.0, 240.0).x > xf.rect.center().x, !flip);
            let r = xf.doc_rect(DRect::new(0, 0, 10, 10));
            assert!(r.width() > 0.0 && r.height() > 0.0);
        }
    }

    #[test]
    fn eyedropper_drag_updates_the_sampled_colour() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 20, 20], "fill": "#ff0000"})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [20, 0, 20, 20], "fill": "#00ff00"})).unwrap();
        app.ui.tool = Tool::Eyedropper;

        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, egui::Modifiers::NONE);
        assert!(app.session.tools.foreground[0] > 0.99 && app.session.tools.foreground[1] < 0.01);

        tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 10.0, pressure: 1.0 }, egui::Modifiers::NONE);
        assert!(app.session.tools.foreground[1] > 0.99 && app.session.tools.foreground[0] < 0.01);
    }

    #[test]
    fn eyedropper_reuses_cached_pixel_and_skips_same_colour_command() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
        app.ui.tool = Tool::Eyedropper;
        tool_event(&mut app, ToolEvent::Down { x: 5.0, y: 5.0, pressure: 1.0 }, egui::Modifiers::NONE);
        let journal_after_first = app.session.journal.len();
        tool_event(&mut app, ToolEvent::Move { x: 5.0, y: 5.0, pressure: 1.0 }, egui::Modifiers::NONE);
        assert_eq!(app.session.journal.len(), journal_after_first, "a stationary pen must not dispatch duplicate colour commands");
        assert_eq!(app.info_sample.map(|((x, y, _), _)| (x, y)), Some((5, 5)));
    }

    #[test]
    fn alt_with_a_painting_tool_samples_the_foreground_instead_of_painting() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 20, 20], "fill": "#ff0000"})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [20, 0, 20, 20], "fill": "#00ff00"})).unwrap();
        let alt = egui::Modifiers::ALT;
        for tool in [Tool::Brush, Tool::Pencil, Tool::Gradient, Tool::PaintBucket] {
            app.ui.tool = tool;
            app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 1.0, 1.0], "background": [1.0, 1.0, 1.0, 1.0]})).unwrap();
            let rev = app.session.active().unwrap().revision;
            tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, alt);
            assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "{tool:?}: ⌥-click sets the foreground");
            // A drag keeps sampling, even after ⌥ is let go; the background is untouched.
            tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 10.0, pressure: 1.0 }, egui::Modifiers::NONE);
            assert_eq!(app.session.tools.foreground, [0.0, 1.0, 0.0, 1.0], "{tool:?}");
            tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 10.0 }, egui::Modifiers::NONE);
            assert_eq!(app.session.tools.background, [1.0, 1.0, 1.0, 1.0]);
            assert_eq!(app.session.active().unwrap().revision, rev, "{tool:?}: sampling must not edit the document");
            assert!(app.drag.is_none() && !app.alt_sampling);
        }
        // Agents get the same through `ui.pointer` (MCP `ui_pointer`).
        app.ui.tool = Tool::Brush;
        let ctx = egui::Context::default();
        let events = json!([{"kind": "down", "x": 10, "y": 10}, {"kind": "up", "x": 10, "y": 10}]);
        let (req, _rx) = crate::control::ControlRequest::new("ui.pointer", json!({"modifiers": {"alt": true}, "events": events}));
        let _ = crate::control::handle(&mut app, &ctx, &req);
        assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
        app.run("tools.setColors", json!({"foreground": [0.0, 1.0, 0.0, 1.0]})).unwrap();
        // Without ⌥ the Brush paints again, and ⌥ pressed mid-stroke doesn't switch to sampling.
        app.run("layer.new.layer", json!({})).unwrap();
        let rev = app.session.active().unwrap().revision;
        tool_event(&mut app, ToolEvent::Down { x: 5.0, y: 5.0, pressure: 1.0 }, egui::Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 5.0, pressure: 1.0 }, alt);
        tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 5.0 }, alt);
        assert_eq!(app.session.tools.foreground, [0.0, 1.0, 0.0, 1.0]);
        assert!(app.session.active().unwrap().revision > rev, "the stroke was painted");
        // Control+Alt stays the brush-resize gesture, never a sample.
        assert!(!alt_samples(Tool::Brush, egui::Modifiers { alt: true, ctrl: true, ..Default::default() }));
        assert!(!alt_samples(Tool::Eraser, alt), "⌥ with the Eraser is not the Eyedropper");
    }

    #[test]
    fn brush_drag_shows_the_real_stroke_and_commits_it() {
        // The drag used to draw a hard, flat stand-in and only showed the soft brush on release.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 120, "height": 60, "background": "transparent"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 0.0}})).unwrap();
        app.ui.tool = Tool::Brush;
        let m = egui::Modifiers::NONE;
        let alpha = |d: &Document, x, y| d.layers[0].surface().unwrap().rgba(x, y)[3];
        let rev = app.session.documents()[0].revision;
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 30.0, pressure: 1.0 }, m);
        for x in [40.0, 70.0, 100.0] {
            tool_event(&mut app, ToolEvent::Move { x, y: 30.0, pressure: 1.0 }, m);
        }
        let (shown, key) = display_doc(&mut app, 0);
        assert_ne!(key, 0);
        assert!(alpha(&shown, 40, 30) > 0.5 && (0.01..0.5).contains(&alpha(&shown, 40, 38)), "soft stroke while drawing");
        assert_eq!(alpha(&app.session.documents()[0].doc, 40, 30), 0.0, "not committed yet");
        // The canvas redraws only what the stroke touched.
        let dk = canvas_display(&app, &app.session.documents()[0].doc, None).1;
        let d = damage_since(&app, 0, (rev, dk), (rev, key), dk, None).unwrap();
        assert!(d.contains(40, 30) && !d.contains(40, 2) && d.width() < 120, "{d:?}");
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 30.0 }, m);
        let doc = app.session.documents()[0].doc.clone();
        assert!(app.live_stroke.is_none() && display_doc(&mut app, 0).1 == 0);
        assert_eq!((alpha(&doc, 40, 30), alpha(&doc, 40, 38)), (alpha(&shown, 40, 30), alpha(&shown, 40, 38)), "commit matches the preview");
    }

    #[test]
    fn live_stroke_uses_pen_tilt_and_updates_a_reduced_texture_partially() {
        // Pen tilt drives the size; the preview must use the tilt the commit gets. The document
        // is wider than MAX_TEXTURE, so the CPU texture is reduced (factor 2) and each step
        // must update only the reduced pixels it touched.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = egui::Context::default();
        app.run("file.new", json!({"width": 4097, "height": 90, "background": "transparent"})).unwrap();
        let tilt = json!({"size": 30, "hardness": 1.0, "spacing": 0.05, "shapeDynamics": {"enabled": true, "size": {"control": "penTilt"}}});
        app.run("tools.setBrush", json!({ "brush": tilt })).unwrap();
        app.ui.tool = Tool::Brush;
        assert_eq!(ensure_texture(&mut app, &ctx, 0, None).map(|t| t.1), Some(0.5));
        let m = egui::Modifiers::NONE;
        app.stylus.feed.set(Some(crate::stylus::PenSample { pressure: 1.0, tilt_x: 60.0, tilt_y: 0.0, rotation: 0.0, eraser: false }));
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 45.0, pressure: 1.0 }, m);
        for x in [300.0, 600.0, 900.0] {
            tool_event(&mut app, ToolEvent::Move { x, y: 45.0, pressure: 1.0 }, m);
            ensure_texture(&mut app, &ctx, 0, None);
            assert_eq!(app.perf.last_refresh, "rect");
            assert!(app.perf.last_refresh_px < 4097 * 90 / 4, "{}", app.perf.last_refresh_px);
        }
        let shown = display_doc(&mut app, 0).0;
        tool_event(&mut app, ToolEvent::Up { x: 900.0, y: 45.0 }, m);
        ensure_texture(&mut app, &ctx, 0, None);
        assert_eq!(app.perf.last_refresh, "rect", "the commit refreshes only the stroke");
        let doc = app.session.documents()[0].doc.clone();
        let (a, b) = (doc.layers[0].surface().unwrap(), shown.layers[0].surface().unwrap());
        // 60° tilt shrinks the dab well below 30 px: the preview shows that size, as committed.
        assert!(a.rgba(500, 45)[3] > 0.5 && a.rgba(500, 45 + 12)[3] == 0.0);
        // (The smoothed tail catches up to the end point only when the stroke finishes.)
        assert!((0..90).all(|y| (0..700).all(|x| a.rgba(x, y) == b.rgba(x, y))), "commit matches the preview");
    }

    /// Brush drag along y = 40 with one canvas frame per pointer move; returns the document the
    /// canvas showed at the last move, the committed one, and whether the release refreshed only
    /// the stroke's rectangle.
    fn drag_frames(smoothing: f32, xs: &[f64]) -> (std::sync::Arc<Document>, std::sync::Arc<Document>, bool, PhotocraftApp) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = egui::Context::default();
        app.run("file.new", json!({"width": 200, "height": 80, "background": "transparent"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 0.5}})).unwrap();
        // What the options bar's Smoothing field writes.
        app.session.tools.brush.smoothing.amount = smoothing;
        app.ui.tool = Tool::Brush;
        ensure_texture(&mut app, &ctx, 0, None);
        let m = egui::Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 40.0, pressure: 1.0 }, m);
        for &x in xs {
            tool_event(&mut app, ToolEvent::Move { x, y: 40.0 + (x / 7.0).sin() * 8.0, pressure: 1.0 }, m);
            ensure_texture(&mut app, &ctx, 0, None);
        }
        let live = display_doc(&mut app, 0).0;
        let last = *xs.last().unwrap();
        tool_event(&mut app, ToolEvent::Up { x: last, y: 40.0 + (last / 7.0).sin() * 8.0 }, m);
        let (next, key) = display_doc(&mut app, 0);
        assert_eq!(key, 0, "the frame after release shows the committed document");
        ensure_texture(&mut app, &ctx, 0, None);
        let partial = app.perf.last_refresh == "rect";
        (live, next, partial, app)
    }

    fn same_pixels(a: &Document, b: &Document) -> bool {
        let (a, b) = (a.layers[0].surface().unwrap(), b.layers[0].surface().unwrap());
        (0..80).all(|y| (0..200).all(|x| a.rgba(x, y) == b.rgba(x, y)))
    }

    #[test]
    fn release_shows_nothing_new_without_smoothing() {
        // #73: at 0 % the stroke follows the pointer; the last frame drawn while dragging is
        // exactly the committed stroke, so release changes nothing on screen.
        let (live, done, partial, app) = drag_frames(0.0, &[40.0, 70.0, 100.0, 130.0, 160.0]);
        assert!(same_pixels(&live, &done), "preview at the last move = committed stroke");
        assert!(partial, "the handover refreshes only the stroke");
        let p = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").map(|(_, p)| p.clone()).unwrap();
        assert!(p.get("smoothing").is_none(), "the commit uses the session brush's smoothing, not a hard-coded one");
    }

    #[test]
    fn smoothed_stroke_shows_its_catch_up_tail_while_drawing() {
        // #73: with smoothing the brush lags behind the pointer and catches up at the end; the
        // preview draws that tail live, so no frame after release is missing the end.
        let xs = [30.0, 50.0, 70.0, 90.0, 110.0, 130.0, 150.0, 170.0];
        let (live, done, partial, _) = drag_frames(0.5, &xs);
        assert!(same_pixels(&live, &done), "preview at the last move = committed stroke, tail included");
        assert!(partial);
        let end = |d: &Document| (0..200).rev().find(|&x| (0..80).any(|y| d.layers[0].surface().unwrap().rgba(x, y)[3] > 0.0)).unwrap();
        assert!(end(&live) >= 170, "the end reaches the pointer while drawing ({})", end(&live));
        // The options-bar value reaches the stroke: 50 % smooths the wiggle, 0 % doesn't.
        let (_, rough, _, _) = drag_frames(0.0, &xs);
        assert!(!same_pixels(&rough, &done), "smoothing changes the stroke");
        // And the commit is what `paint.stroke` gives with that smoothing.
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 200, "height": 80, "background": "transparent"})).unwrap();
        s.execute("tools.setBrush", json!({"brush": {"size": 16, "hardness": 0.5, "smoothing": {"amount": 0.5}}})).unwrap();
        let mut pts = vec![json!([10.0, 40.0, 1.0])];
        pts.extend(xs.iter().map(|&x| json!([x, 40.0 + (x / 7.0).sin() * 8.0, 1.0])));
        // (Round tips without dynamics draw the same for any seed.)
        s.execute("paint.stroke", json!({"points": pts, "seed": 0})).unwrap();
        assert!(same_pixels(&s.active().unwrap().doc, &done));
    }

    #[test]
    fn smoothing_preview_redraws_the_tail_each_step() {
        // The tail drawn at one step must not linger once the brush moves on: a sharp turn would
        // leave a stale tail behind if it weren't restored.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 200, "height": 120, "background": "transparent"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 10, "hardness": 1.0, "smoothing": {"amount": 0.6}}})).unwrap();
        app.ui.tool = Tool::Brush;
        let m = egui::Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 20.0, pressure: 1.0 }, m);
        for (x, y) in [(60.0, 20.0), (110.0, 20.0), (110.0, 70.0), (110.0, 110.0), (60.0, 110.0)] {
            tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
        }
        let live = display_doc(&mut app, 0).0;
        tool_event(&mut app, ToolEvent::Up { x: 60.0, y: 110.0 }, m);
        let done = app.session.documents()[0].doc.clone();
        let (a, b) = (live.layers[0].surface().unwrap(), done.layers[0].surface().unwrap());
        assert!((0..120).all(|y| (0..200).all(|x| a.rgba(x, y) == b.rgba(x, y))), "no stale tails in the preview");
    }

    /// Shapes the drag preview paints for `app` this frame.
    fn drag_preview_shapes(app: &mut PhotocraftApp, ctx: &egui::Context, zoom: f32) -> Vec<egui::epaint::ClippedShape> {
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx();
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(rect);
            let xf = ViewXform { rotation: 0.0, rect, zoom, center: [60.0, 30.0], flip: false };
            draw_drag_preview(app, &painter, &xf);
        });
        let egui::FullOutput { mut textures_delta, shapes, .. } = out;
        textures_delta.clear();
        shapes
    }

    #[test]
    fn brush_drags_paint_no_stand_in_shape_over_the_canvas() {
        // #189: v0.1 drew the stroke being dragged as a foreground-coloured egui polyline as wide
        // as the brush; zoomed in, egui tessellated it into hard black wedges fanning out from the
        // start. The canvas shows the real stroke (`LiveStroke`) and nothing is drawn over it.
        let ctx = egui::Context::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 120, "height": 60})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 30, "hardness": 0.0}})).unwrap();
        for tool in [Tool::Brush, Tool::Eraser] {
            app.ui.tool = tool;
            let idle = drag_preview_shapes(&mut app, &ctx, 12.0).len();
            tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 30.0, pressure: 1.0 }, egui::Modifiers::NONE);
            for i in 1..40 {
                let t = f64::from(i);
                tool_event(&mut app, ToolEvent::Move { x: 20.0 + t, y: 30.0 + (t / 3.0).sin() * 4.0, pressure: 1.0 }, egui::Modifiers::NONE);
            }
            assert!(app.live_stroke.is_some(), "{tool:?}: the canvas shows the live stroke");
            assert_eq!(drag_preview_shapes(&mut app, &ctx, 12.0).len(), idle, "{tool:?}: no overlay while dragging");
            tool_event(&mut app, ToolEvent::Up { x: 59.0, y: 30.0 }, egui::Modifiers::NONE);
        }
    }

    #[test]
    fn retouch_drags_show_the_footprint_without_wedges() {
        // The retouching tools' trail was the same brush-wide polyline (#189): now a mask of the
        // footprint, with nothing outside the brush radius of the path, however small the steps.
        let ctx = egui::Context::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 120, "height": 60})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 30}})).unwrap();
        app.ui.tool = Tool::Dodge;
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 30.0, pressure: 1.0 }, egui::Modifiers::NONE);
        let mut pts = vec![[20.0, 30.0]];
        for i in 1..80 {
            let t = f64::from(i) * 0.5;
            let p = [20.0 + t, 30.0 + (t / 2.0).sin() * 3.0];
            tool_event(&mut app, ToolEvent::Move { x: p[0], y: p[1], pressure: 1.0 }, egui::Modifiers::NONE);
            pts.push(p);
            if i % 20 == 0 {
                // One mesh for the trail, however long the drag.
                let shapes = drag_preview_shapes(&mut app, &ctx, 12.0);
                assert!(!shapes.iter().any(|s| matches!(s.shape, egui::Shape::Path(_))), "no polyline");
            }
        }
        drag_preview_shapes(&mut app, &ctx, 12.0);
        let trail = app.trail.as_ref().unwrap();
        assert_eq!(trail.scale(), 1.0);
        for y in 0..60 {
            for x in 0..120 {
                let d = pts.iter().map(|p| (x as f64 + 0.5 - p[0]).hypot(y as f64 + 0.5 - p[1])).fold(f64::MAX, f64::min);
                if d < 14.0 {
                    assert_eq!(trail.coverage(x, y), 255, "({x}, {y}) inside the footprint");
                } else if d > 16.0 {
                    assert_eq!(trail.coverage(x, y), 0, "({x}, {y}) outside the footprint");
                }
            }
        }
        tool_event(&mut app, ToolEvent::Up { x: 59.5, y: 30.0 }, egui::Modifiers::NONE);
        drag_preview_shapes(&mut app, &ctx, 12.0);
        assert!(app.trail.is_none(), "the trail ends with the drag");
    }

    #[test]
    fn mixer_preview_has_no_circular_retouch_overlay() {
        let ctx = egui::Context::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":120,"height":60})).unwrap();
        app.ui.tool = Tool::MixerBrush;
        tool_event(&mut app, ToolEvent::Down { x: 20., y: 30., pressure: 1. }, egui::Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 70., y: 30., pressure: 1. }, egui::Modifiers::NONE);
        let shapes = drag_preview_shapes(&mut app, &ctx, 1.);
        assert!(app.trail.is_none());
        assert!(shapes.is_empty(), "actual mixer rendering supplies its own footprint");
    }

    #[test]
    fn layer_style_dialog_previews_live_and_cancel_restores() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let fx = |d: &Document| d.layers.iter().map(|l| l.effects.items.len()).sum::<usize>();
        let id = crate::layer_style::open(&mut app, Some("colorOverlay")).unwrap();
        let (shown, key) = display_doc(&mut app, 0);
        assert_eq!((fx(&shown), fx(&app.session.documents()[0].doc)), (1, 0), "previewed, not committed");
        // Adding a stroke through the dialog's instance list re-renders the canvas.
        if let Some(d) = app.ui.dialog_mut(id) {
            d.fields["effects"].as_array_mut().unwrap().push(json!({"id": "fx9", "kind": "stroke", "on": true, "params": {"size": 3}}));
        }
        let (shown, key2) = display_doc(&mut app, 0);
        assert_eq!(fx(&shown), 2);
        assert_ne!(key, key2, "an edit re-renders the canvas");
        app.ui.close_dialog(id);
        let (shown, key) = display_doc(&mut app, 0);
        assert_eq!((fx(&shown), key), (0, 0));
        assert!(app.style_preview.is_none());
    }

    #[test]
    fn zoom_steps_monotone() {
        assert_eq!(zoom_step(1.0, 1), 2.0);
        assert_eq!(zoom_step(1.0, -1), 0.6667);
        assert_eq!(zoom_step(0.4, 1), 0.5);
        assert_eq!(zoom_step(32.0, 1), 32.0);
    }

    #[test]
    fn damage_grows_by_nested_effect_reach() {
        use photocraft_doc::{Effect, Layer};
        let fmt = photocraft_color::PixelFormat::RGBA8;
        assert_eq!(effect_reach(&[Layer::raster("plain", fmt)]), 0);
        let mut inner = Layer::raster("inner", fmt);
        inner.effects.items.push(Effect::default_drop_shadow());
        let m = photocraft_compose::effects::margin(&inner);
        let mut group = Layer::group("g", vec![inner.clone()]);
        group.effects.items.push(Effect::default_drop_shadow());
        assert_eq!(effect_reach(std::slice::from_ref(&inner)), m);
        // A child's edit moves the group's shape, whose effects reach further.
        assert_eq!(effect_reach(&[group.clone()]), 2 * m);
        group.visible = false;
        assert_eq!(effect_reach(&[group]), 0);
    }
}

#[cfg(test)]
mod transform_controls_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn move_transform_controls_start_free_transform_for_vector_shapes() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 30, 80, 40], "fill": "#ff0000"})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_show_transform = true;

        let xf = ViewXform { rotation: 0.0, rect: Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0)), zoom: 1.0, center: [100.0, 100.0], flip: false };
        let r = transform_controls_rect(&app, &xf).expect("shape layers have transform bounds");
        assert!(transform_controls_hit(r, r.right_bottom()));

        let ctx = egui::Context::default();
        assert!(begin_transform_controls_at(&mut app, &ctx, &xf, r.right_bottom()));
        let t = app.ui.transform.as_ref().expect("control press starts Free Transform");
        assert_eq!(t.rect, [20.0, 30.0, 100.0, 70.0]);
    }

    #[test]
    fn transform_control_hit_keeps_move_interior_free_and_has_rotation_band() {
        let r = Rect::from_min_max(pos2(20.0, 30.0), pos2(100.0, 70.0));
        assert!(transform_controls_hit(r, r.left_top()));
        assert!(transform_controls_hit(r, pos2(60.0, 18.0)));
        assert!(!transform_controls_hit(r, r.center()));
        assert!(!transform_controls_hit(r, pos2(60.0, 4.0)));
    }

    #[test]
    fn rotated_square_move_handles_do_not_collapse_and_remain_clickable() {
        for rotation in [23.0, 45.0, 90.0] {
            for flip in [false, true] {
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
                app.run("file.new", json!({"width":200,"height":200})).unwrap();
                app.run("shape.create", json!({"kind":"rect","rect":[20,30,80,80],"fill":"#ff0000"})).unwrap();
                app.sync_views();
                app.ui.tool = Tool::Move;
                app.ui.tool_options.move_show_transform = true;
                let xf = ViewXform { rotation, rect: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0)), zoom: 2.0, center: [100.0, 100.0], flip };
                let r = transform_controls_rect(&app, &xf).unwrap();
                assert!((r.width() - 160.0).abs() < 0.001 && (r.height() - 160.0).abs() < 0.001);
                let corners = rotated_rect_points(&xf, r);
                assert!((corners[0].distance(corners[1]) - 160.0).abs() < 0.001);
                assert!((corners[1].distance(corners[2]) - 160.0).abs() < 0.001);
                assert!(begin_transform_controls_at(&mut app, &egui::Context::default(), &xf, corners[2]));
                assert_eq!(app.ui.transform.as_ref().unwrap().rect, [20.0, 30.0, 100.0, 110.0]);
            }
        }
    }

    #[test]
    fn rotated_marquee_and_crop_geometry_remains_on_document_bounds() {
        for rotation in [23.0, 45.0, 90.0] {
            for flip in [false, true] {
                let xf = ViewXform { rotation, rect: Rect::from_min_size(pos2(16.0, 16.0), vec2(600.0, 400.0)), zoom: 1.5, center: [200.0, 150.0], flip };
                let flat = ViewXform { rotation: 0.0, ..xf };
                let r = Rect::from_two_pos(flat.to_screen(20.0, 30.0), flat.to_screen(100.0, 70.0));
                for p in rotated_rect_points(&xf, r) {
                    let d = xf.to_doc(p);
                    assert!((d[0] - 20.0).abs().min((d[0] - 100.0).abs()) < 0.001);
                    assert!((d[1] - 30.0).abs().min((d[1] - 70.0).abs()) < 0.001);
                }
                for p in crate::tool_feedback::ellipse_points(r) {
                    let d = xf.to_doc(rotate_screen_point(&xf, p));
                    let equation = ((d[0] - 60.0) / 40.0).powi(2) + ((d[1] - 50.0) / 20.0).powi(2);
                    assert!((equation - 1.0).abs() < 0.001, "ellipse remains in document coordinates");
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "canvas/cursor_latency_tests.rs"]
mod cursor_latency_tests;

/// Escape/cancel for a Move-tool selected-pixel preview. The real document has
/// not been edited; Undo consumes only the temporary floating piece.
pub(crate) fn cancel_selection_move(app: &mut PhotocraftApp) -> bool {
    if !app.drag.as_ref().is_some_and(|d| d.tool == Tool::Move && d.sel_move == Some(true)) {
        return false;
    }
    if app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some()) {
        let _ = app.run("edit.undo", json!({}));
    }
    app.drag = None;
    app.move_preview = None;
    crate::move_mods::finish(app);
    true
}

#[cfg(test)]
#[path = "selection_move_tests_v59.rs"]
mod selection_move_tests_v59;

#[cfg(test)]
#[path = "selection_copy_tests_v81.rs"]
mod selection_copy_tests_v81;

#[cfg(test)]
#[path = "enhanced_controls_tests_v78.rs"]
mod enhanced_controls_tests_v78;

#[cfg(test)]
#[path = "canvas/input_frame_tests_v84.rs"]
mod input_frame_tests_v84;

#[cfg(test)]
#[path = "canvas/transform_input_tests_v85.rs"]
mod transform_input_tests_v85;
