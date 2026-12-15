//! Window › Gradients, Patterns (tabs of the Color card, as in Photoshop's Essentials workspace),
//! Styles, Shapes, Tool Presets and Clone Source (floating panels).
//!
//! The preset panels share one browser: folders with disclosure triangles, a thumbnail grid (or a
//! list when the size slider is at its minimum), a rename field, a context menu (Rename, Delete,
//! Move to group) and the Photoshop footer (size slider · New Group · New · Delete). Clicking a
//! preset selects it, double-clicking or dragging it onto the canvas applies it. Every action is
//! an engine command (`gradient.presets.*`, `pattern.presets.*`, `style.presets.*`,
//! `shape.presets.*`, `tool.presets.*`, `cloneSource.*`); this module only draws and dispatches.

use crate::theme::palette::ScrollAreaPaletteExt;
use std::collections::{BTreeMap, BTreeSet};

use egui::{Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::Tokens;

/// Panel state (serde, so the control channel can read and drive it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetUi {
    /// Floating panels.
    pub styles: bool,
    pub shapes: bool,
    pub tool_presets: bool,
    pub clone_source: bool,
    /// Thumbnail size per panel (px; the minimum shows a list).
    pub sizes: BTreeMap<String, f32>,
    /// Folders whose open state differs from the default (only the first folder starts open).
    pub toggled: BTreeSet<String>,
    /// Selected preset per panel (by name / pattern id).
    pub selected: BTreeMap<String, String>,
    /// Tool Presets: Current Tool Only.
    pub current_tool_only: bool,
    pub tool_sort_by_tool: bool,
    pub tool_list_view: ToolPresetView,
    pub manager: bool,
    pub manager_tools: bool,
    pub manager_search: String,
    pub manager_selected: BTreeSet<String>,
    pub manager_category: String,
    pub manager_anchor: Option<String>,
    /// Custom Shape tool: the shape it draws.
    pub custom_shape: String,
    /// In-place rename: (panel, preset or "group:<name>", text).
    #[serde(skip)]
    pub renaming: Option<(String, String, String)>,
}

impl Default for PresetUi {
    fn default() -> Self {
        Self {
            styles: false,
            shapes: false,
            tool_presets: false,
            clone_source: false,
            sizes: Default::default(),
            toggled: Default::default(),
            selected: Default::default(),
            current_tool_only: true,
            tool_sort_by_tool: false,
            tool_list_view: ToolPresetView::Small,
            manager: false,
            manager_tools: false,
            manager_search: String::new(),
            manager_selected: Default::default(),
            manager_category: String::new(),
            manager_anchor: None,
            custom_shape: String::new(),
            renaming: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolPresetView {
    Text,
    #[default]
    Small,
    Large,
}

impl PresetUi {
    pub fn shape(&self) -> &str {
        if self.custom_shape.is_empty() { tl!("Heart") } else { &self.custom_shape }
    }
}

#[cfg(test)]
mod default_filter_tests {
    use super::*;
    #[test]
    fn current_tool_filter_defaults_on_and_remembers_an_explicit_choice() {
        assert!(PresetUi::default().current_tool_only);
        assert!(serde_json::from_str::<PresetUi>("{}").unwrap().current_tool_only);
        assert!(!serde_json::from_str::<PresetUi>("{\"current_tool_only\":false}").unwrap().current_tool_only);
    }
}

const PANELS: [&str; 6] =
    ["window.panel.gradients", "window.panel.patterns", "window.panel.styles", "window.panel.shapes", "window.panel.toolPresets", "window.panel.cloneSource"];
const MIN_THUMB: f32 = 20.0;

/// Window-menu ids handled here.
pub fn handles(id: &str) -> bool {
    PANELS.contains(&id)
}

/// Color card tab of a Window › Gradients / Patterns id.
fn color_tab(id: &str) -> Option<usize> {
    match id {
        "window.panel.gradients" => Some(2),
        "window.panel.patterns" => Some(3),
        _ => None,
    }
}

fn float_flag<'a>(p: &'a mut PresetUi, id: &str) -> Option<&'a mut bool> {
    Some(match id {
        "window.panel.styles" => &mut p.styles,
        "window.panel.shapes" => &mut p.shapes,
        "window.panel.toolPresets" => &mut p.tool_presets,
        "window.panel.cloneSource" => &mut p.clone_source,
        _ => return None,
    })
}

/// Window › <panel>: toggles the panel (Gradients and Patterns: the Color card tab).
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !handles(id) {
        return None;
    }
    let want = params.get("show").and_then(Value::as_bool);
    if id == "window.panel.toolPresets" {
        let showing = app.ui.panels.tool_presets && !app.ui.dock.is_collapsed(crate::dock::Group::ToolPresets);
        let show = want.unwrap_or(!showing);
        app.ui.panels.tool_presets = show;
        app.ui.presets_ui.tool_presets = show;
        if show {
            crate::dock::reveal(app, crate::dock::Group::ToolPresets);
        }
        return Some(Ok(json!({"visible": show})));
    }
    if let Some(tab) = color_tab(id) {
        // A collapsed Color group counts as not showing: the item expands it (#129).
        let showing = app.ui.panels.color && app.ui.dock_tabs.color == tab && !app.ui.dock.is_collapsed(crate::dock::Group::Color);
        let show = want.unwrap_or(!showing);
        app.ui.panels.color = show || (app.ui.panels.color && app.ui.dock_tabs.color != tab);
        if show {
            app.ui.dock_tabs.color = tab;
            crate::dock::reveal(app, crate::dock::Group::Color);
        }
        return Some(Ok(json!({"visible": show})));
    }
    let flag = float_flag(&mut app.ui.presets_ui, id)?;
    *flag = want.unwrap_or(!*flag);
    Some(Ok(json!({"visible": *flag})))
}

pub fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if id == "window.panel.toolPresets" {
        return Some(app.ui.panels.tool_presets);
    }
    if let Some(tab) = color_tab(id) {
        return Some(app.ui.panels.color && app.ui.dock_tabs.color == tab);
    }
    let mut p = app.ui.presets_ui.clone();
    float_flag(&mut p, id).map(|f| *f)
}

fn run(app: &mut PhotocraftApp, id: &str, p: Value) -> Option<Value> {
    match app.run(id, p) {
        Ok(v) => Some(v),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            None
        }
    }
}

// ------------------------------------------------------------------ textures

fn cached_texture(ctx: &egui::Context, key: impl std::hash::Hash + std::fmt::Debug, make: impl FnOnce() -> ColorImage) -> TextureHandle {
    let id = egui::Id::new(("preset-tex", key));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let tex = ctx.load_texture(format!("preset-{id:?}"), make(), TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

fn c32(c: [f32; 4]) -> Color32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(q(c[0]), q(c[1]), q(c[2]), q(c[3]))
}

/// A gradient swatch: stops as a horizontal mesh over a checkerboard where it's transparent.
pub fn paint_gradient(ui: &egui::Ui, rect: Rect, stops: &[(f32, [f32; 4])]) {
    let p = ui.painter_at(rect);
    if stops.iter().any(|s| s.1[3] < 0.999) {
        crate::widgets::checker(&p, rect, (rect.height() / 4.0).clamp(3.0, 8.0));
    }
    let mut mesh = egui::Mesh::default();
    let x = |t: f32| rect.left() + rect.width() * t.clamp(0.0, 1.0);
    let mut pts: Vec<(f32, [f32; 4])> = stops.to_vec();
    if pts.first().is_some_and(|s| s.0 > 0.0) {
        pts.insert(0, (0.0, pts[0].1));
    }
    if let Some(l) = pts.last().copied().filter(|s| s.0 < 1.0) {
        pts.push((1.0, l.1));
    }
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let i = mesh.vertices.len() as u32;
        let (ca, cb) = (c32(a.1), c32(b.1));
        mesh.colored_vertex(pos2(x(a.0), rect.top()), ca);
        mesh.colored_vertex(pos2(x(b.0), rect.top()), cb);
        mesh.colored_vertex(pos2(x(b.0), rect.bottom()), cb);
        mesh.colored_vertex(pos2(x(a.0), rect.bottom()), ca);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    p.add(mesh);
}

fn pattern_texture(ctx: &egui::Context, pat: &photocraft_doc::Pattern) -> TextureHandle {
    cached_texture(ctx, ("pattern", pat.id.clone()), || {
        let (w, h) = (pat.width.max(1), pat.height.max(1));
        let fmt = pat.surface.format();
        let px = pat.surface.read_region(photocraft_geom::Rect::new(0, 0, w as i32, h as i32));
        let n = fmt.channels();
        // Tiles smaller than the swatch repeat; larger ones are shown shrunk.
        const S: u32 = 64;
        let step = (w.max(h) as f32 / S as f32).max(1.0);
        let mut img = ColorImage::new([S as usize, S as usize], vec![Color32::TRANSPARENT; (S * S) as usize]);
        for y in 0..S {
            for x in 0..S {
                let sx = ((x as f32 * step) as u32) % w;
                let sy = ((y as f32 * step) as u32) % h;
                let i = (sy * w + sx) as usize * n;
                img.pixels[(y * S + x) as usize] = c32(photocraft_raster::to_rgba(&fmt, &px[i..i + n]));
            }
        }
        img
    })
}

pub(crate) fn style_texture(app: &PhotocraftApp, ctx: &egui::Context, st: &photocraft_engine::presets::styles::StylePreset) -> TextureHandle {
    let key = ("style", st.name.clone(), st.effects.len(), format!("{:?}{:?}", st.blend, st.fill_opacity));
    cached_texture(ctx, key, || {
        const S: u32 = 64;
        let px = photocraft_engine::presets::styles::thumbnail(&app.session, st, S);
        ColorImage::from_rgba_unmultiplied([S as usize, S as usize], &px)
    })
}

fn shape_texture(ctx: &egui::Context, sh: &photocraft_engine::presets::shapes::ShapePreset) -> TextureHandle {
    let knots: usize = sh.path.subpaths.iter().map(|s| s.knots.len()).sum();
    cached_texture(ctx, ("shape", sh.name.clone(), knots), || {
        const S: u32 = 64;
        let cov = photocraft_engine::presets::shapes::thumbnail(&sh.path, S);
        ColorImage::new([S as usize, S as usize], cov.iter().map(|a| Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8)).collect())
    })
}

// ------------------------------------------------------------------ the browser

struct ItemView {
    key: String,
    name: String,
}

struct GroupView {
    name: String,
    items: Vec<ItemView>,
}

