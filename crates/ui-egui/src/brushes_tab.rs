//! Window › Brushes: the brush presets in collapsible groups, as a list (tip, size, stroke
//! preview, name) or a grid of tips, with a size slider and a search field.
//!
//! Presets and groups are organised like Photoshop's panel: drag a preset within its group or
//! into another group (onto a preset, or onto a group's header to append), drag a group's header
//! to reorder groups, and right-click for Rename and Delete. Every change is a `brush.presets.*`
//! command, so it is journaled, drivable, and persisted by the preset store.

use crate::theme::palette::ScrollAreaPaletteExt;
use egui::{Color32, RichText, Sense, Stroke, pos2, vec2};
use photocraft_engine::paint::{BrushPreset, MAX_BRUSH_SIZE};
use serde_json::json;

use crate::brush_library_actions::Action as LibraryAction;
use crate::brush_panel::{BrushesView, Renaming, UNGROUPED, commit_gesture, full_uv, is_current, run_or_status};
use crate::brush_picker::Pick;
use crate::brush_preview;
use crate::theme::{self, Tokens};
use crate::{PhotocraftApp, icons, widgets};

/// What a drag in the Brushes tab carries.
#[derive(Clone, Debug, PartialEq)]
pub enum BrushDrag {
    Preset(String),
    Group(String),
}

/// What the tab does after drawing (the presets are borrowed while it draws).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Select(String),
    ToggleGroup(String),
    Move { name: String, group: String, index: Option<usize> },
    MoveGroup { group: String, before: Option<String> },
    Rename(Renaming),
    Delete(String),
    DeleteGroup(String),
}

/// Group by the stored key; the localized display name is not an identifier.
pub(crate) fn group_members<'a>(presets: &'a [BrushPreset], empty: &'a [String]) -> Vec<(&'a str, Vec<usize>)> {
    let mut slots = std::collections::HashMap::new();
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, preset) in presets.iter().enumerate() {
        let key = preset.group.as_str();
        let index = *slots.entry(key).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(i);
    }
    groups.extend(empty.iter().map(|g| (g.as_str(), Vec::new())));
    groups
}

pub(crate) fn group_labels(key: &str, named_my_brushes: bool) -> (&str, &str) {
    match (key.is_empty(), named_my_brushes) {
        (true, true) => (tl!("Ungrouped"), ""),
        (true, false) => (tl!(UNGROUPED), UNGROUPED),
        (false, _) => (key, key),
    }
}

#[derive(Default)]
struct PanelResponse {
    actions: Vec<Action>,
    menu: Option<Pick>,
}

/// The group key (`BrushPreset::group`) behind a panel label: ungrouped presets show as
/// [`UNGROUPED`].
pub fn group_key(presets: &[BrushPreset], label: &str) -> String {
    if label == UNGROUPED && !presets.iter().any(|p| p.group == UNGROUPED) { String::new() } else { label.to_string() }
}

/// Where a preset dropped onto `target` lands: (group, index in that group after the dragged
/// preset is taken out). `after` = dropped on the target's lower (list) or right (grid) half.
pub fn drop_target(presets: &[BrushPreset], dragged: &str, target: &str, after: bool) -> Option<(String, usize)> {
    let t = presets.iter().find(|p| p.name == target)?;
    let members: Vec<&str> = presets.iter().filter(|p| p.group == t.group).map(|p| p.name.as_str()).collect();
    let tp = members.iter().position(|n| *n == target)?;
    let mut idx = tp + usize::from(after);
    if let Some(dp) = members.iter().position(|n| *n == dragged)
        && dp < idx
    {
        idx -= 1;
    }
    Some((t.group.clone(), idx))
}

