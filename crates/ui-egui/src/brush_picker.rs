//! Photoshop's Brush Preset picker: the options-bar brush chip's popup and the picker a
//! right-click on the canvas opens (`paint_mouse`). It is the quick picker (Size, Hardness and the
//! preset library in its groups); the full editor is the Brush Settings panel (F5), which the
//! picker and the options bar open with one click (#258).
//!
//! The picker edits a copy of the brush; the caller sends the size and hardness edits through
//! `tools.setBrush` ([`crate::brush_panel::commit_gesture`]) and applies the returned [`Pick`]
//! with [`apply`], so every change is a journaled command (Rule 1).

use crate::theme::palette::ScrollAreaPaletteExt;
use std::collections::BTreeSet;

use crate::brush_library_actions::Action;
use egui::{Color32, RichText, Sense, Stroke, pos2, vec2};
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{BrushPreset, MAX_BRUSH_SIZE};
use photocraft_engine::prefs::BrushPickerDisplay;
use serde_json::json;

use crate::brush_panel::{UNGROUPED, full_uv, is_current, run_or_status};
use crate::theme::{self, Tokens};
use crate::{PhotocraftApp, brush_preview, icons, widgets};

pub(crate) mod menus;
mod native;
pub(crate) use native::{close, inspect, maintain, native_viewport, open_at, resize_native, show as show_native};

/// Width of the picker's contents.
pub const WIDTH: f32 = 300.0;
/// A preset cell in the picker's grid.
const CELL: egui::Vec2 = vec2(44.0, 50.0);

/// What a click in the picker asks for beyond the size and hardness edits.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// Pick a preset (`tools.setBrush {"preset": name}`).
    Preset(String),
    /// Open the Brush Settings panel (Window › Brush Settings, F5).
    OpenSettings,
    /// Defer a library operation to the owning application window.
    Manage(Action),
}

/// Picker view state kept in egui memory. The folder state lives in preferences.
#[derive(Clone, Debug)]
struct View {
    filter: String,
    list: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { filter: String::new(), list: true }
    }
}

fn view_id() -> egui::Id {
    egui::Id::new("brush-picker-view")
}

fn open_menu_key(ctx: &egui::Context) -> egui::Id {
    egui::Id::new(("brush-picker-child-menu", ctx.viewport_id()))
}

fn remember_menu(response: &egui::Response) {
    let id = egui::Popup::default_response_id(response);
    let key = open_menu_key(&response.ctx);
    response.ctx.data_mut(|data| data.insert_temp(key, id));
}

fn clear_menu(ctx: &egui::Context) {
    let key = open_menu_key(ctx);
    let menu = ctx.data_mut(|data| {
        let menu = data.get_temp::<egui::Id>(key);
        data.remove::<egui::Id>(key);
        menu
    });
    if let Some(id) = menu {
        egui::Popup::close_id(ctx, id);
    }
    // This is the native picker's session boundary. A reused viewport must
    // start without pictures of menus from the preceding session.
    egui::Popup::discard_menu_transitions(ctx);
}

/// Run what the picker asked for.
pub fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, pick: Option<Pick>) {
    match pick {
        None => {}
        Some(Pick::Preset(name)) => run_or_status(app, "tools.setBrush", json!({ "preset": name, "summary": true })),
        Some(Pick::OpenSettings) => open_settings(app, ctx),
        Some(Pick::Manage(action)) => crate::brush_library_actions::apply(app, ctx, action),
    }
}

/// Show the Brush Settings panel on its settings tab (what F5 does when it is hidden).
pub fn open_settings(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.ui.panels.brush_settings {
        app.ui.brush_tab = 0;
        crate::dock::reveal(app, crate::dock::Group::Brush);
        return;
    }
    if let Err(e) = crate::menus::invoke(app, ctx, "window.panel.brushSettings", json!({})) {
        app.ui.status = e;
    }
}

/// The options-bar button beside the brush chip that shows and hides the Brush Settings panel
/// (Photoshop's "Toggle the Brush Settings panel"). It runs Window › Brush Settings (F5).
pub fn settings_toggle(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let on = app.ui.panels.brush_settings;
    if named(icons::button(ui, "sliders-horizontal", 24.0, on, "Toggle the Brush Settings panel  (F5)"), "Toggle the Brush Settings panel").clicked()
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), "window.panel.brushSettings", json!({}))
    {
        app.ui.status = e;
    }
}