enum Ev {
    Select(String),
    Activate(String),
    Drop(String, Pos2),
    Rename(String, String),
    Delete(String),
    Move(String, String),
    RenameGroup(String, String),
    DeleteGroup(String),
    NewGroup,
    New,
}

fn group_open(st: &PresetUi, panel: &str, gi: usize, name: &str) -> bool {
    (gi == 0) != st.toggled.contains(&format!("{panel}/{name}"))
}

/// Draws the folders and footer; `thumb` paints item `(group, item)` into a rect.
/// Where a browser sits: the canvas (drop target), its height cap and the New button's tooltip.
struct Place<'a> {
    canvas: Rect,
    max_h: f32,
    new_tip: &'a str,
}

fn browser(
    ui: &mut egui::Ui,
    st: &mut PresetUi,
    panel: &str,
    groups: &[GroupView],
    place: Place,
    thumb: &mut dyn FnMut(&egui::Ui, Rect, usize, usize),
) -> Vec<Ev> {
    let t = Tokens::get(ui.ctx());
    let Place { canvas, max_h, new_tip } = place;
    let mut ev = Vec::new();
    let size = *st.sizes.get(panel).unwrap_or(&40.0);
    let list = size <= MIN_THUMB + 0.5;
    let selected = st.selected.get(panel).cloned();
    // Rename field (Photoshop opens a small dialog; inline keeps the panel modeless).
    if let Some((p, key, mut text)) = st.renaming.clone().filter(|r| r.0 == panel) {
        let mut done = None;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tl!("Name:")).color(t.text_dim).size(11.5));
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 4.0));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            if r.lost_focus() {
                done = Some(ui.input(|i| i.key_pressed(egui::Key::Enter)));
            }
        });
        st.renaming = Some((p, key.clone(), text.clone()));
        if let Some(ok) = done {
            st.renaming = None;
            if ok && !text.trim().is_empty() {
                match key.strip_prefix("group:") {
                    Some(g) => ev.push(Ev::RenameGroup(g.to_string(), text.trim().to_string())),
                    None => ev.push(Ev::Rename(key, text.trim().to_string())),
                }
            }
        }
    }
    let mut headers: Vec<(Rect, String)> = Vec::new();
    let mut dropped: Option<(String, Pos2)> = None;
    let group_names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
    egui::ScrollArea::vertical().id_salt(("preset-scroll", panel)).max_height(max_h).auto_shrink([false, true]).show_palette(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for (gi, g) in groups.iter().enumerate() {
            let open = group_open(st, panel, gi, &g.name);
            let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
            if hresp.hovered() {
                ui.painter().rect_filled(hr, 2.0, t.hover.gamma_multiply(0.5));
            }
            let tri = Rect::from_center_size(pos2(hr.left() + 9.0, hr.center().y), vec2(12.0, 12.0));
            crate::icons::paint(ui, tri, if open { "chevron-down" } else { "chevron-right" }, 10.0, t.text_dim);
            let fold = Rect::from_center_size(pos2(hr.left() + 25.0, hr.center().y), vec2(14.0, 14.0));
            crate::icons::paint(ui, fold, if open { "folder-open" } else { "folder" }, 12.0, t.icon);
            ui.painter().text(pos2(hr.left() + 37.0, hr.center().y), Align2::LEFT_CENTER, &g.name, FontId::proportional(11.5), t.text);
            if hresp.clicked() {
                let k = format!("{panel}/{}", g.name);
                if !st.toggled.remove(&k) {
                    st.toggled.insert(k);
                }
            }
            hresp.context_menu(|ui| {
                if ui.button(tl!("Rename Group…")).clicked() {
                    st.renaming = Some((panel.to_string(), format!("group:{}", g.name), g.name.clone()));
                    ui.close();
                }
                if ui.button(tl!("Delete Group")).clicked() {
                    ev.push(Ev::DeleteGroup(g.name.clone()));
                    ui.close();
                }
            });
            headers.push((hr, g.name.clone()));
            if !open {
                continue;
            }
            let w = ui.available_width();
            let (cell, cols) = if list {
                (vec2(w, 24.0), 1)
            } else {
                let cols = ((w - 8.0 + 4.0) / (size + 4.0)).floor().max(1.0) as usize;
                (vec2(size, size), cols)
            };
            let rows = g.items.len().div_ceil(cols);
            let pad = if list { 0.0 } else { 8.0 };
            let gap = if list { 0.0 } else { 4.0 };
            let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (cell.y + gap) + 2.0), Sense::hover());
            for (ii, it) in g.items.iter().enumerate() {
                let (cx, cy) = ((ii % cols) as f32, (ii / cols) as f32);
                let r = Rect::from_min_size(area.min + vec2(pad + cx * (cell.x + gap), cy * (cell.y + gap)), cell);
                let resp = ui.interact(r, ui.id().with((panel, gi, ii)), Sense::click_and_drag());
                let is_sel = selected.as_deref() == Some(&it.key);
                if list {
                    if is_sel {
                        ui.painter().rect_filled(r, 0.0, t.row_selected);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hover.gamma_multiply(0.5));
                    }
                    let tr = Rect::from_min_size(r.min + vec2(24.0, 2.0), vec2(20.0, 20.0));
                    thumb(ui, tr, gi, ii);
                    ui.painter().text(pos2(tr.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &it.name, FontId::proportional(11.5), t.text);
                } else {
                    thumb(ui, r, gi, ii);
                    let (stroke, kind) = if is_sel {
                        (Stroke::new(2.0, t.accent), egui::StrokeKind::Outside)
                    } else if resp.hovered() {
                        (Stroke::new(1.0, t.text_dim), egui::StrokeKind::Outside)
                    } else {
                        (Stroke::new(1.0, t.card_border), egui::StrokeKind::Inside)
                    };
                    ui.painter().rect_stroke(r, CornerRadius::same(2), stroke, kind);
                }
                let resp = if list { resp } else { resp.on_hover_text(&it.name) };
                if resp.double_clicked() {
                    ev.push(Ev::Activate(it.key.clone()));
                } else if resp.clicked() {
                    ev.push(Ev::Select(it.key.clone()));
                }
                if resp.dragged()
                    && let Some(pp) = ui.ctx().pointer_interact_pos()
                {
                    // A ghost of the swatch follows the pointer.
                    let lp = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("preset-drag")));
                    let gr = Rect::from_center_size(pp, vec2(28.0, 28.0));
                    lp.rect_filled(gr, 3.0, t.card.gamma_multiply(0.8));
                    lp.rect_stroke(gr, 3.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
                    lp.text(gr.center(), Align2::CENTER_CENTER, "+", FontId::proportional(16.0), t.accent);
                }
                if resp.drag_stopped()
                    && let Some(pp) = ui.ctx().pointer_interact_pos()
                    && !r.contains(pp)
                {
                    dropped = Some((it.key.clone(), pp));
                }
                resp.context_menu(|ui| {
                    if ui.button(tl!("Rename…")).clicked() {
                        st.renaming = Some((panel.to_string(), it.key.clone(), it.name.clone()));
                        ui.close();
                    }
                    if ui.button(tl!("Delete")).clicked() {
                        ev.push(Ev::Delete(it.key.clone()));
                        ui.close();
                    }
                    ui.menu_button(tl!("Move to"), |ui| {
                        for gname in group_names.iter().filter(|n| **n != g.name) {
                            if ui.button(gname).clicked() {
                                ev.push(Ev::Move(it.key.clone(), gname.clone()));
                                ui.close();
                            }
                        }
                    });
                });
            }
        }
    });
    if let Some((key, pos)) = dropped {
        if let Some((_, g)) = headers.iter().find(|(r, _)| r.contains(pos)) {
            ev.push(Ev::Move(key, g.clone()));
        } else if canvas.contains(pos) {
            ev.push(Ev::Drop(key, pos));
        }
    }
    // Footer: thumbnail size | New Group, New, Delete.
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut s = size;
        ui.add_sized(vec2(90.0, 18.0), egui::Slider::new(&mut s, MIN_THUMB..=96.0).show_value(false)).on_hover_text(tl!("Thumbnail size (smallest: list)"));
        if (s - size).abs() > 0.01 {
            st.sizes.insert(panel.to_string(), s);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::icons::button(ui, "trash", 24.0, false, tl!("Delete")).clicked()
                && let Some(k) = selected.clone()
            {
                ev.push(Ev::Delete(k));
            }
            if crate::icons::button(ui, "plus", 24.0, false, new_tip).clicked() {
                ev.push(Ev::New);
            }
            if crate::icons::button(ui, "folder-plus", 24.0, false, tl!("Create new group")).clicked() {
                ev.push(Ev::NewGroup);
            }
        });
    });
    ev
}

/// Shared handling of the generic events through `<prefix>.edit` / `.new`.
fn generic(app: &mut PhotocraftApp, panel: &str, prefix: &str, e: &Ev, new_params: Value) -> bool {
    let edit = format!("{prefix}.edit");
    match e {
        Ev::Rename(k, n) => {
            run(app, &edit, json!({"action": "rename", "preset": k, "name": n}));
            if app.ui.presets_ui.selected.get(panel) == Some(k) {
                app.ui.presets_ui.selected.insert(panel.into(), n.clone());
            }
        }
        Ev::Delete(k) => {
            if run(app, &edit, json!({"action": "delete", "preset": k})).is_some() {
                app.ui.presets_ui.selected.remove(panel);
            }
        }
        Ev::Move(k, g) => drop(run(app, &edit, json!({"action": "move", "preset": k, "to": g}))),
        Ev::RenameGroup(g, n) => drop(run(app, &edit, json!({"action": "renameGroup", "group": g, "name": n}))),
        Ev::DeleteGroup(g) => drop(run(app, &edit, json!({"action": "deleteGroup", "group": g}))),
        Ev::NewGroup => {
            if let Some(r) = run(app, &edit, json!({"action": "newGroup", "name": "Group"})) {
                let g = r["group"].as_str().unwrap_or_default().to_string();
                app.ui.presets_ui.renaming = Some((panel.into(), format!("group:{g}"), g));
            }
        }
        Ev::New => {
            if let Some(r) = run(app, &format!("{prefix}.new"), new_params) {
                let name = r.get("name").or(r.get("pattern")).and_then(Value::as_str).unwrap_or_default().to_string();
                app.ui.presets_ui.selected.insert(panel.into(), name.clone());
                if prefix != "pattern.presets" {
                    app.ui.presets_ui.renaming = Some((panel.into(), name.clone(), name));
                }
            }
        }
        _ => return false,
    }
    true
}

fn empty(ui: &mut egui::Ui, s: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(s).color(t.text_faint).size(11.5));
}