/// Turn the tab's actions into commands.
pub fn apply(app: &mut PhotocraftApp, acts: Vec<Action>) {
    for a in acts {
        match a {
            Action::Select(name) => run_or_status(app, "tools.setBrush", json!({ "preset": name, "summary": true })),
            Action::ToggleGroup(g) => {
                let c = &mut app.ui.brushes_panel.collapsed;
                match c.iter().position(|x| *x == g) {
                    Some(i) => drop(c.remove(i)),
                    None => c.push(g),
                }
            }
            Action::Move { name, group, index } => {
                let mut p = json!({ "name": name, "group": group });
                if let Some(i) = index {
                    p["index"] = json!(i);
                }
                run_or_status(app, "brush.presets.move", p);
            }
            Action::MoveGroup { group, before } => run_or_status(app, "brush.presets.moveGroup", json!({ "group": group, "before": before })),
            Action::Rename(r) => {
                let text = r.text.trim().to_string();
                if !text.is_empty() && text != r.name {
                    if r.group {
                        run_or_status(app, "brush.presets.renameGroup", json!({ "group": r.name, "newName": text }));
                    } else {
                        run_or_status(app, "brush.presets.rename", json!({ "name": r.name, "newName": text }));
                    }
                }
                app.ui.brushes_panel.renaming = None;
            }
            Action::Delete(name) => run_or_status(app, "brush.presets.delete", json!({ "name": name })),
            Action::DeleteGroup(g) => run_or_status(app, "brush.presets.deleteGroup", json!({ "group": g })),
        }
    }
}

/// Is the pointer on the second half of `r` (lower in a list, right in a grid)?
fn second_half(ui: &egui::Ui, r: egui::Rect, grid: bool) -> bool {
    ui.ctx().pointer_interact_pos().is_some_and(|p| if grid { p.x > r.center().x } else { p.y > r.center().y })
}

/// Drag, drop and context menu of one preset cell or row.
fn preset_interactions(ui: &egui::Ui, resp: &egui::Response, r: egui::Rect, p: &BrushPreset, presets: &[BrushPreset], grid: bool, out: &mut PanelResponse) {
    let t = Tokens::get(ui.ctx());
    resp.dnd_set_drag_payload(BrushDrag::Preset(p.name.clone()));
    if let Some(d) = resp.dnd_hover_payload::<BrushDrag>()
        && matches!(&*d, BrushDrag::Preset(n) if *n != p.name)
    {
        widgets::drop_line(ui, r, second_half(ui, r, grid), grid, &t);
    }
    if let Some(d) = resp.dnd_release_payload::<BrushDrag>()
        && let BrushDrag::Preset(n) = &*d
        && *n != p.name
        && let Some((group, index)) = drop_target(presets, n, &p.name, second_half(ui, r, grid))
    {
        out.actions.push(Action::Move { name: n.clone(), group, index: Some(index) });
    }
    if resp.clicked() {
        out.actions.push(Action::Select(p.name.clone()));
    }
    resp.context_menu(|ui| widgets::menu_scroll(ui, |ui| crate::brush_picker::menus::preset(ui, p, &mut out.menu)));
}

fn list_row(ui: &mut egui::Ui, p: &BrushPreset, current: bool, presets: &[BrushPreset], out: &mut PanelResponse) {
    let resp = crate::brush_picker::stroke_card(ui, p, current, ui.available_width(), Sense::click_and_drag());
    preset_interactions(ui, &resp, resp.rect, p, presets, true, out);
}

fn grid_cell(ui: &mut egui::Ui, p: &BrushPreset, current: bool, presets: &[BrushPreset], out: &mut PanelResponse) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(52.0, 58.0), Sense::click_and_drag());
    if !ui.is_rect_visible(r) {
        return;
    }
    if current {
        ui.painter().rect_filled(r, 3.0, t.accent_soft);
        ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hover);
    }
    let pb = &p.brush;
    let tip = brush_preview::tip_texture(ui.ctx(), &format!("brushes-tip:{}", p.name), &pb.tip, (pb.hardness, pb.angle, pb.roundness), 36, t.text);
    let ir = egui::Rect::from_center_size(pos2(r.center().x, r.top() + 23.0), vec2(38.0, 38.0) * crate::brush_sections::thumb_scale(pb.size));
    ui.painter().image(tip.id(), ir, full_uv(), Color32::WHITE);
    ui.painter().text(
        pos2(r.center().x, r.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        format!("{}", pb.size.round() as i64),
        egui::FontId::proportional(9.5),
        t.text_dim,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, current, &p.name));
    let resp = resp.on_hover_text(&p.name);
    preset_interactions(ui, &resp, r, p, presets, true, out);
}