/// An icon button's accessible name (icon buttons have only a tooltip).
fn named(resp: egui::Response, label: &str) -> egui::Response {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp
}

/// The picker's contents: Size, Hardness, a search field with the Brush Settings and New Preset
/// buttons, and the presets in their groups as tip thumbnails.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, b: &mut BrushSettings) -> Option<Pick> {
    body_sized(app, ui, b, WIDTH, 300.0)
}

pub(crate) fn body_sized(app: &mut PhotocraftApp, ui: &mut egui::Ui, b: &mut BrushSettings, width: f32, list_height: f32) -> Option<Pick> {
    let saved = &app.session.prefs().tools;
    let mut collapsed = saved.brush_picker_collapsed_groups.clone();
    let mut display = saved.brush_picker_display.clone();
    let empty = crate::brush_library_actions::empty_groups(app);
    let library = Library { presets: &app.session.tools.presets, recent: &saved.brush_picker_recent, empty: &empty };
    let pick = draw_body(ui, b, &library, &mut collapsed, &mut display, width, list_height);
    if collapsed != saved.brush_picker_collapsed_groups || display != saved.brush_picker_display {
        app.session.prefs.edit(|prefs| {
            prefs.tools.brush_picker_collapsed_groups = collapsed;
            prefs.tools.brush_picker_display = display;
        });
        // In a detached picker, the root's preference writer still needs a frame.
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
    pick
}

struct Library<'a> {
    presets: &'a [BrushPreset],
    recent: &'a [String],
    empty: &'a [String],
}