/// Document point under a screen position on the main canvas.
fn doc_point(app: &PhotocraftApp, pos: Pos2) -> Option<[f64; 2]> {
    let i = app.session.active_index()?;
    let v = app.ui.views.get(i)?;
    let xf = crate::canvas::ViewXform { rotation: v.rotation, rect: app.last_canvas_rect, zoom: v.zoom, center: v.center, flip: app.ui.view.flip_horizontal };
    Some(xf.to_doc(pos))
}

// ------------------------------------------------------------------ Gradients

pub fn gradients_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let groups_src = app.session.presets.gradients.clone();
    // Current gradient (what the Gradient tool paints), like the panel's top "recent" row.
    let cur = app.session.presets.gradient.clone();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    paint_gradient(ui, r, &cur.resolve(fg, bg));
    ui.painter().rect_stroke(r, 2.0, Stroke::new(1.0, Tokens::get(ui.ctx()).card_border), egui::StrokeKind::Inside);
    ui.add_space(4.0);
    let groups: Vec<GroupView> = groups_src
        .iter()
        .map(|g| GroupView { name: g.name.clone(), items: g.items.iter().map(|i| ItemView { key: i.name.clone(), name: i.name.clone() }).collect() })
        .collect();
    let canvas = app.last_canvas_rect;
    let mut st = std::mem::take(&mut app.ui.presets_ui);
    let max_h = (ui.available_height() - 40.0).clamp(90.0, 260.0);
    let events = browser(ui, &mut st, "gradients", &groups, Place { canvas, max_h, new_tip: tl!("Create new gradient") }, &mut |ui, r, gi, ii| {
        let stops = groups_src[gi].items[ii].resolve(fg, bg);
        paint_gradient(ui, r, &stops);
    });
    app.ui.presets_ui = st;
    for e in events {
        match &e {
            Ev::Select(k) => {
                app.ui.presets_ui.selected.insert("gradients".into(), k.clone());
                run(app, "gradient.presets.select", json!({"preset": k}));
            }
            Ev::Activate(k) | Ev::Drop(k, _) => {
                app.ui.presets_ui.selected.insert("gradients".into(), k.clone());
                run(app, "gradient.presets.apply", json!({"preset": k}));
            }
            _ => {
                generic(app, "gradients", "gradient.presets", &e, json!({"name": "Custom"}));
            }
        }
    }
}

// ------------------------------------------------------------------ Patterns

pub fn patterns_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    photocraft_engine::presets::patterns::sync(&mut app.session);
    let lib = app.session.patterns.items.clone();
    let groups: Vec<GroupView> = app
        .session
        .presets
        .pattern_groups
        .iter()
        .map(|g| GroupView {
            name: g.name.clone(),
            items: g
                .items
                .iter()
                .filter_map(|id| lib.iter().find(|p| &p.id == id))
                .map(|p| ItemView { key: p.id.clone(), name: p.display_name().to_string() })
                .collect(),
        })
        .collect();
    let pats: Vec<Vec<photocraft_doc::Pattern>> =
        app.session.presets.pattern_groups.iter().map(|g| g.items.iter().filter_map(|id| lib.iter().find(|p| &p.id == id).cloned()).collect()).collect();
    let canvas = app.last_canvas_rect;
    let mut st = std::mem::take(&mut app.ui.presets_ui);
    let max_h = (ui.available_height() - 40.0).clamp(90.0, 280.0);
    let ctx = ui.ctx().clone();
    let events =
        browser(ui, &mut st, "patterns", &groups, Place { canvas, max_h, new_tip: tl!("Create new pattern from the selection") }, &mut |ui, r, gi, ii| {
            let tex = pattern_texture(&ctx, &pats[gi][ii]);
            ui.painter().image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        });
    app.ui.presets_ui = st;
    for e in events {
        match &e {
            Ev::Select(k) => {
                app.ui.presets_ui.selected.insert("patterns".into(), k.clone());
                run(app, "pattern.presets.select", json!({"pattern": k}));
            }
            Ev::Activate(k) | Ev::Drop(k, _) => {
                app.ui.presets_ui.selected.insert("patterns".into(), k.clone());
                run(app, "pattern.presets.apply", json!({"pattern": k}));
            }
            _ => {
                generic(app, "patterns", "pattern.presets", &e, json!({}));
            }
        }
    }
}

// ------------------------------------------------------------------ floating panels

fn float_window(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    key: &str,
    title: &str,
    width: f32,
    offset: f32,
    mut body: impl FnMut(&mut PhotocraftApp, &mut egui::Ui),
) -> bool {
    let t = Tokens::get(ctx);
    let frame = egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(CornerRadius::same(t.radius_lg as u8))
        .shadow(egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: t.shadow })
        .inner_margin(egui::Margin::same(8));
    let canvas = app.last_canvas_rect;
    let position = pos2((canvas.right() - width - 16.0 - offset).max(canvas.left() + 8.0), canvas.top() + 40.0);
    let mut close = false;
    let embedded = egui::Window::new(title)
        .drag_area(egui::WindowDrag::TitleBar)
        .id(egui::Id::new(("preset-window", key)))
        .title_bar(true)
        .resizable(key == "toolPresets")
        .default_size(vec2(width, 350.0))
        .min_size(vec2(250.0, 180.0))
        .frame(frame)
        .default_pos(position);
    let native_close = crate::panel_workspace::native::auxiliary(
        app,
        ctx,
        crate::panel_workspace::native::Auxiliary { key, title, position, size: vec2(width + 24.0, 400.0) },
        embedded,
        |app, ui| {
            if !ctx.embed_viewports() {
                return body(app, ui);
            }
            if key != "toolPresets" {
                ui.set_width(width);
            }
            // Photoshop-style tab header with a close box.
            ui.horizontal(|ui| {
                let label = ui.label(egui::RichText::new(tl!(&title)).color(t.text).size(12.0).strong());
                if key == "toolPresets" {
                    let drag = ui.interact(label.rect, ui.id().with("tool-preset-group-drag"), egui::Sense::drag());
                    if drag.dragged() && !app.session.prefs().workspace_locked {
                        crate::panel_workspace::migrate(app, ctx);
                        egui::DragAndDrop::set_payload(ctx, crate::panel_workspace::Payload { container: crate::dock::Group::ToolPresets as u64, tab: None });
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::icons::button(ui, "x", 20.0, false, tl!("Close")).clicked() {
                        close = true;
                    }
                    if key == "toolPresets" && crate::icons::button(ui, "panel-right", 20.0, false, tl!("Dock Panel")).clicked() {
                        app.ui.panels.tool_presets_floating = false;
                        crate::dock::reveal(app, crate::dock::Group::ToolPresets);
                    }
                    if key == "toolPresets" {
                        ui.menu_button("☰", |ui| tool_presets_menu(app, ui));
                    }
                });
            });
            crate::widgets::hairline(ui);
            ui.add_space(4.0);
            body(app, ui);
        },
    );
    close || native_close
}

/// Draws the open floating panels (Styles, Shapes, Tool Presets, Clone Source).
pub fn windows(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let p = app.ui.presets_ui.clone();
    if p.styles && float_window(app, ctx, "styles", tl!("Styles"), 250.0, 0.0, styles_panel) {
        app.ui.presets_ui.styles = false;
    }
    if p.shapes && float_window(app, ctx, "shapes", tl!("Shapes"), 250.0, 280.0, shapes_panel) {
        app.ui.presets_ui.shapes = false;
    }
    if app.ui.panels.tool_presets
        && app.ui.panels.tool_presets_floating
        && app.ui.dock.containers.is_empty()
        && float_window(app, ctx, "toolPresets", tl!("Tool Presets"), 250.0, 560.0, tool_presets_panel)
    {
        app.ui.presets_ui.tool_presets = false;
        app.ui.panels.tool_presets = false;
    }
    if p.clone_source && float_window(app, ctx, "cloneSource", tl!("Clone Source"), 270.0, 840.0, clone_source_panel) {
        app.ui.presets_ui.clone_source = false;
    }
}

// ------------------------------------------------------------------ Styles

pub fn styles_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let src = app.session.presets.styles.clone();
    let groups: Vec<GroupView> = src
        .iter()
        .map(|g| GroupView { name: g.name.clone(), items: g.items.iter().map(|i| ItemView { key: i.name.clone(), name: i.name.clone() }).collect() })
        .collect();
    let canvas = app.last_canvas_rect;
    let mut st = std::mem::take(&mut app.ui.presets_ui);
    let ctx = ui.ctx().clone();
    let t = Tokens::get(&ctx);
    let mut texes: Vec<Vec<TextureHandle>> = Vec::new();
    for g in &src {
        texes.push(g.items.iter().map(|s| style_texture(app, &ctx, s)).collect());
    }
    let events = browser(
        ui,
        &mut st,
        "styles",
        &groups,
        Place { canvas, max_h: 300.0, new_tip: tl!("Create new style from the selected layer") },
        &mut |ui, r, gi, ii| {
            ui.painter().rect_filled(r, 2.0, t.field);
            ui.painter().image(texes[gi][ii].id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        },
    );
    app.ui.presets_ui = st;
    let shift = ui.input(|i| i.modifiers.shift);
    for e in events {
        match &e {
            Ev::Select(k) | Ev::Activate(k) => {
                app.ui.presets_ui.selected.insert("styles".into(), k.clone());
                // Clicking applies to the selected layers (⇧ adds to their effects).
                run(app, "style.presets.apply", json!({"preset": k, "add": shift}));
            }
            Ev::Drop(k, pos) => {
                // Dropping on the canvas styles the layer under the pointer's selection: the active layer.
                let _ = pos;
                run(app, "style.presets.apply", json!({"preset": k}));
            }
            _ => {
                generic(app, "styles", "style.presets", &e, json!({"name": "Style"}));
            }
        }
    }
}

// ------------------------------------------------------------------ Shapes