/// A group's header: chevron, folder, name, count. Click toggles; drag reorders groups; a
/// preset dropped here moves to the end of the group.
fn group_header(ui: &mut egui::Ui, label: &str, key: &str, open: bool, count: usize, collapse_key: &str, out: &mut PanelResponse) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click_and_drag());
    if resp.hovered() {
        ui.painter().rect_filled(r, t.radius_sm, t.hover);
    }
    let x = r.left() + 4.0;
    icons::paint(
        ui,
        egui::Rect::from_min_size(pos2(x, r.center().y - 7.0), vec2(14.0, 14.0)),
        if open { "chevron-down" } else { "chevron-right" },
        12.0,
        t.text_dim,
    );
    icons::paint(
        ui,
        egui::Rect::from_min_size(pos2(x + 18.0, r.center().y - 8.0), vec2(16.0, 16.0)),
        if open { "folder-open" } else { "folder" },
        14.0,
        t.icon,
    );
    ui.painter().text(pos2(x + 40.0, r.center().y), egui::Align2::LEFT_CENTER, label, theme::semibold(12.0), t.text);
    ui.painter().text(pos2(r.right() - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, count.to_string(), theme::medium(11.0), t.text_faint);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, label));
    resp.dnd_set_drag_payload(BrushDrag::Group(key.to_string()));
    if let Some(d) = resp.dnd_hover_payload::<BrushDrag>() {
        match &*d {
            BrushDrag::Group(g) if g != key => widgets::drop_line(ui, r, false, false, &t),
            BrushDrag::Preset(_) => {
                ui.painter().rect_stroke(r, t.radius_sm, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            }
            _ => {}
        }
    }
    if let Some(d) = resp.dnd_release_payload::<BrushDrag>() {
        match &*d {
            BrushDrag::Group(g) if g != key => out.actions.push(Action::MoveGroup { group: g.clone(), before: Some(key.to_string()) }),
            BrushDrag::Preset(n) => out.actions.push(Action::Move { name: n.clone(), group: key.to_string(), index: None }),
            _ => {}
        }
    }
    if resp.clicked() {
        out.actions.push(Action::ToggleGroup(collapse_key.to_string()));
    }
    resp.context_menu(|ui| widgets::menu_scroll(ui, |ui| crate::brush_picker::menus::group(ui, key, count > 0, &mut out.menu)));
}

/// The rename bar shown while a preset or group is being renamed. Enter or OK renames, Escape or
/// Cancel stops.
fn rename_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    let Some(r) = app.ui.brushes_panel.renaming.as_mut() else { return };
    let t = Tokens::get(ui.ctx());
    let mut cancel = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(if r.group { tl!("Group name") } else { tl!("Brush name") }).color(t.text_dim));
        let resp = ui.add(egui::TextEdit::singleline(&mut r.text).desired_width((ui.available_width() - 140.0).max(80.0)).id_salt("brush-rename"));
        if !resp.has_focus() && !resp.lost_focus() {
            resp.request_focus();
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let clicked = widgets::dialog_buttons(
            ui,
            &[
                widgets::DialogButton::new(widgets::ButtonRole::Default, tl!("OK"), 52.0),
                widgets::DialogButton::new(widgets::ButtonRole::Cancel, tl!("Cancel"), 60.0),
            ],
        );
        if clicked == Some(widgets::ButtonRole::Default) || enter {
            acts.push(Action::Rename(r.clone()));
        }
        if clicked == Some(widgets::ButtonRole::Cancel) || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
    });
    if cancel {
        app.ui.brushes_panel.renaming = None;
    }
    ui.add_space(4.0);
}

/// The Brushes tab.
pub(crate) fn list_columns(width: f32) -> usize {
    crate::brush_picker::stroke_card_columns(width)
}