impl<'a> Library<'a> {
    /// An imported folder can itself be called "My Brushes". Keep its command target
    /// separate from unfiled presets, which normally share that display label.
    fn groups(&self) -> Vec<(&'a str, Vec<&'a BrushPreset>)> {
        let mut slots = std::collections::HashMap::new();
        let mut groups: Vec<(&str, Vec<&BrushPreset>)> = Vec::new();
        for preset in self.presets {
            let key = preset.group.as_str();
            let index = *slots.entry(key).or_insert_with(|| {
                groups.push((key, Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(preset);
        }
        groups.extend(self.empty.iter().map(|name| (name.as_str(), Vec::new())));
        groups
    }
}

fn draw_body(
    ui: &mut egui::Ui,
    b: &mut BrushSettings,
    library: &Library<'_>,
    collapsed: &mut BTreeSet<String>,
    display: &mut BrushPickerDisplay,
    width: f32,
    list_height: f32,
) -> Option<Pick> {
    let t = Tokens::get(ui.ctx());
    let mut pick = None;
    let presets = library.presets;
    ui.set_width(width.max(240.0));
    // Size: value field plus a logarithmic slider (small sizes get most of the travel).
    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Size")).color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let gear = named(icons::button(ui, "settings", 24.0, false, tl!("Brush picker options")), tl!("Brush picker options"));
            egui::Popup::menu(&gear).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                remember_menu(&gear);
                let selected = library
                    .recent
                    .first()
                    .and_then(|n| presets.iter().find(|p| &p.name == n && is_current(&p.brush, b)))
                    .or_else(|| presets.iter().find(|p| is_current(&p.brush, b)));
                widgets::menu_scroll(ui, |ui| menus::settings(ui, display, selected, &mut pick));
            });
            let mut size = b.size;
            if widgets::value_field(ui, &mut size, 1.0..=MAX_BRUSH_SIZE, "px", 72.0).changed() {
                b.size = size.round().clamp(1.0, MAX_BRUSH_SIZE);
            }
        });
    });
    let mut lv = b.size.max(1.0).ln();
    if widgets::slider(ui, &mut lv, 0.0..=MAX_BRUSH_SIZE.ln(), None).changed() {
        b.size = lv.exp().round().clamp(1.0, MAX_BRUSH_SIZE);
    }
    let mut hard = b.hardness * 100.0;
    if widgets::slider_row(ui, "Hardness", &mut hard, 0.0..=100.0, "%", None).changed() {
        b.hardness = (hard / 100.0).clamp(0.0, 1.0);
    }
    ui.add_space(6.0);
    widgets::hairline(ui);
    ui.add_space(6.0);
    let mut view = ui.data(|d| d.get_temp::<View>(view_id())).unwrap_or_default();
    ui.horizontal(|ui| {
        if display.search {
            icons::paint(ui, egui::Rect::from_min_size(ui.cursor().min + vec2(0.0, 3.0), vec2(16.0, 16.0)), "search", 14.0, t.text_faint);
            ui.add_space(20.0);
            ui.add(
                egui::TextEdit::singleline(&mut view.filter)
                    .hint_text(tl!("Search Brushes"))
                    .desired_width((width - 156.0).max(42.0))
                    .id_salt("brush-picker-search"),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if named(icons::button(ui, "grid-2x2", 24.0, !view.list, "Grid view"), "Grid view").clicked() {
                view.list = false;
            }
            if named(icons::button(ui, "align-justify", 24.0, view.list, "List view"), "List view").clicked() {
                view.list = true;
            }
            if named(icons::button(ui, "square-plus", 24.0, false, "Create new brush preset from the current settings"), "New Brush Preset").clicked() {
                pick = Some(Pick::Manage(Action::NewPreset(None)));
            }
            if named(icons::button(ui, "sliders-horizontal", 24.0, false, "Brush Settings…  (F5): every option of this brush"), "Brush Settings…").clicked()
            {
                pick = Some(Pick::OpenSettings);
            }
        });
    });
    ui.add_space(4.0);
    let filter = if display.search { view.filter.trim().to_lowercase() } else { String::new() };
    let recent_height = if display.recent && !library.recent.is_empty() {
        let used = ui.cursor().top();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let capacity = (width / 30.0).floor().max(1.0) as usize;
            for preset in library.recent.iter().filter_map(|n| presets.iter().find(|p| &p.name == n)).take(capacity) {
                let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                let label = format!("{} · {}", tl!("Recent Brushes"), preset.name);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
                ui.painter().rect_filled(rect, t.radius_sm, if resp.hovered() { t.hover } else { t.field });
                paint_tip(ui, ui.painter(), preset, rect.shrink(3.0), t.text);
                preset_interactions(resp.on_hover_text(&preset.name), preset, &mut pick);
            }
        });
        ui.cursor().top() - used
    } else {
        0.0
    };
    egui::ScrollArea::vertical().id_salt("brush-picker-presets").max_height((list_height - recent_height).max(60.0)).auto_shrink([false, false]).show_palette(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let groups = library.groups();
            let named_my_brushes = groups.iter().any(|(key, _)| *key == UNGROUPED);
            for (key, members) in groups {
                let empty_group = members.is_empty();
                let items: Vec<_> = members.into_iter().filter(|p| filter.is_empty() || p.name.to_lowercase().contains(&filter)).collect();
                if items.is_empty() && !(empty_group && filter.is_empty()) {
                    continue;
                }
                let (label, collapse_key) = match (key.is_empty(), named_my_brushes) {
                    (true, true) => (tl!("Ungrouped"), ""),
                    (true, false) => (tl!(UNGROUPED), UNGROUPED),
                    (false, _) => (key, key),
                };
                let mut open = !filter.is_empty() || !collapsed.contains(collapse_key);
                let header = group_header(ui, label, open, items.len());
                header.context_menu(|ui| {
                    remember_menu(&header);
                    widgets::menu_scroll(ui, |ui| menus::group(ui, key, !empty_group, &mut pick));
                });
                if header.clicked() && filter.is_empty() {
                    open = !open;
                    if open {
                        collapsed.remove(collapse_key);
                    } else {
                        collapsed.insert(collapse_key.to_owned());
                    }
                }
                if !open {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    let width = stroke_card_width(ui.available_width());
                    for p in items {
                        let resp = cell(ui, p, is_current(&p.brush, b), view.list, width, display);
                        preset_interactions(resp, p, &mut pick);
                    }
                });
                ui.add_space(3.0);
            }
            if presets.is_empty() && library.empty.is_empty() {
                ui.label(RichText::new(tl!("No brush presets")).color(t.text_faint));
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(view_id(), view));
    pick
}