pub fn shapes_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let src = photocraft_engine::presets::shapes::all_groups(&app.session);
    let groups: Vec<GroupView> = src
        .iter()
        .map(|g| GroupView { name: g.name.clone(), items: g.items.iter().map(|i| ItemView { key: i.name.clone(), name: i.name.clone() }).collect() })
        .collect();
    let canvas = app.last_canvas_rect;
    let mut st = std::mem::take(&mut app.ui.presets_ui);
    let ctx = ui.ctx().clone();
    let t = Tokens::get(&ctx);
    let events = browser(
        ui,
        &mut st,
        "shapes",
        &groups,
        Place { canvas, max_h: 300.0, new_tip: tl!("Create new shape from the current path") },
        &mut |ui, r, gi, ii| {
            let tex = shape_texture(&ctx, &src[gi].items[ii]);
            ui.painter().image(tex.id(), r.shrink(2.0), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), t.text);
        },
    );
    app.ui.presets_ui = st;
    let fill = shape_fill(app);
    for e in events {
        match &e {
            Ev::Select(k) => {
                // Selecting a shape picks it for the Custom Shape tool (and switches to it).
                app.ui.presets_ui.selected.insert("shapes".into(), k.clone());
                app.ui.presets_ui.custom_shape = k.clone();
                app.ui.tool = Tool::CustomShape;
            }
            Ev::Activate(k) => {
                app.ui.presets_ui.custom_shape = k.clone();
                run(app, "shape.presets.place", json!({"preset": k, "fill": fill}));
            }
            Ev::Drop(k, pos) => {
                app.ui.presets_ui.custom_shape = k.clone();
                let mut p = json!({"preset": k, "fill": fill});
                if let (Some(c), Some(d)) = (doc_point(app, *pos), app.session.active()) {
                    let side = (d.doc.size.width.min(d.doc.size.height) as f64 * 0.3).max(8.0);
                    p["rect"] = json!([c[0] - side / 2.0, c[1] - side / 2.0, side, side]);
                }
                run(app, "shape.presets.place", p);
            }
            _ => {
                generic(app, "shapes", "shape.presets", &e, json!({"name": "Shape"}));
            }
        }
    }
}

fn shape_fill(app: &PhotocraftApp) -> Value {
    let f = app.session.tools.foreground;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if app.ui.tool_options.shape_fill { json!(format!("#{:02x}{:02x}{:02x}", q(f[0]), q(f[1]), q(f[2]))) } else { Value::Null }
}

/// Options-bar shape picker for the Custom Shape tool.
pub fn shape_picker(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(tl!("Shape:")).color(t.text_dim).size(12.0));
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let cur = app.ui.presets_ui.shape().to_string();
    let ctx = ui.ctx().clone();
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 22.0), Sense::click());
    ui.painter().rect_filled(r, 3.0, t.field);
    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
    if let Some(sh) = groups.iter().flat_map(|g| g.items.iter()).find(|s| s.name == cur) {
        let tex = shape_texture(&ctx, sh);
        ui.painter().image(
            tex.id(),
            Rect::from_center_size(r.center() - vec2(5.0, 0.0), vec2(18.0, 18.0)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            t.text,
        );
    }
    crate::icons::paint(ui, Rect::from_center_size(pos2(r.right() - 8.0, r.center().y), vec2(10.0, 10.0)), "chevron-down", 9.0, t.text_dim);
    let resp = resp.on_hover_text(&cur);
    let contents = |app: &mut PhotocraftApp, ui: &mut egui::Ui| {
        let mut selected = false;
        ui.set_width(232.0);
        egui::ScrollArea::vertical().max_height(320.0).show_palette(ui, |ui| {
            for g in &groups {
                ui.label(egui::RichText::new(&g.name).color(t.text_dim).size(11.0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    for sh in &g.items {
                        let (cr, cresp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                        let on = sh.name == cur;
                        ui.painter().rect_filled(
                            cr,
                            2.0,
                            if on {
                                t.accent_soft
                            } else if cresp.hovered() {
                                t.hover
                            } else {
                                t.field
                            },
                        );
                        let tex = shape_texture(&ctx, sh);
                        ui.painter().image(tex.id(), cr.shrink(4.0), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), t.text);
                        if cresp.on_hover_text(&sh.name).clicked() {
                            app.ui.presets_ui.custom_shape = sh.name.clone();
                            ui.close();
                            selected = true;
                        }
                    }
                });
            }
        });
        selected
    };
    if ctx.embed_viewports() {
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            contents(app, ui);
        });
    } else {
        if resp.clicked() {
            crate::native_popup_ui::toggle(&ctx, "shape-picker", resp.rect.left_bottom(), app.frame);
        }
        crate::native_popup_ui::show(app, &ctx, "shape-picker", tl!("Shape"), vec2(256.0, 350.0), contents);
    }
}

/// Custom Shape tool drag: places the selected shape in the dragged rect (⇧ keeps proportions).
pub fn finish_custom_shape(app: &mut PhotocraftApp, rect: [f64; 4], keep: bool, fill: Value, stroke: Value) {
    let name = app.ui.presets_ui.shape().to_string();
    let r = run(app, "shape.presets.place", json!({"preset": name, "rect": rect, "keepAspect": keep, "fill": fill, "stroke": stroke}));
    if r.is_none() && !photocraft_engine::presets::shapes::all_groups(&app.session).iter().any(|g| g.items.iter().any(|s| s.name == name)) {
        app.ui.status = format!("No custom shape \"{name}\": pick one in the options bar or Window › Shapes");
    }
}

// ------------------------------------------------------------------ Tool Presets

fn tool_id(t: Tool) -> String {
    let s = format!("{t:?}");
    let mut c = s.chars();
    c.next().map(|f| f.to_ascii_lowercase().to_string() + c.as_str()).unwrap_or_default()
}

/// Apply a tool preset: the engine sets the brush/colour, the shell switches tool and options.
pub fn select_tool_preset(app: &mut PhotocraftApp, name: &str) {
    let Some(r) = run(app, "tool.presets.select", json!({"preset": name})) else { return };
    if let Some(tool) = r["tool"].as_str().and_then(Tool::from_name) {
        app.ui.tool = tool;
    }
    if let Some(o) = r["options"].get("toolOptions").and_then(Value::as_object) {
        let mut cur = serde_json::to_value(&app.ui.tool_options).unwrap_or_default();
        if let Some(c) = cur.as_object_mut() {
            for (k, v) in o {
                c.insert(k.clone(), v.clone());
            }
        }
        if let Ok(opts) = serde_json::from_value(cur) {
            app.ui.tool_options = opts;
        }
    }
}

pub fn tool_presets_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    tool_preset_list(app, ui, false);
}

pub(crate) fn brush_favorites_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    tool_preset_list(app, ui, true);
}

/// Reserve the hit target even when the outline is hidden. The label and
/// star are siblings so a favorite click never also selects a row.
pub(crate) fn favorite_star(ui: &mut egui::Ui, rect: Rect, id: egui::Id, row: &egui::Response, favorite: bool, hint: &str, name: &str) -> bool {
    let star = ui.interact(rect, id, Sense::click());
    star.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), favorite, format!("{hint} · {name}")));
    if favorite || row.hovered() || star.hovered() || star.is_pointer_button_down_on() {
        let t = Tokens::get(ui.ctx());
        if star.hovered() {
            ui.painter().rect_filled(rect.shrink(2.0), 3.0, t.hover);
        }
        let color = if favorite || star.hovered() { t.accent } else { t.icon };
        crate::icons::paint(ui, rect, if favorite { "star-filled" } else { "star" }, 15.0, color);
    }
    star.on_hover_text(hint).clicked()
}

fn tool_preset_list(app: &mut PhotocraftApp, ui: &mut egui::Ui, favorites_only: bool) {
    let t = Tokens::get(ui.ctx());
    let only = !favorites_only && app.ui.presets_ui.current_tool_only;
    let cur = app.ui.tool;
    let mut items: Vec<_> = app
        .session
        .presets
        .tool_presets
        .iter()
        .filter(|p| !favorites_only || p.favorite)
        .filter_map(|p| {
            let tool = Tool::from_name(&p.tool);
            (!only || tool == Some(cur)).then_some((p, tool))
        })
        .collect();
    if app.ui.presets_ui.tool_sort_by_tool {
        items.sort_by(|(a, _), (b, _)| a.tool.cmp(&b.tool).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    }
    let view = app.ui.presets_ui.tool_list_view;
    let selected = app.ui.presets_ui.selected.get("toolPresets").cloned();
    let mut action: Option<(String, Value)> = None;
    let mut pick: Option<String> = None;
    // Rename field.
    if let Some((_, key, mut text)) = app.ui.presets_ui.renaming.clone().filter(|r| !favorites_only && r.0 == "toolPresets") {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tl!("Name:")).color(t.text_dim).size(11.5));
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 4.0));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
                    state.store(ui.ctx(), r.id);
                }
            }
            if r.lost_focus() {
                app.ui.presets_ui.renaming = None;
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty() {
                    action = Some(("tool.presets.edit".into(), json!({"action": "rename", "preset": key, "name": text.trim()})));
                }
            } else {
                app.ui.presets_ui.renaming = Some(("toolPresets".into(), key.clone(), text.clone()));
            }
        });
    }
    let list_height = if favorites_only { ui.available_height() } else { (ui.available_height() - 34.0).max(30.0) };
    let list_id = if favorites_only { "favorite-tool-presets" } else { "tool-presets" };
    let scroll = egui::ScrollArea::vertical().id_salt(list_id).max_height(list_height).auto_shrink([false, false]);
    let height = if view == ToolPresetView::Large { 36.0 } else { 24.0 };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        scroll.show_palette_rows(ui, height, items.len().max(1), |ui, visible| {
            if items.is_empty() {
                let hint = if favorites_only {
                    tl!("Click the star beside a preset in Tool Presets to add it here.")
                } else if only {
                    tl!("No presets for the current tool.")
                } else {
                    tl!("No tool presets.")
                };
                empty(ui, hint);
                return;
            }
            for &(preset, tool) in items.get(visible).unwrap_or_default() {
                let name = &preset.name;
                let is_selected = selected.as_ref() == Some(name);
                let can_star = preset.supports_favorites();
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), height));
                let mut label_rect = row;
                if can_star {
                    label_rect.max.x = (row.right() - 26.0).max(row.left());
                }
                let row_id = ui.id().with((list_id, name));
                let resp = ui.interact(label_rect, row_id, Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, is_selected, name));
                if is_selected {
                    ui.painter().rect_filled(row, 0.0, t.accent.gamma_multiply(0.25));
                    ui.painter().rect_filled(Rect::from_min_size(row.min, vec2(3., row.height())), 0.0, t.accent);
                } else if resp.hovered() {
                    ui.painter().rect_filled(label_rect, 0.0, t.hover.gamma_multiply(0.5));
                }
                let icon = tool.map(crate::icons::tool_icon).unwrap_or("settings");
                if view != ToolPresetView::Text {
                    let size = if view == ToolPresetView::Large { 24.0 } else { 16.0 };
                    crate::icons::paint(ui, Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(size, size)), icon, size - 3.0, t.icon);
                }
                let left = if view == ToolPresetView::Text { 8.0 } else { 34.0 };
                ui.painter().with_clip_rect(label_rect).text(
                    pos2(row.left() + left, row.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    FontId::proportional(11.5),
                    t.text,
                );
                if resp.clicked() {
                    pick = Some(name.clone());
                }
                if !favorites_only {
                    if resp.secondary_clicked() {
                        app.ui.presets_ui.selected.insert("toolPresets".into(), name.clone());
                    }
                    resp.context_menu(|ui| {
                        if ui.button(tl!("Rename Tool Preset…")).clicked() {
                            app.ui.presets_ui.renaming = Some(("toolPresets".into(), name.clone(), name.clone()));
                            ui.close();
                        }
                        if ui.button(tl!("Delete Tool Preset")).clicked() {
                            action = Some(("tool.presets.edit".into(), json!({"action": "delete", "preset": name})));
                            ui.close();
                        }
                    });
                }
                if can_star {
                    let star_rect = Rect::from_min_max(pos2(label_rect.right(), row.top()), row.max);
                    let hint = if preset.favorite { tl!("Remove from Brush Favorites") } else { tl!("Add to Brush Favorites") };
                    if favorite_star(ui, star_rect, row_id.with("star"), &resp, preset.favorite, hint, name) {
                        action = Some(("tool.presets.edit".into(), json!({"action":"favorite", "preset":name, "favorite":!preset.favorite})));
                    }
                }
            }
        });
    });
    if !favorites_only {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            crate::widgets::checkbox(ui, &mut app.ui.presets_ui.current_tool_only, tl!("Current Tool Only"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let new = crate::icons::button(ui, "plus", 24.0, false, tl!("Create new tool preset"));
                new.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tl!("Create new tool preset")));
                if new.clicked() {
                    let label = cur.label().to_string();
                    let opts = json!({"toolOptions": serde_json::to_value(&app.ui.tool_options).unwrap_or_default()});
                    action = Some(("tool.presets.new".into(), json!({"name": label, "tool": tool_id(cur), "options": opts})));
                }
            });
        });
    }
    if let Some(n) = pick {
        app.ui.presets_ui.selected.insert("toolPresets".into(), n.clone());
        select_tool_preset(app, &n);
    }
    if let Some((cmd, p)) = action {
        tool_action(app, &cmd, p);
    }
}