#[derive(Clone)]
struct CurrentPresets {
    brush: photocraft_engine::BrushSettings,
    revision: u64,
    matches: Vec<bool>,
}
fn current_presets(app: &PhotocraftApp, ctx: &egui::Context) -> Vec<bool> {
    let id = egui::Id::new("current-brush-presets");
    let brush = &app.session.tools.brush;
    let revision = app.session.tools.presets_rev;
    let cached = ctx.data(|d| d.get_temp::<CurrentPresets>(id));
    if let Some(cache) = cached
        && cache.revision == revision
        && cache.matches.len() == app.session.tools.presets.len()
        && cache.brush == *brush
    {
        return cache.matches;
    }
    let matches: Vec<bool> = app.session.tools.presets.iter().map(|p| is_current(&p.brush, brush)).collect();
    ctx.data_mut(|d| d.insert_temp(id, CurrentPresets { brush: brush.clone(), revision, matches: matches.clone() }));
    matches
}

pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    // Size of the current brush (Photoshop's Brushes panel slider).
    let before = app.session.tools.brush.clone();
    let mut b = before.clone();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Size")).color(t.text_dim));
        let mut lv = b.size.max(1.0).ln();
        ui.add_sized(vec2((ui.available_width() - 90.0).max(40.0), 18.0), |ui: &mut egui::Ui| {
            let r = widgets::slider(ui, &mut lv, 0.0..=MAX_BRUSH_SIZE.ln(), None);
            if r.changed() {
                b.size = lv.exp().round().clamp(1.0, MAX_BRUSH_SIZE);
            }
            r
        });
        let mut s = b.size;
        if widgets::value_field(ui, &mut s, 1.0..=MAX_BRUSH_SIZE, "px", 74.0).changed() {
            b.size = s.round().clamp(1.0, MAX_BRUSH_SIZE);
        }
    });
    commit_gesture(app, ui.ctx(), &before, &b);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        icons::paint(ui, egui::Rect::from_min_size(ui.cursor().min + vec2(0.0, 3.0), vec2(16.0, 16.0)), "search", 14.0, t.text_faint);
        ui.add_space(20.0);
        ui.add(
            egui::TextEdit::singleline(&mut app.ui.brushes_panel.filter)
                .hint_text(tl!("Search Brushes"))
                .desired_width((ui.available_width() - 64.0).max(60.0)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let view = &mut app.ui.brushes_panel.view;
            if icons::button(ui, "grid-2x2", 24.0, *view == BrushesView::Grid, "Grid view").clicked() {
                *view = BrushesView::Grid;
            }
            if icons::button(ui, "align-justify", 24.0, *view == BrushesView::List, "List view").clicked() {
                *view = BrushesView::List;
            }
        });
    });
    ui.add_space(6.0);
    let mut out = PanelResponse::default();
    rename_bar(app, ui, &mut out.actions);
    let filter = app.ui.brushes_panel.filter.trim().to_lowercase();
    let grid = app.ui.brushes_panel.view == BrushesView::Grid;
    let presets = &app.session.tools.presets;
    let empty = crate::brush_library_actions::empty_groups(app);
    let groups = group_members(presets, &empty);
    let named_my_brushes = groups.iter().any(|(key, _)| *key == UNGROUPED);
    let current = current_presets(app, ui.ctx());
    let collapsed = &app.ui.brushes_panel.collapsed;
    // Include the footer buttons, separator and layout spacing so the list
    // cannot make its resizable parent grow on each frame.
    let list_height = (ui.available_height() - 52.0).max(40.0);
    egui::ScrollArea::vertical().id_salt("brush-presets").max_height(list_height).auto_shrink([false, false]).show_palette(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for (key, items) in groups {
            let items: Vec<usize> =
                items.into_iter().filter(|i| filter.is_empty() || presets.get(*i).is_some_and(|p| p.name.to_lowercase().contains(&filter))).collect();
            if items.is_empty() && !filter.is_empty() {
                continue;
            }
            let (label, collapse_key) = group_labels(key, named_my_brushes);
            let open = !filter.is_empty() || !collapsed.iter().any(|g| g == collapse_key);
            group_header(ui, label, key, open, items.len(), collapse_key, &mut out);
            if !open {
                continue;
            }
            if grid {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    ui.add_space(20.0);
                    for i in items {
                        if let Some(p) = presets.get(i) {
                            grid_cell(ui, p, current.get(i).copied().unwrap_or(false), presets, &mut out);
                        }
                    }
                });
            } else {
                let columns = list_columns(ui.available_width());
                let width = crate::brush_picker::stroke_card_width(ui.available_width());
                for row in items.chunks(columns) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = crate::brush_picker::STROKE_CARD_GAP;
                        for i in row {
                            if let Some(p) = presets.get(*i) {
                                ui.allocate_ui(vec2(width, crate::brush_picker::STROKE_CARD_HEIGHT), |ui| {
                                    list_row(ui, p, current.get(*i).copied().unwrap_or(false), presets, &mut out);
                                });
                            }
                        }
                    });
                }
            }
            ui.add_space(2.0);
        }
    });
    // The dragged preset or group follows the pointer.
    if let Some(d) = egui::DragAndDrop::payload::<BrushDrag>(ui.ctx())
        && let Some(p) = ui.ctx().pointer_interact_pos()
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let name = match &*d {
            BrushDrag::Preset(n) => n.clone(),
            BrushDrag::Group(g) => {
                if g.is_empty() {
                    UNGROUPED.to_string()
                } else {
                    g.clone()
                }
            }
        };
        egui::Area::new(egui::Id::new("brush-drag-label")).order(egui::Order::Tooltip).fixed_pos(p + vec2(12.0, 8.0)).interactable(false).show(
            ui.ctx(),
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(name));
            },
        );
    }
    apply(app, out.actions);
    match out.menu {
        Some(Pick::Manage(LibraryAction::RenamePreset(name))) => {
            app.ui.brushes_panel.renaming = Some(Renaming { group: false, text: name.clone(), name });
        }
        Some(Pick::Manage(LibraryAction::RenameGroup(name))) => {
            app.ui.brushes_panel.renaming = Some(Renaming { group: true, text: name.clone(), name });
        }
        action => crate::brush_picker::apply(app, ui.ctx(), action),
    }
    ui.add_space(4.0);
    widgets::hairline(ui);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} presets", app.session.tools.presets.len())).color(t.text_faint));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let matches = current_presets(app, ui.ctx());
            let current = app.session.tools.presets.iter().zip(matches).find(|(_, matched)| *matched).map(|(p, _)| p.name.clone());
            if ui.add_enabled_ui(current.is_some(), |ui| icons::button(ui, "trash", 24.0, false, "Delete brush")).inner.clicked()
                && let Some(name) = current
            {
                run_or_status(app, "brush.presets.delete", json!({ "name": name }));
            }
            if icons::button(ui, "square-plus", 24.0, false, "Create new brush from the current settings").clicked() {
                let brush = app.session.tools.brush.clone();
                crate::brush_panel::open_new_preset(app, &brush);
            }
            if icons::button(ui, "folder-open", 24.0, false, "Import Brushes… (.abr)").clicked() {
                app.open_dialog_file();
            }
            if icons::button(ui, "settings", 24.0, false, "批量管理笔刷与工具预设").clicked() {
                app.ui.presets_ui.manager = true;
                app.ui.presets_ui.manager_tools = false;
                app.ui.presets_ui.manager_selected.clear();
                app.ui.presets_ui.manager_category.clear();
                app.ui.presets_ui.manager_anchor = None;
            }
        });
    });
    // Forget previews of presets that no longer exist.
    let names: std::collections::HashSet<&str> = app.session.tools.presets.iter().map(|p| p.name.as_str()).collect();
    brush_preview::with_cache(ui.ctx(), |c| {
        c.retain(|slot| slot.split_once(':').is_none_or(|(_, n)| names.contains(n)));
    });
}