/// A group's header row: chevron, folder, name, count. Returns true when clicked (toggle).
fn group_header(ui: &mut egui::Ui, label: &str, open: bool, count: usize) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, t.radius_sm, t.hover);
    }
    let x = r.left() + 2.0;
    let chevron = if open { "chevron-down" } else { "chevron-right" };
    icons::paint(ui, egui::Rect::from_min_size(pos2(x, r.center().y - 7.0), vec2(14.0, 14.0)), chevron, 12.0, t.text_dim);
    let folder = if open { "folder-open" } else { "folder" };
    icons::paint(ui, egui::Rect::from_min_size(pos2(x + 16.0, r.center().y - 8.0), vec2(16.0, 16.0)), folder, 14.0, t.icon);
    ui.painter().text(pos2(x + 37.0, r.center().y), egui::Align2::LEFT_CENTER, label, theme::semibold(12.0), t.text);
    ui.painter().text(pos2(r.right() - 6.0, r.center().y), egui::Align2::RIGHT_CENTER, count.to_string(), theme::medium(11.0), t.text_faint);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, label));
    resp
}

fn preset_interactions(resp: egui::Response, preset: &BrushPreset, pick: &mut Option<Pick>) {
    if resp.clicked() {
        *pick = Some(Pick::Preset(preset.name.clone()));
    }
    resp.context_menu(|ui| {
        remember_menu(&resp);
        widgets::menu_scroll(ui, |ui| menus::preset(ui, preset, pick));
    });
}

fn cell(ui: &mut egui::Ui, p: &BrushPreset, current: bool, list: bool, width: f32, display: &BrushPickerDisplay) -> egui::Response {
    if list {
        return preset_card(ui, p, current, width, Sense::click(), display);
    }
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(CELL, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, current, &p.name));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    painter.rect_filled(
        r,
        3.0,
        if current {
            t.accent_soft
        } else if resp.hovered() {
            t.hover
        } else {
            t.field
        },
    );
    if current {
        painter.rect_stroke(r, 3.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    if display.tips {
        let ir = egui::Rect::from_center_size(pos2(r.center().x, r.top() + 15.0), vec2(25.0, 25.0) * crate::brush_sections::thumb_scale(p.brush.size));
        paint_tip(ui, &painter, p, ir, t.text);
    }
    if display.strokes {
        let top = if display.tips { r.top() + 25.0 } else { r.top() + 6.0 };
        let bottom = r.bottom() - if display.names { 14.0 } else { 2.0 };
        paint_stroke(ui, &painter, p, egui::Rect::from_min_max(pos2(r.left() + 2.0, top), pos2(r.right() - 2.0, bottom)), t.text);
    }
    if display.extra_info {
        painter.text(r.min + vec2(2.0, 2.0), egui::Align2::LEFT_TOP, format!("{}", p.brush.size.round() as i64), egui::FontId::proportional(9.0), t.text_dim);
    }
    if display.names {
        paint_name(&painter, r, p, 9.5, t.text);
    }
    resp.on_hover_text(&p.name)
}

fn paint_tip(ui: &egui::Ui, painter: &egui::Painter, p: &BrushPreset, rect: egui::Rect, color: Color32) {
    let b = &p.brush;
    let tip = brush_preview::tip_texture(ui.ctx(), &format!("brushes-tip:{}", p.name), &b.tip, (b.hardness, b.angle, b.roundness), 36, color);
    painter.image(tip.id(), rect, full_uv(), Color32::WHITE);
}

fn paint_stroke(ui: &egui::Ui, painter: &egui::Painter, p: &BrushPreset, rect: egui::Rect, color: Color32) {
    let stroke = brush_preview::stroke_texture(ui.ctx(), &format!("brushes-stroke:{}", p.name), &p.brush, 256, 44, color);
    painter.image(stroke.id(), rect, full_uv(), Color32::WHITE);
}

fn paint_name(painter: &egui::Painter, r: egui::Rect, p: &BrushPreset, size: f32, color: Color32) {
    let mut name = egui::text::LayoutJob::simple_singleline(p.name.clone(), egui::FontId::proportional(size), color);
    name.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 8.0).max(0.0));
    let galley = painter.layout_job(name);
    painter.galley(pos2(r.left() + 4.0, r.bottom() - 3.0 - galley.size().y), galley, color);
}