fn tool_action(app: &mut PhotocraftApp, cmd: &str, p: Value) {
    let created = cmd == "tool.presets.new";
    let renamed = (p.get("action").and_then(Value::as_str) == Some("rename")).then(|| p.get("name").and_then(Value::as_str).unwrap_or_default().to_string());
    let deleted = p.get("action").and_then(Value::as_str) == Some("delete");
    let edited = p.get("preset").and_then(Value::as_str).map(str::to_string);
    let result = run(app, cmd, p);
    if result.is_some() && edited.as_ref() == app.ui.presets_ui.selected.get("toolPresets") {
        if let Some(name) = renamed {
            app.ui.presets_ui.selected.insert("toolPresets".into(), name);
        } else if deleted {
            app.ui.presets_ui.selected.remove("toolPresets");
        }
    }
    if let Some(r) = result
        && created
    {
        let n = r["name"].as_str().unwrap_or_default().to_string();
        app.ui.presets_ui.selected.insert("toolPresets".into(), n.clone());
        app.ui.presets_ui.renaming = Some(("toolPresets".into(), n.clone(), n));
    }
}

fn new_tool_preset(app: &mut PhotocraftApp) {
    let cur = app.ui.tool;
    tool_action(
        app,
        "tool.presets.new",
        json!({"name":cur.label(),"tool":tool_id(cur),"options":{"toolOptions":serde_json::to_value(&app.ui.tool_options).unwrap_or_default()}}),
    );
}

pub(crate) fn tool_file_result(app: &mut PhotocraftApp, result: Result<Value, String>, label: &str) {
    match result {
        Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => {}
        Ok(r) if r.get("pending").and_then(Value::as_bool) == Some(true) => {
            app.ui.status_error = false;
            app.ui.status = label.into();
        }
        Ok(r) => {
            app.ui.status_error = false;
            app.ui.status = format!("{label}: {}", r.get("count").and_then(Value::as_u64).unwrap_or(0));
        }
        Err(e) => {
            app.ui.status_error = true;
            app.ui.status = e;
        }
    }
}

/// Content for the existing top-right panel menu, shared by native and docked hosts.
pub(crate) fn tool_presets_menu(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // Selected menu labels must use the selection foreground (white on Classic navy).
    ui.visuals_mut().override_text_color = None;
    let selected = app.ui.presets_ui.selected.get("toolPresets").cloned().filter(|n| app.session.presets.tool_presets.iter().any(|p| &p.name == n));
    if ui.button(tl!("New Tool Preset…")).clicked() {
        new_tool_preset(app);
        ui.close();
    }
    ui.separator();
    if ui.add_enabled(selected.is_some(), egui::Button::new(tl!("Rename Tool Preset…"))).clicked() {
        if let Some(n) = selected.clone() {
            app.ui.presets_ui.renaming = Some(("toolPresets".into(), n.clone(), n));
        }
        ui.close();
    }
    if ui.add_enabled(selected.is_some(), egui::Button::new(tl!("Delete Tool Preset"))).clicked() {
        if let Some(n) = selected.clone() {
            tool_action(app, "tool.presets.edit", json!({"action":"delete","preset":n}));
        }
        ui.close();
    }
    ui.separator();
    ui.checkbox(&mut app.ui.presets_ui.tool_sort_by_tool, tl!("Sort by Tool"));
    if ui.selectable_label(!app.ui.presets_ui.current_tool_only, tl!("Show All Tool Presets")).clicked() {
        app.ui.presets_ui.current_tool_only = false;
        ui.close();
    }
    if ui.selectable_label(app.ui.presets_ui.current_tool_only, tl!("Show Current Tool Presets")).clicked() {
        app.ui.presets_ui.current_tool_only = true;
        ui.close();
    }
    ui.separator();
    ui.selectable_value(&mut app.ui.presets_ui.tool_list_view, ToolPresetView::Text, tl!("Text Only"));
    ui.selectable_value(&mut app.ui.presets_ui.tool_list_view, ToolPresetView::Small, tl!("Small List"));
    ui.selectable_value(&mut app.ui.presets_ui.tool_list_view, ToolPresetView::Large, tl!("Large List"));
    ui.separator();
    if ui.button(tl!("Reset Tool")).clicked() {
        reset_tool_options(app, false);
        ui.close();
    }
    if ui.button(tl!("Reset All Tools")).clicked() {
        reset_tool_options(app, true);
        ui.close();
    }
    ui.separator();
    if ui.button(tl!("Preset Manager…")).clicked() {
        app.ui.presets_ui.manager = true;
        app.ui.presets_ui.manager_tools = true;
        app.ui.presets_ui.manager_selected.clear();
        app.ui.presets_ui.manager_category.clear();
        app.ui.presets_ui.manager_anchor = None;
        ui.close();
    }
    ui.separator();
    if ui.button(tl!("Reset Tool Presets…")).clicked() {
        let fields = serde_json::Map::from_iter([
            ("__command".into(), json!("tool.presets.reset")),
            ("__label".into(), json!(tl!("Reset Tool Presets…"))),
            ("__form".into(), json!(true)),
        ]);
        app.ui.open_dialog(crate::state::DialogKind::Command, fields);
        ui.close();
    }
    if ui.button(tl!("Load Tool Presets…")).clicked() {
        crate::preset_files_ui::queue_tools(ui.ctx(), crate::preset_files_ui::ToolsFileAction::Load, app.frame);
        ui.close();
    }
    if ui.button(tl!("Save Tool Presets…")).on_hover_text(tl!("Native .pctools format preserves all tool options, colours and brush tips.")).clicked() {
        crate::preset_files_ui::queue_tools(ui.ctx(), crate::preset_files_ui::ToolsFileAction::Save, app.frame);
        ui.close();
    }
    if ui.button(tl!("Replace Tool Presets…")).clicked() {
        crate::preset_files_ui::queue_tools(ui.ctx(), crate::preset_files_ui::ToolsFileAction::Replace, app.frame);
        ui.close();
    }
    ui.separator();
    let convertible = selected
        .as_ref()
        .is_some_and(|n| app.session.presets.tool_presets.iter().any(|p| &p.name == n && p.options.get("brush").is_some_and(Value::is_object)));
    if ui.add_enabled(convertible, egui::Button::new(tl!("Convert to Brush Preset"))).clicked() {
        let r = app.run("tool.presets.convertToBrushes", json!({"presets":selected.into_iter().collect::<Vec<_>>()}));
        tool_file_result(app, r, tl!("Convert to Brush Preset"));
        ui.close();
    }
    if ui.button(tl!("Convert All to Brush Presets")).clicked() {
        let r = app.run("tool.presets.convertToBrushes", json!({}));
        tool_file_result(app, r, tl!("Convert All to Brush Presets"));
        ui.close();
    }
}

fn reset_tool_options(app: &mut PhotocraftApp, all: bool) {
    let tool = app.ui.tool;
    let brushy = matches!(
        tool,
        Tool::Brush
            | Tool::Pencil
            | Tool::MixerBrush
            | Tool::Eraser
            | Tool::BackgroundEraser
            | Tool::CloneStamp
            | Tool::Healing
            | Tool::SpotHealing
            | Tool::HistoryBrush
            | Tool::Blur
            | Tool::Sharpen
            | Tool::Smudge
            | Tool::Dodge
            | Tool::Burn
            | Tool::Sponge
    );
    if (all || brushy) && run(app, "tools.setBrush", json!({"reset":true,"summary":true})).is_none() {
        return;
    }
    let defaults = crate::state::ToolOptions::default();
    if all {
        app.ui.tool_options = defaults;
        return;
    }
    let keys: &[&str] = match tool {
        Tool::Move => &["move_auto_select", "move_target", "move_show_transform"],
        Tool::RectMarquee | Tool::EllipseMarquee => &["feather", "anti_alias", "marquee_style", "marquee_width", "marquee_height"],
        Tool::Lasso | Tool::PolygonLasso => &["feather", "anti_alias"],
        Tool::MagneticLasso => &["feather", "anti_alias", "magnetic_width", "magnetic_contrast", "magnetic_frequency", "magnetic_pressure"],
        Tool::MagicWand => &["tolerance", "contiguous", "anti_alias", "sample_all_layers"],
        Tool::QuickSelection => &["sample_all_layers", "enhance_edge"],
        Tool::ObjectSelection => &["sample_all_layers", "smart_object_selection"],
        Tool::Crop => &["crop_ratio", "crop_delete"],
        Tool::Gradient => &["gradient_style", "gradient_reverse", "gradient_dither", "gradient_classic", "gradient_blend_mode", "fill_opacity"],
        Tool::PaintBucket => &["bucket_fill_pattern", "tolerance", "contiguous", "anti_alias", "fill_opacity", "sample_all_layers"],
        Tool::Type | Tool::VerticalType => &["type_font", "type_style", "type_size", "type_aa", "type_align"],
        Tool::CloneStamp | Tool::Healing => &["clone_aligned", "clone_sample"],
        Tool::SpotHealing => &["spot_type", "sample_all_layers"],
        Tool::Patch => &["patch_mode"],
        Tool::ContentAwareMove => &["cam_mode", "cam_structure", "cam_color"],
        Tool::Dodge | Tool::Burn => &["tone_range", "exposure", "protect_tones"],
        Tool::Sponge => &["sponge_mode", "vibrance", "strength"],
        Tool::Blur | Tool::Sharpen | Tool::Smudge => &["strength", "protect_detail", "finger_painting", "sample_all_layers"],
        Tool::Pen => &["vector_mode"],
        Tool::Rectangle | Tool::EllipseShape | Tool::Triangle | Tool::Polygon | Tool::Line | Tool::CustomShape => {
            &["vector_mode", "shape_fill", "stroke_width", "corner_radius", "polygon_sides", "line_weight"]
        }
        Tool::MagicEraser => &["tolerance", "contiguous", "anti_alias", "sample_all_layers", "magic_eraser_opacity"],
        Tool::BackgroundEraser => &["bg_sampling", "bg_limits", "bg_tolerance", "bg_protect_fg"],
        Tool::Zoom => &["zoom_scrubby"],
        Tool::Pencil => &["pencil_auto_erase"],
        _ => &[],
    };
    if let (Ok(mut current), Ok(default)) = (serde_json::to_value(&app.ui.tool_options), serde_json::to_value(defaults)) {
        for key in keys {
            if let Some(v) = default.get(*key) {
                current[*key] = v.clone();
            }
        }
        if let Ok(options) = serde_json::from_value(current) {
            app.ui.tool_options = options;
        }
    }
}

const TOOL_MENU_POPUP: &str = "tool-presets-menu";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolMenuHost {
    Container(u64),
    Legacy,
}

pub(crate) fn open_tool_presets_native(app: &PhotocraftApp, ctx: &egui::Context, host: ToolMenuHost, position: Pos2) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(TOOL_MENU_POPUP), host));
    crate::native_popup_ui::toggle(ctx, TOOL_MENU_POPUP, position, app.frame);
}

/// Render from ROOT so the header menu can extend past a narrow floating panel's HWND.
pub(crate) fn show_tool_presets_native(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if ctx.embed_viewports() || !crate::native_popup_ui::is_open(ctx, TOOL_MENU_POPUP) {
        return;
    }
    let Some(host) = ctx.data(|data| data.get_temp::<ToolMenuHost>(egui::Id::new(TOOL_MENU_POPUP))) else {
        crate::native_popup_ui::close(ctx);
        return;
    };
    let container = match host {
        ToolMenuHost::Container(id) => app.ui.dock.containers.iter().find(|c| c.id == id && !c.closed).cloned(),
        ToolMenuHost::Legacy => None,
    };
    if matches!(host, ToolMenuHost::Container(_)) && container.is_none() {
        crate::native_popup_ui::close(ctx);
        return;
    }
    #[derive(Clone, Copy)]
    enum HostAction {
        ToggleFloat,
        Close,
        Collapse,
        Move(Option<crate::dock::Group>),
    }
    let mut host_action = None;
    let height = if container.is_some() { 650.0 } else { 740.0 };
    crate::native_popup_ui::show(app, ctx, TOOL_MENU_POPUP, tl!("Tool Presets"), vec2(280.0, height), |app, ui| {
        let response = ui.scope_builder(
            egui::UiBuilder::new()
                .ui_stack_info(egui::UiStackInfo::new(egui::UiKind::Menu))
                .layout(egui::Layout::top_down_justified(egui::Align::LEFT))
                .closable(),
            |ui| {
                egui::menu::menu_style(ui.style_mut());
                ui.spacing_mut().interact_size.y = 24.0;
                tool_presets_menu(app, ui);
                ui.separator();
                if let Some(container) = &container {
                    if ui.button(if container.floating { tl!("Dock Panel") } else { tl!("Float Panel") }).clicked() {
                        host_action = Some(HostAction::ToggleFloat);
                        ui.close();
                    }
                } else {
                    let group = crate::dock::Group::ToolPresets;
                    let collapsed = app.ui.dock.is_collapsed(group);
                    if ui.button(if collapsed { tl!("Expand Panel Group") } else { tl!("Collapse Panel Group") }).clicked() {
                        host_action = Some(HostAction::Collapse);
                        ui.close();
                    }
                    let order: Vec<_> = app.ui.dock.order().into_iter().filter(|g| g.shown(&app.ui.panels)).collect();
                    let position = order.iter().position(|g| *g == group).unwrap_or(0);
                    let locked = app.session.prefs().workspace_locked;
                    if ui.add_enabled(!locked && position > 0, egui::Button::new(tl!("Move Group Up"))).clicked() {
                        host_action = Some(HostAction::Move(order.get(position.saturating_sub(1)).copied()));
                        ui.close();
                    }
                    if ui.add_enabled(!locked && position + 1 < order.len(), egui::Button::new(tl!("Move Group Down"))).clicked() {
                        host_action = Some(HostAction::Move(order.get(position + 2).copied()));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tl!("Float Panel")).clicked() {
                        host_action = Some(HostAction::ToggleFloat);
                        ui.close();
                    }
                }
                if ui.button(tl!("Close Tab Group")).clicked() {
                    host_action = Some(HostAction::Close);
                    ui.close();
                }
            },
        );
        response.response.should_close()
    });
    let group = crate::dock::Group::ToolPresets;
    match (host, host_action) {
        (ToolMenuHost::Container(id), Some(HostAction::ToggleFloat)) => {
            if let Some(c) = app.ui.dock.containers.iter_mut().find(|c| c.id == id) {
                c.floating = !c.floating;
                c.stack = None;
                c.auto_properties = false;
            }
        }
        (ToolMenuHost::Container(id), Some(HostAction::Close)) => crate::panel_workspace::close_containers(app, &[id]),
        (ToolMenuHost::Legacy, Some(HostAction::ToggleFloat)) => {
            crate::panel_workspace::float_group(app, ctx, group);
            app.ui.panels.tool_presets_floating = true;
            app.ui.presets_ui.tool_presets = true;
        }
        (ToolMenuHost::Legacy, Some(HostAction::Close)) => app.ui.panels.tool_presets = false,
        (ToolMenuHost::Legacy, Some(HostAction::Collapse)) => app.ui.dock.set_collapsed(group, !app.ui.dock.is_collapsed(group)),
        (ToolMenuHost::Legacy, Some(HostAction::Move(before))) => app.ui.dock.move_group(group, before),
        _ => {}
    }
}