pub(crate) const STROKE_CARD_HEIGHT: f32 = 62.0;
pub(crate) const STROKE_CARD_GAP: f32 = 3.0;

pub(crate) fn stroke_card_columns(width: f32) -> usize {
    if !width.is_finite() {
        return 1;
    }
    (((width + STROKE_CARD_GAP) / 223.0).floor() as usize).clamp(1, 12)
}

pub(crate) fn stroke_card_width(width: f32) -> f32 {
    let columns = stroke_card_columns(width);
    ((width - STROKE_CARD_GAP * columns.saturating_sub(1) as f32) / columns as f32).max(80.0)
}

/// Shared preset card: the stroke owns the upper region; its name uses one full-width bottom
/// line. Keep the same response for the Brushes panel's selection and drag/drop behavior.
pub(crate) fn stroke_card(ui: &mut egui::Ui, p: &BrushPreset, current: bool, width: f32, sense: Sense) -> egui::Response {
    preset_card(ui, p, current, width, sense, &BrushPickerDisplay::default())
}

fn preset_card(ui: &mut egui::Ui, p: &BrushPreset, current: bool, width: f32, sense: Sense, display: &BrushPickerDisplay) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let has_preview = display.strokes || display.tips;
    let height = match (has_preview, display.names) {
        (true, true) => STROKE_CARD_HEIGHT,
        (true, false) => 44.0,
        _ => 22.0,
    };
    let (r, resp) = ui.allocate_exact_size(vec2(width, height), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, current, &p.name));
    if ui.is_rect_visible(r) {
        let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        painter.rect_filled(
            r,
            t.radius_sm,
            if current {
                t.accent_soft
            } else if resp.hovered() {
                t.hover
            } else {
                t.field
            },
        );
        if current {
            painter.rect_stroke(r, t.radius_sm, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        if display.tips {
            let tip_rect = egui::Rect::from_center_size(r.min + vec2(19.0, 19.0), vec2(26.0, 26.0) * crate::brush_sections::thumb_scale(p.brush.size));
            paint_tip(ui, &painter, p, tip_rect, t.text);
        }
        if display.extra_info {
            let baseline = if has_preview { 40.0 } else { 16.0 };
            painter.text(
                r.min + vec2(5.0, baseline),
                egui::Align2::LEFT_BOTTOM,
                format!("{}", p.brush.size.round() as i64),
                egui::FontId::proportional(9.0),
                t.text_dim,
            );
        }
        if display.strokes {
            let left = if display.tips || display.extra_info { 39.0 } else { 5.0 };
            let rect = egui::Rect::from_min_max(r.min + vec2(left, 3.0), pos2(r.right() - 5.0, r.top() + 42.0));
            paint_stroke(ui, &painter, p, rect, t.text);
        }
        if display.names {
            let mut name_rect = r;
            if !has_preview && display.extra_info {
                name_rect.min.x += 34.0;
            }
            paint_name(&painter, name_rect, p, 11.0, t.text);
        }
    }
    resp.on_hover_text(&p.name)
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::{Arc, Mutex};

    fn picker_on(store: &Arc<Mutex<Option<String>>>) -> Harness<'static, PhotocraftApp> {
        let (reader, writer) = (store.clone(), store.clone());
        let services = crate::Services {
            load_prefs: Some(Box::new(move || reader.lock().unwrap().clone())),
            save_prefs: Some(Box::new(move |text| {
                *writer.lock().unwrap() = Some(text.to_owned());
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.ui.tool = crate::state::Tool::Brush;
        app.session.tools.presets = [("QA Collection A", "QA Tip A"), ("QA Collection B", "QA Tip B"), ("QA Collection C", "QA Tip C")]
            .into_iter()
            .map(|(group, name)| BrushPreset { name: name.into(), group: group.into(), brush: BrushSettings::default(), builtin: false })
            .collect();
        let h = Harness::builder().with_size(vec2(1000., 700.)).build_ui_state(
            |ui, app| {
                if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("semibold".into()))) {
                    crate::paint_mouse::show_picker(app, ui.ctx());
                }
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
        h
    }

    fn open(h: &mut Harness<'static, PhotocraftApp>) {
        crate::paint_mouse::pointer_secondary(h.state_mut(), true, egui::Modifiers::NONE, [30.0, 30.0]);
        h.run_steps(4);
    }

    #[test]
    fn right_click_picker_folders_restore_on_reopen_and_restart() {
        let store = Arc::new(Mutex::new(Some(r#"{"tools":{"brushPickerSize":[450,550]}}"#.to_owned())));
        let mut h = picker_on(&store);
        open(&mut h);
        for name in ["QA Tip A", "QA Tip B", "QA Tip C"] {
            assert!(h.query_by_label(name).is_some(), "legacy preferences default to open for {name}");
        }

        h.get_by_label("QA Collection A").click();
        h.run_steps(3);
        h.get_by_label("QA Collection C").click();
        h.run_steps(3);
        let check = |h: &Harness<'static, PhotocraftApp>| {
            assert!(h.query_by_label("QA Tip A").is_none());
            assert!(h.query_by_label("QA Tip B").is_some());
            assert!(h.query_by_label("QA Tip C").is_none());
        };
        check(&h);

        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.state().ui.brush_picker.is_none());
        open(&mut h);
        check(&h);
        assert_eq!(crate::prefs_ui::persist(h.state_mut(), f64::MAX), None);
        let json: serde_json::Value = serde_json::from_str(store.lock().unwrap().as_deref().unwrap()).unwrap();
        assert_eq!(json["tools"]["brushPickerCollapsedGroups"], json!(["QA Collection A", "QA Collection C"]));
        assert_eq!(json["tools"]["brushPickerSize"][0].as_f64(), Some(450.0));
        assert_eq!(json["tools"]["brushPickerSize"][1].as_f64(), Some(550.0));

        let mut restored = picker_on(&store);
        open(&mut restored);
        check(&restored);
        restored.get_by_label("QA Collection A").click();
        restored.run_steps(3);
        assert!(restored.query_by_label("QA Tip A").is_some());
        assert_eq!(crate::prefs_ui::persist(restored.state_mut(), f64::MAX), None);
        let mut reopened = picker_on(&store);
        open(&mut reopened);
        assert!(reopened.query_by_label("QA Tip A").is_some());
        assert!(reopened.query_by_label("QA Tip B").is_some());
        assert!(reopened.query_by_label("QA Tip C").is_none());
    }

    #[test]
    fn picker_options_change_the_live_view_and_restore_after_restart() {
        let store = Arc::new(Mutex::new(None));
        let mut h = picker_on(&store);
        open(&mut h);
        h.get_by_label("QA Tip B").click();
        h.run_steps(3);
        assert_eq!(h.state().session.prefs().tools.brush_picker_recent, ["QA Tip B"]);
        assert!(h.query_by_label("Recent Brushes · QA Tip B").is_some());
        h.get_by_label("Brush picker options").click();
        h.run_steps(4);
        h.get_by_label("Show Recent Brushes").click();
        h.run_steps(3);
        assert!(!h.state().session.prefs().tools.brush_picker_display.recent);
        assert!(h.query_by_label("Recent Brushes · QA Tip B").is_none());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.state().ui.brush_picker.is_some(), "Esc dismisses the menu first");
        assert_eq!(crate::prefs_ui::persist(h.state_mut(), f64::MAX), None);
        let mut restored = picker_on(&store);
        open(&mut restored);
        assert_eq!(restored.state().session.prefs().tools.brush_picker_recent, ["QA Tip B"]);
        assert!(restored.query_by_label("Recent Brushes · QA Tip B").is_none());
        assert!(restored.query_by_label("QA Tip B").is_some());
    }

    #[test]
    fn context_menus_distinguish_brushes_from_folders_and_do_not_select_on_right_click() {
        let store = Arc::new(Mutex::new(None));
        let mut h = picker_on(&store);
        open(&mut h);
        h.get_by_label("QA Collection B").click_secondary();
        h.run_steps(3);
        assert!(h.query_by_label("Rename Group…").is_some());
        assert!(h.query_by_label("Rename Brush…").is_none());
        assert!(h.query_by_label("Export Selected Brushes…").is_some());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        h.get_by_label("QA Tip A").click_secondary();
        h.run_steps(3);
        assert!(h.query_by_label("Rename Brush…").is_some());
        assert!(h.query_by_label("Rename Group…").is_none());
        assert!(h.state().session.prefs().tools.brush_picker_recent.is_empty());
    }

    #[test]
    fn smallest_desktop_picker_can_scroll_to_the_last_gear_command() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.ui.tool = crate::state::Tool::Brush;
        let mut h = Harness::builder().with_size(vec2(260.0, 280.0)).build_ui_state(
            |ui, state: &mut (PhotocraftApp, Option<Pick>)| {
                if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("semibold".into()))) {
                    return;
                }
                let (app, picked) = state;
                let mut brush = app.session.tools.brush.clone();
                if let Some(pick) = body_sized(app, ui, &mut brush, 240.0, 100.0) {
                    *picked = Some(pick);
                }
            },
            (app, None),
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
        h.run_steps(4);
        h.get_by_label("Brush picker options").click();
        h.run_steps(4);
        let anchor = h.get_by_label("New Brush Preset…").rect().center();
        h.event(egui::Event::PointerMoved(anchor));
        for _ in 0..12 {
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -100.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(4);
        }
        let last = h.get_by_label("Legacy Brushes…");
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(260.0, 280.0)).contains(last.rect().center()), "last item is within the picker client area");
        last.click();
        h.run_steps(3);
        assert_eq!(h.state().1, Some(Pick::Manage(Action::ImportLegacy)));
    }

    #[test]
    fn picker_switches_between_tip_grid_and_stroke_list() {
        let session = photocraft_engine::Session::new();
        let presets = session.tools.presets.clone();
        let mut h = Harness::builder().with_size(vec2(800., 700.)).build_ui_state(
            move |ui, brush: &mut BrushSettings| {
                if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("semibold".into()))) {
                    return;
                }
                draw_body(
                    ui,
                    brush,
                    &Library { presets: &presets, recent: &[], empty: &[] },
                    &mut BTreeSet::new(),
                    &mut BrushPickerDisplay::default(),
                    750.,
                    550.,
                );
            },
            session.tools.brush.clone(),
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
        h.run_steps(3);
        assert!(h.ctx.data(|d| d.get_temp::<View>(view_id())).unwrap().list);
        h.get_by_label("Grid view").click();
        h.run_steps(3);
        assert!(!h.ctx.data(|d| d.get_temp::<View>(view_id())).unwrap().list);
        h.get_by_label("List view").click();
        h.run_steps(3);
        assert!(h.ctx.data(|d| d.get_temp::<View>(view_id())).unwrap().list);
    }

    #[test]
    fn stroke_cards_use_available_width_without_a_name_sidebar() {
        for (width, columns) in [(300.0, 1), (600.0, 2), (940.0, 4)] {
            let presets: Vec<_> = (0..8)
                .map(|i| BrushPreset {
                    name: format!("A very long brush preset name with texture {i}"),
                    brush: Default::default(),
                    builtin: false,
                    group: "Example".into(),
                })
                .collect();
            let names: Vec<_> = presets.iter().map(|p| p.name.clone()).collect();
            let mut h = Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui_state(
                move |ui, brush: &mut BrushSettings| {
                    if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("semibold".into()))) {
                        draw_body(
                            ui,
                            brush,
                            &Library { presets: &presets, recent: &[], empty: &[] },
                            &mut BTreeSet::new(),
                            &mut BrushPickerDisplay::default(),
                            width,
                            600.0,
                        );
                    }
                },
                BrushSettings::default(),
            );
            PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
            h.run_steps(3);
            let rects: Vec<_> = names.iter().take(columns + 1).map(|name| h.get_by_label(name).rect()).collect();
            for r in &rects[..columns] {
                assert!((r.top() - rects[0].top()).abs() < 1.0, "{width}: expected {columns} columns, got {rects:?}");
                assert!((r.height() - STROKE_CARD_HEIGHT).abs() < 1.0);
            }
            assert!(rects[columns].top() > rects[0].bottom(), "next card wraps to a new row");
            assert!(rects[columns - 1].right() - rects[0].left() <= width + 1.0);
        }
    }
}