/// One searchable, multi-select manager for both painting preset libraries.
pub fn manager(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.ui.presets_ui.manager {
        return;
    }
    let mut open = true;
    let mut delete = false;
    let mut state = app.ui.presets_ui.clone();
    let embedded = egui::Window::new("笔刷与工具预设管理")
        .drag_area(egui::WindowDrag::TitleBar)
        .id(egui::Id::new("painting-preset-manager"))
        .open(&mut open)
        .resizable(true)
        .default_size(vec2(700., 650.));
    let native_close = crate::panel_workspace::native::auxiliary(
        app,
        ctx,
        crate::panel_workspace::native::Auxiliary {
            key: "painting-preset-manager",
            title: "笔刷与工具预设管理",
            position: pos2(100.0, 100.0),
            size: vec2(700.0, 650.0),
        },
        embedded,
        |app, ui| {
            ui.horizontal(|ui| {
                let old = state.manager_tools;
                ui.selectable_value(&mut state.manager_tools, false, "全部笔刷");
                ui.selectable_value(&mut state.manager_tools, true, "全部工具预设");
                if old != state.manager_tools {
                    state.manager_selected.clear();
                    state.manager_category.clear();
                    state.manager_anchor = None;
                }
            });
            ui.add(egui::TextEdit::singleline(&mut state.manager_search).hint_text("搜索名称 / 分组 / 工具"));
            let needle = state.manager_search.to_lowercase();
            let items: Vec<(String, String)> = if state.manager_tools {
                app.session.presets.tool_presets.iter().map(|p| (p.name.clone(), p.tool.clone())).collect()
            } else {
                app.session.tools.presets.iter().map(|p| (p.name.clone(), p.group.clone())).collect()
            };
            let categories: BTreeSet<_> = items.iter().map(|(_, g)| g.clone()).filter(|g| !g.is_empty()).collect();
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut state.manager_category, String::new(), "所有类别");
                for category in categories {
                    let label = match category.as_str() {
                        "brush" => "画笔",
                        "mixerBrush" => "混合画笔",
                        "pencil" => "铅笔",
                        "eraser" => "橡皮擦",
                        "smudge" => "涂抹",
                        "cloneStamp" => "仿制图章",
                        "gradient" => "渐变",
                        "paintBucket" => "油漆桶",
                        _ => &category,
                    };
                    ui.selectable_value(&mut state.manager_category, category.clone(), label);
                }
            });
            let visible: Vec<_> = items
                .iter()
                .filter(|(n, g)| (state.manager_category.is_empty() || *g == state.manager_category) && format!("{n} {g}").to_lowercase().contains(&needle))
                .collect();
            state.manager_selected.retain(|n| items.iter().any(|(name, _)| name == n));
            ui.horizontal(|ui| {
                if ui.button("全选搜索结果").clicked() {
                    state.manager_selected.extend(visible.iter().map(|(n, _)| n.clone()));
                }
                if ui.button("取消选择").clicked() {
                    state.manager_selected.clear();
                }
                ui.label(format!("显示 {} / 共 {}，已选 {}", visible.len(), items.len(), state.manager_selected.len()));
            });
            egui::ScrollArea::vertical().max_height((ui.available_height() - 55.).max(80.)).auto_shrink([false, false]).show_palette(ui, |ui| {
                let columns = ((ui.available_width() / 280.).floor() as usize).clamp(1, 12);
                let cell_width = ((ui.available_width() - (columns - 1) as f32 * ui.spacing().item_spacing.x) / columns as f32).max(120.);
                egui::Grid::new("preset-manager-grid").num_columns(columns).show(ui, |ui| {
                    for (index, (name, group)) in visible.iter().enumerate() {
                        let mut selected = state.manager_selected.contains(name);
                        let response = ui.add_sized(vec2(cell_width, 28.), egui::Checkbox::new(&mut selected, name.as_str()));
                        if response.changed() {
                            manager_selection(&mut state, &visible, name, selected, ui.input(|i| i.modifiers.shift));
                        }
                        response.on_hover_text(format!("{name}\n{group}\nShift：选择连续范围"));
                        if (index + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
            });
            delete = ui.add_enabled(!state.manager_selected.is_empty(), egui::Button::new(format!("删除选中的 {} 项", state.manager_selected.len()))).clicked();
        },
    );
    state.manager = open && !native_close;
    if delete {
        let kind = if state.manager_tools { "tools" } else { "brushes" };
        if run(app, "presets.deleteBatch", json!({"kind":kind,"names":state.manager_selected})).is_some() {
            state.manager_selected.clear();
        }
    }
    app.ui.presets_ui = state;
}

fn manager_selection(state: &mut PresetUi, visible: &[&(String, String)], name: &str, selected: bool, shift: bool) {
    let range = state.manager_anchor.as_ref().and_then(|anchor| visible.iter().position(|(n, _)| n == anchor).zip(visible.iter().position(|(n, _)| n == name)));
    if shift && let Some((a, b)) = range {
        for (n, _) in visible.iter().skip(a.min(b)).take(a.abs_diff(b) + 1) {
            if selected {
                state.manager_selected.insert(n.clone());
            } else {
                state.manager_selected.remove(n);
            }
        }
    } else {
        if selected {
            state.manager_selected.insert(name.into());
        } else {
            state.manager_selected.remove(name);
        }
        state.manager_anchor = Some(name.into());
    }
}

#[cfg(test)]
mod manager_range_tests {
    use super::*;
    #[test]
    fn shift_select_and_deselect_follow_visible_order_and_ignore_hidden_anchor() {
        let items: Vec<_> = (0..6).map(|i| (format!("p{i}"), "brush".into())).collect();
        let visible: Vec<_> = items.iter().collect();
        let mut state = PresetUi::default();
        manager_selection(&mut state, &visible, "p1", true, false);
        manager_selection(&mut state, &visible, "p4", true, true);
        assert_eq!(state.manager_selected.len(), 4);
        manager_selection(&mut state, &visible, "p3", false, true);
        assert_eq!(state.manager_selected, BTreeSet::from(["p4".into()]));
        manager_selection(&mut state, &visible[4..], "p5", true, true);
        assert_eq!(state.manager_selected, BTreeSet::from(["p4".into(), "p5".into()]));
    }
}

// ------------------------------------------------------------------ Clone Source

pub fn clone_source_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let cs = app.session.presets.clone.clone();
    let slot = cs.active().clone();
    let mut action: Option<Value> = None;
    // The five source buttons.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for i in 0..photocraft_engine::presets::clone_source::SLOTS {
            let set = cs.slots[i].source.is_some();
            let tip = match cs.slots[i].source {
                Some(s) => format!("Clone source {}: {:.0}, {:.0}", i + 1, s[0], s[1]),
                None => crate::i18n::fmt(
                    tl!("Clone source {n} ({key}-click with Clone Stamp to set)"),
                    &[("n", &(i + 1).to_string()), ("key", &crate::shortcuts::pretty("Alt"))],
                ),
            };
            let r = crate::icons::button(ui, "stamp", 30.0, cs.active == i, &tip);
            if set {
                let d = r.rect.right_bottom() - vec2(6.0, 6.0);
                ui.painter().circle_filled(d, 2.5, t.accent);
            }
            if r.clicked() {
                run(app, "cloneSource.select", json!({"index": i}));
            }
        }
    });
    ui.add_space(4.0);
    let src_line =
        match (slot.source, slot.layer.and_then(|l| app.session.active().and_then(|d| d.doc.layer(photocraft_doc::LayerId(l)).map(|x| x.name.clone())))) {
            (Some(_), Some(l)) => format!("Source: {} : {l}", app.session.active().map(|d| d.doc.name.clone()).unwrap_or_default()),
            (Some(_), None) => "Source: set".to_string(),
            _ => crate::i18n::fmt(tl!("Source: not set ({key}-click with Clone Stamp)"), &[("key", &crate::shortcuts::pretty("Alt"))]),
        };
    ui.label(egui::RichText::new(src_line).color(t.text_dim).size(11.0));
    ui.add_space(4.0);
    let lbl = |ui: &mut egui::Ui, s: &str| {
        ui.add_sized(vec2(18.0, 18.0), egui::Label::new(egui::RichText::new(s).color(t.text_dim).size(11.5)));
    };
    let off = slot.offset().unwrap_or([0.0, 0.0]);
    let (mut ox, mut oy) = (off[0] as f32, off[1] as f32);
    let (mut w, mut h) = (slot.scale[0] as f32, slot.scale[1] as f32);
    let mut rot = slot.rotation as f32;
    egui::Grid::new("clone-src-grid").num_columns(4).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
        lbl(ui, "X:");
        if crate::widgets::value_field(ui, &mut ox, -30000.0..=30000.0, "px", 72.0).changed() && slot.source.is_some() {
            action = Some(json!({"offset": [ox, oy]}));
        }
        lbl(ui, "W:");
        if crate::widgets::value_field(ui, &mut w, -1000.0..=1000.0, "%", 64.0).changed() {
            action = Some(json!({"width": w}));
        }
        ui.end_row();
        lbl(ui, "Y:");
        if crate::widgets::value_field(ui, &mut oy, -30000.0..=30000.0, "px", 72.0).changed() && slot.source.is_some() {
            action = Some(json!({"offset": [ox, oy]}));
        }
        lbl(ui, "H:");
        if crate::widgets::value_field(ui, &mut h, -1000.0..=1000.0, "%", 64.0).changed() {
            action = Some(json!({"height": h}));
        }
        ui.end_row();
        lbl(ui, "A:");
        if crate::widgets::value_field(ui, &mut rot, -180.0..=180.0, "°", 72.0).changed() {
            action = Some(json!({"rotation": rot}));
        }
        ui.horizontal(|ui| {
            if crate::icons::button(ui, "arrow-left-right", 22.0, slot.flip_h, tl!("Flip Horizontal")).clicked() {
                action = Some(json!({"flipH": !slot.flip_h}));
            }
            if crate::icons::button(ui, "rotate-cw", 22.0, false, tl!("Reset Transform")).clicked() {
                run(app, "cloneSource.resetTransform", json!({}));
            }
        });
        ui.horizontal(|ui| {
            if crate::icons::button(ui, "scaling", 22.0, slot.flip_v, tl!("Flip Vertical")).clicked() {
                action = Some(json!({"flipV": !slot.flip_v}));
            }
        });
        ui.end_row();
    });
    if let Some(p) = action {
        run(app, "cloneSource.set", p);
    }
    ui.add_space(6.0);
    crate::widgets::hairline(ui);
    ui.add_space(4.0);
    // Overlay options.
    let mut o = cs.overlay.clone();
    let before = o.clone();
    crate::widgets::checkbox(ui, &mut o.show, tl!("Show Overlay"));
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(egui::RichText::new(tl!("Opacity:")).color(t.text_dim).size(11.5));
        crate::widgets::value_field(ui, &mut o.opacity, 0.0..=100.0, "%", 56.0);
        let opts = [
            ("normal".to_string(), tl!("Normal")),
            ("darken".to_string(), tl!("Darken")),
            ("lighten".to_string(), tl!("Lighten")),
            ("difference".to_string(), tl!("Difference")),
        ];
        crate::widgets::dropdown(ui, "clone-overlay-mode", &mut o.blend, &opts, 90.0);
    });
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        crate::widgets::checkbox(ui, &mut o.clipped, tl!("Clipped"));
        crate::widgets::checkbox(ui, &mut o.auto_hide, tl!("Auto Hide"));
        crate::widgets::checkbox(ui, &mut o.invert, tl!("Invert"));
    });
    if o != before {
        run(
            app,
            "cloneSource.overlay",
            json!({"show": o.show, "opacity": o.opacity, "clipped": o.clipped, "autoHide": o.auto_hide, "invert": o.invert, "blend": o.blend}),
        );
    }
}

/// Where the active clone source samples for document point `at` (for the canvas marker).
/// The first stroke anchors at its press, so the marker follows before the stroke commits.
pub fn clone_sample_point(app: &PhotocraftApp, at: Option<[f64; 2]>) -> Option<[f64; 2]> {
    use photocraft_engine::presets::clone_source::{Mapping, transform_matrix};
    let s = app.session.presets.clone.active();
    let src = s.source?;
    let stroking = app.drag.as_ref().filter(|d| matches!(d.tool, Tool::CloneStamp | Tool::Healing)).map(|d| d.start);
    let anchor = if app.ui.tool_options.clone_aligned { s.anchor.or(stroking) } else { stroking };
    match (anchor, at) {
        (Some(a), Some(h)) => {
            let m = Mapping { source: (src[0], src[1]), anchor: (a[0], a[1]), m: transform_matrix(s.scale, s.rotation, s.flip_h, s.flip_v) };
            let (x, y) = m.map(h[0], h[1]);
            Some([x, y])
        }
        _ => Some(src),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::invoke;

    fn app() -> (PhotocraftApp, egui::Context) {
        let ctx = egui::Context::default();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
        (app, ctx)
    }

    #[test]
    fn window_menu_toggles_panels_and_color_tabs() {
        let (mut app, ctx) = app();
        for id in PANELS {
            assert!(crate::menus::is_live(id), "{id}");
        }
        invoke(&mut app, &ctx, "window.panel.gradients", Value::Null).unwrap();
        assert!(app.ui.panels.color && app.ui.dock_tabs.color == 2);
        assert_eq!(checked(&app, "window.panel.gradients"), Some(true));
        assert_eq!(checked(&app, "window.panel.patterns"), Some(false));
        invoke(&mut app, &ctx, "window.panel.patterns", Value::Null).unwrap();
        assert_eq!(app.ui.dock_tabs.color, 3);
        // Choosing it again hides the card.
        invoke(&mut app, &ctx, "window.panel.patterns", Value::Null).unwrap();
        assert!(!app.ui.panels.color);
        for (id, f) in [("window.panel.styles", 0), ("window.panel.shapes", 1), ("window.panel.toolPresets", 2), ("window.panel.cloneSource", 3)] {
            invoke(&mut app, &ctx, id, Value::Null).unwrap();
            let p = &app.ui.presets_ui;
            assert!([p.styles, p.shapes, p.tool_presets, p.clone_source][f], "{id}");
            assert_eq!(checked(&app, id), Some(true));
            invoke(&mut app, &ctx, id, json!({"show": false})).unwrap();
            assert_eq!(checked(&app, id), Some(false));
        }
    }

    #[test]
    fn brush_favorites_star_does_not_select_and_favorite_row_applies_original_tool() {
        use egui_kittest::kittest::Queryable;
        let (mut app, _) = app();
        app.ui.tool = Tool::Brush;
        app.ui.presets_ui.current_tool_only = false;
        app.run("tool.presets.new", json!({"name":"Wet Test","tool":"Mixer Brush Tool","options":{"brush":{"size":37.0}}})).unwrap();
        app.run("tool.presets.new", json!({"name":"Smudge Test","tool":"Smudge Tool","options":{"brush":{"size":23.0}}})).unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(vec2(330.0, 540.0)).build_ui_state(
            |ui, (app, favorites): &mut (PhotocraftApp, bool)| {
                if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    tool_preset_list(app, ui, *favorites);
                }
            },
            (app, false),
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
        h.run_steps(3);
        let before = h.state().0.session.tools.brush.clone();
        assert!(h.query_by_label("Add to Brush Favorites · Radial Gradient").is_none());
        for name in ["Wet Test", "Smudge Test", "Soft Eraser 60 px"] {
            h.get_by_label(&format!("Add to Brush Favorites · {name}")).click();
            h.run_steps(3);
            assert_eq!(h.state().0.ui.tool, Tool::Brush);
            assert_eq!(h.state().0.session.tools.brush, before);
        }
        h.state_mut().0.ui.presets_ui.current_tool_only = true;
        h.state_mut().1 = true;
        h.run_steps(3);
        assert!(h.query_by_label("Soft Round 100 px").is_none());
        for (name, tool, size) in [("Wet Test", Tool::MixerBrush, 37.0), ("Smudge Test", Tool::Smudge, 23.0), ("Soft Eraser 60 px", Tool::Eraser, 60.0)] {
            h.get_by_label(name).click();
            h.run_steps(3);
            assert_eq!(h.state().0.ui.tool, tool);
            assert_eq!(h.state().0.session.tools.brush.size, size);
            h.get_by_label(&format!("Remove from Brush Favorites · {name}")).click();
            h.run_steps(3);
            assert!(h.query_by_label(name).is_none());
            assert_eq!(h.state().0.ui.tool, tool);
        }
    }

    #[test]
    fn tool_preset_switches_tool_and_options() {
        let (mut app, _) = app();
        app.ui.tool = Tool::Brush;
        select_tool_preset(&mut app, "Radial Gradient");
        assert_eq!(app.ui.tool, Tool::Gradient);
        assert_eq!(app.ui.tool_options.gradient_style, "radial");
        select_tool_preset(&mut app, "Soft Eraser 60 px");
        assert_eq!(app.ui.tool, Tool::Eraser);
        assert_eq!(app.session.tools.brush.size, 60.0);
        assert_eq!(tool_id(Tool::CloneStamp), "cloneStamp");
        assert_eq!(Tool::from_name(&tool_id(Tool::CustomShape)), Some(Tool::CustomShape));
    }

    #[test]
    fn reset_current_tool_preserves_other_tool_options_and_libraries() {
        let (mut app, _) = app();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_style = "radial".into();
        app.ui.tool_options.type_size = 101.0;
        app.session.tools.brush.size = 127.0;
        let library = app.session.presets.tool_presets.clone();
        reset_tool_options(&mut app, false);
        assert_eq!(app.ui.tool_options.gradient_style, "linear");
        assert_eq!(app.ui.tool_options.type_size, 101.0);
        assert_eq!(app.session.tools.brush.size, 127.0);
        reset_tool_options(&mut app, true);
        assert_eq!(app.ui.tool_options, crate::state::ToolOptions::default());
        assert_eq!(app.session.tools.brush, photocraft_engine::paint::BrushSettings::default());
        assert_eq!(app.session.presets.tool_presets, library);
    }

    #[test]
    fn tool_list_view_and_sort_survive_layout_restore() {
        let (mut source, _) = app();
        source.ui.presets_ui.tool_list_view = ToolPresetView::Large;
        source.ui.presets_ui.tool_sort_by_tool = true;
        let snapshot = crate::dock::snapshot(&source);
        let (mut next, _) = app();
        crate::dock::apply(&mut next, &snapshot);
        assert_eq!(next.ui.presets_ui.tool_list_view, ToolPresetView::Large);
        assert!(next.ui.presets_ui.tool_sort_by_tool);
    }

    #[test]
    fn floating_tool_header_uses_an_independent_native_popup_and_keeps_source_host() {
        let (app, ctx) = app();
        let source = egui::ViewportId::from_hash_of("narrow-tool-panel");
        let mut input = egui::RawInput { viewport_id: source, ..Default::default() };
        input
            .viewports
            .insert(source, egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(pos2(1000.0, 100.0), vec2(250.0, 400.0))), ..Default::default() });
        let mut out = ctx.run_ui(input, |ui| open_tool_presets_native(&app, ui.ctx(), ToolMenuHost::Container(77), pos2(220.0, 24.0)));
        out.textures_delta.clear();
        assert!(crate::native_popup_ui::is_open(&ctx, TOOL_MENU_POPUP));
        assert_ne!(crate::native_popup_ui::active_viewport(&ctx), Some(source));
        assert_eq!(ctx.data(|data| data.get_temp::<ToolMenuHost>(egui::Id::new(TOOL_MENU_POPUP))), Some(ToolMenuHost::Container(77)));
    }

    #[test]
    fn top_tool_preset_menu_has_ps_order_and_footer_only_keeps_filter_and_new() {
        use egui_kittest::kittest::Queryable;
        let mut h =
            egui_kittest::Harness::builder().with_size(vec2(360.0, 1000.0)).build_ui_state(|ui, app: &mut PhotocraftApp| tool_presets_menu(app, ui), app().0);
        h.run_steps(3);
        let labels = [
            "New Tool Preset…",
            "Rename Tool Preset…",
            "Delete Tool Preset",
            "Sort by Tool",
            "Show All Tool Presets",
            "Show Current Tool Presets",
            "Text Only",
            "Small List",
            "Large List",
            "Reset Tool",
            "Reset All Tools",
            "Preset Manager…",
            "Reset Tool Presets…",
            "Load Tool Presets…",
            "Save Tool Presets…",
            "Replace Tool Presets…",
            "Convert to Brush Preset",
            "Convert All to Brush Presets",
        ];
        let mut y = f32::NEG_INFINITY;
        for label in labels {
            let node = h.query_all_by_label(label).next().unwrap_or_else(|| panic!("missing menu item {label}"));
            let current = node.rect().min.y;
            assert!(current > y, "{label} is out of order");
            y = current;
        }
        let mut panel = egui_kittest::Harness::builder().with_size(vec2(300.0, 600.0)).build_ui_state(
            |ui, app: &mut PhotocraftApp| {
                if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    tool_presets_panel(app, ui);
                }
            },
            app().0,
        );
        PhotocraftApp::setup_context(&panel.ctx, crate::theme::ThemeKind::Studio);
        panel.run_steps(3);
        assert!(panel.query_by_label("Current Tool Only").is_some());
        assert!(panel.query_by_label("Create new tool preset").is_some());
        assert!(panel.query_by_label("Import Tool Presets… (.tpl)").is_none());
        assert!(panel.query_by_label("Delete tool preset").is_none());
    }

    #[test]
    fn tool_menu_selected_labels_use_selection_foreground_in_every_theme() {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text.fallback_color),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        for theme in crate::theme::ThemeKind::ALL {
            let ctx = egui::Context::default();
            PhotocraftApp::setup_context(&ctx, theme);
            let mut app = app().0;
            app.ui.presets_ui.current_tool_only = true;
            for _ in 0..3 {
                let mut output = ctx
                    .run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(360.0, 1000.0))), ..Default::default() }, |ui| {
                        tool_presets_menu(&mut app, ui)
                    });
                output.textures_delta.clear();
                let color = output.shapes.iter().find_map(|s| find(&s.shape, tl!("Show Current Tool Presets")));
                assert_eq!(color, Some(Tokens::get(&ctx).accent_text), "{theme:?}");
            }
        }
    }

    #[test]
    fn custom_shape_tool_places_the_picked_shape() {
        let (mut app, _) = app();
        app.ui.presets_ui.custom_shape = "Star".into();
        finish_custom_shape(&mut app, [4.0, 4.0, 20.0, 20.0], true, json!("#ff0000"), Value::Null);
        let d = app.session.active().unwrap();
        let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert_eq!(l.name, "Star");
        assert!(matches!(l.content, photocraft_doc::LayerContent::Shape(_)));
    }

    #[test]
    fn clone_marker_follows_the_engine_slot() {
        let (mut app, _) = app();
        assert_eq!(clone_sample_point(&app, Some([5.0, 5.0])), None);
        app.run("cloneSource.set", json!({"source": [10, 10]})).unwrap();
        assert_eq!(clone_sample_point(&app, Some([30.0, 30.0])), Some([10.0, 10.0]));
        app.drag = Some(crate::canvas::Drag::new(Tool::CloneStamp, [40.0, 40.0], vec![[50.0, 30.0, 1.0]], egui::Modifiers::NONE, false));
        assert_eq!(clone_sample_point(&app, Some([50.0, 30.0])), Some([20.0, 0.0]));
        app.drag = None;
        app.session.presets.clone.active_mut().anchor = Some([20.0, 20.0]);
        assert_eq!(clone_sample_point(&app, Some([30.0, 30.0])), Some([20.0, 20.0]));
    }

    #[test]
    fn clone_marker_shows_only_while_painting() {
        // #668: ⌥-click used to leave a "+" on the canvas until the next stroke.
        let (mut app, _) = app();
        app.ui.tool = Tool::CloneStamp;
        crate::retouch_ui::set_source(&mut app, 10.0, 10.0);
        app.hover_doc = Some([40.0, 40.0]);
        assert_eq!(crate::retouch_ui::source_marker_point(&app), None, "hovering after ⌥-click shows nothing");
        app.drag = Some(crate::canvas::Drag::new(Tool::CloneStamp, [40.0, 40.0], vec![[40.0, 40.0, 1.0]], egui::Modifiers::NONE, false));
        assert!(crate::retouch_ui::source_marker_point(&app).is_some(), "painting shows where it samples");
        app.drag = None;
        app.ui.tool = Tool::Brush;
        assert_eq!(crate::retouch_ui::source_marker_point(&app), None);
    }
}
