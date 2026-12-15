//! Custom widgets for the Photocraft look: cards with pill tabs, thin sliders with round knobs,
//! monospace value fields with dimmed units, toggle switches, primary/secondary buttons.

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::theme::palette::ScrollAreaPaletteExt;
use crate::theme::{self, Tokens};
use photocraft_engine::prefs::palette::ColorSlot;

/// An accent insertion line on one edge of `r` while a drag hovers it (vertical: on its left or,
/// `after`, right edge; else on its top or bottom).
pub fn drop_line(ui: &Ui, r: Rect, after: bool, vertical: bool, t: &Tokens) {
    let s = Stroke::new(2.0, t.accent);
    if vertical {
        let x = if after { r.right() } else { r.left() };
        ui.painter().line_segment([pos2(x, r.top() + 2.0), pos2(x, r.bottom() - 2.0)], s);
    } else {
        let y = if after { r.bottom() } else { r.top() };
        ui.painter().line_segment([pos2(r.left() + 4.0, y), pos2(r.right() - 4.0, y)], s);
    }
}

/// Draw a bevelled box (Classic theme) or a flat rounded box.
pub fn surface(ui: &Ui, rect: Rect, fill: Color32, raised: bool) {
    let t = Tokens::get(ui.ctx());
    let p = ui.painter();
    p.rect_filled(rect, t.radius_sm, fill);
    if t.bevel {
        let (hi, lo) = if raised { (Color32::WHITE, Color32::from_gray(64)) } else { (Color32::from_gray(64), Color32::WHITE) };
        p.line_segment([rect.left_bottom(), rect.left_top()], Stroke::new(1.0, hi));
        p.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, hi));
        p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, lo));
        p.line_segment([rect.right_bottom(), rect.left_bottom()], Stroke::new(1.0, lo));
    }
}

/// A dock card: rounded container with a header of pill tabs and optional trailing actions.
/// Returns the index of the selected tab.
pub fn card(ui: &mut Ui, id: &str, tabs: &[&str], selected: &mut usize, body: impl FnOnce(&mut Ui, usize)) {
    let _ = card_ex(ui, id, tabs, selected, false, body);
}

/// What happened on a card's tab strip this frame (see [`card_ex`]).
pub struct CardResponse {
    /// The tab strip background: drag to move the group, double-click to collapse it.
    pub strip: Response,
    /// The panel menu button (hamburger in Pro, ellipsis in Studio).
    pub menu: Response,
    /// A tab was double-clicked (Photoshop collapses the group).
    pub tab_double_clicked: bool,
    /// Rects of the tabs on the strip, `(tab index, rect)`; tabs that don't fit are in the
    /// chevron menu instead (#151).
    pub tabs: Vec<(usize, Rect)>,
    /// The » overflow button, when some tabs didn't fit.
    pub chevron: Option<Rect>,
}

/// [`card`] that can be collapsed to its tab strip and reports strip and menu interactions.
pub fn card_ex(ui: &mut Ui, id: &str, tabs: &[&str], selected: &mut usize, collapsed: bool, body: impl FnOnce(&mut Ui, usize)) -> CardResponse {
    card_ex_with_compact_body(ui, id, tabs, selected, collapsed, false, body)
}

/// A card whose content can start close to its tabs. Only compact editors opt in; ordinary
/// panel spacing and the tab strip's hit targets stay unchanged.
pub fn card_ex_with_compact_body(
    ui: &mut Ui,
    id: &str,
    tabs: &[&str],
    selected: &mut usize,
    collapsed: bool,
    compact_body: bool,
    body: impl FnOnce(&mut Ui, usize),
) -> CardResponse {
    let t = Tokens::get(ui.ctx());
    if t.pro {
        return pro_panel(ui, id, tabs, selected, collapsed, compact_body, body);
    }
    let studio = t.kind.is_studio();
    let mut margin = egui::Margin { left: 8, right: 8, top: 6, bottom: if collapsed { 6 } else { 10 } };
    let border = Stroke::new(1.0, t.card_border);
    let mut corners = CornerRadius::same(t.radius as u8);
    if studio {
        // Keep the card concentric with its top tabs: inner radius + inset + border.
        margin.top = margin.left;
        margin.bottom -= 2;
        let top_radius = (t.radius_sm + f32::from(margin.left) + border.width) as u8;
        corners = CornerRadius { nw: top_radius, ne: top_radius, ..corners };
    }
    let frame = egui::Frame::NONE.fill(t.card).stroke(border).corner_radius(corners).inner_margin(margin);
    let out = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Registered before the tabs so they keep their clicks; drags fall through to it.
            let strip_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 22.0));
            let strip = ui.interact(strip_rect, ui.id().with((id, "strip")), Sense::click_and_drag());
            // Pill tabs left of the menu button; they elide or overflow into a chevron (#151).
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            if let Some(fill) = theme::palette::override_color(ui.ctx(), ColorSlot::PanelTitle) {
                let header = Rect::from_min_max(row.min - vec2(7.0, f32::from(margin.top) - 1.0), row.max + vec2(7.0, 1.0));
                let radius = corners.nw.saturating_sub(1);
                ui.painter().rect_filled(header, CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 }, fill);
            }
            let tip = crate::i18n::fmt(tl!("{name} options"), &[("name", tl!(tabs.get(*selected).copied().unwrap_or(id)))]);
            let menu_rect = Rect::from_min_max(pos2(row.right() - 22.0, row.top() + 1.0), pos2(row.right(), row.bottom() - 1.0));
            let menu = crate::icons::button(&mut ui.new_child(egui::UiBuilder::new().max_rect(menu_rect)), "ellipsis", 22.0, false, &tip);
            let area = Rect::from_min_max(row.min, pos2((menu_rect.left() - 4.0).max(row.left()), row.bottom()));
            let tabs_out = crate::tab_strip::pill_tabs(ui, ui.id().with((id, "tabs")), area, tabs, selected);
            if !collapsed {
                ui.add_space(if compact_body { 2.0 } else { 6.0 });
                panel_tab_body(ui, id, *selected, body);
            }
            CardResponse { strip, menu, tab_double_clicked: tabs_out.double_clicked, tabs: tabs_out.tabs, chevron: tabs_out.chevron }
        })
        .inner;
    ui.add_space(6.0);
    out
}

/// Photoshop-grammar panel group: dark tab strip with flat tabs, flat body, hamburger menu.
fn pro_panel(
    ui: &mut Ui,
    id: &str,
    tabs: &[&str],
    selected: &mut usize,
    collapsed: bool,
    compact_body: bool,
    body: impl FnOnce(&mut Ui, usize),
) -> CardResponse {
    let t = Tokens::get(ui.ctx());
    let width = ui.available_width();
    // Tab strip. Its background senses drags (move the group) and double-clicks (collapse);
    // the tabs, registered after it, keep their clicks.
    let (strip, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    let strip_resp = ui.interact(strip, ui.id().with((id, "strip")), Sense::click_and_drag());
    let rounding = if collapsed { CornerRadius::same(3) } else { CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 } };
    ui.painter().rect_filled(strip, rounding, theme::palette::override_color(ui.ctx(), ColorSlot::PanelTitle).unwrap_or(t.tab_strip));
    // Panel menu (hamburger); the tabs stay left of it, eliding or overflowing (#151).
    let menu = Rect::from_center_size(pos2(strip.right() - 14.0, strip.center().y), vec2(20.0, 18.0));
    let tabs_out = crate::tab_strip::pro_tabs(ui, ui.id().with((id, "tabs")), strip, menu.left(), tabs, selected, collapsed);
    let mresp = ui.interact(menu, ui.id().with((id, "menu")), Sense::click());
    let c = if mresp.hovered() { t.text } else { t.text_faint };
    for k in 0..3 {
        let y = menu.center().y - 3.5 + k as f32 * 3.5;
        ui.painter().line_segment([pos2(menu.center().x - 5.0, y), pos2(menu.center().x + 5.0, y)], Stroke::new(1.0, c));
    }
    // Body.
    if !collapsed {
        egui::Frame::NONE
            .fill(t.card)
            .corner_radius(CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 })
            .inner_margin(egui::Margin { left: 8, right: 8, top: if compact_body { 2 } else { 8 }, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(width - 16.0);
                panel_tab_body(ui, id, *selected, body);
            });
    }
    ui.add_space(2.0);
    CardResponse { strip: strip_resp, menu: mresp, tab_double_clicked: tabs_out.double_clicked, tabs: tabs_out.tabs, chevron: tabs_out.chevron }
}

fn panel_tab_body(ui: &mut Ui, panel: &str, tab: usize, body: impl FnOnce(&mut Ui, usize)) {
    const DURATION: f64 = 0.14;
    let now = ui.input(|input| input.time);
    let key = ui.id().with(("panel-tab-motion", panel));
    let started = ui.ctx().data_mut(|data| {
        let saved = data.get_temp_mut_or::<(usize, f64)>(key, (tab, now - DURATION));
        if saved.0 != tab {
            *saved = (tab, now);
        }
        saved.1
    });
    let progress = ((now - started) / DURATION).clamp(0.0, 1.0) as f32;
    let original = ui.opacity();
    if progress < 1.0 {
        ui.multiply_opacity(0.82 + 0.18 * egui::emath::easing::quadratic_out(progress));
        ui.ctx().request_repaint();
    }
    body(ui, tab);
    ui.set_opacity(original);
}

pub fn pill_tab(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = theme::medium(12.5);
    let galley = ui.painter().layout_no_wrap(tl!(label).to_owned(), font, t.text);
    let size = vec2(galley.size().x + 20.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if t.kind.is_studio() {
        let tint = crate::icons::studio_control_chrome(ui, rect, &t, &resp, selected, t.text_dim);
        ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, tint);
        return resp;
    }
    if selected {
        surface(ui, rect, t.hover, true);
        if !t.bevel {
            ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
        }
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, t.radius_sm, t.hover.gamma_multiply(0.6));
    }
    let color = if selected { t.text } else { t.text_dim };
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

/// Monospace numeric field with a dimmed unit suffix, Photoshop style. Drag to scrub.
pub fn value_field(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str, width: f32) -> Response {
    let format = NumberFormat::for_range(&range);
    value_field_formatted(ui, value, range, suffix, width, format, None)
}

/// A compact percentage field with a separate button for its live slider.
/// Pass percentage points (for example, 50.0 for 50%).
pub(crate) fn percentage_field(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32, label: &str) -> Response {
    let format = NumberFormat::for_range(&range);
    value_field_formatted(ui, value, range, "%", width, format, Some(ValuePopup::Slider(label)))
}

/// A numeric field with an independent dropdown of commonly used values.
pub(crate) fn value_field_with_presets(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    width: f32,
    label: &str,
    presets: &[f32],
) -> Response {
    let format = NumberFormat::for_range(&range);
    value_field_formatted(ui, value, range, suffix, width, format, Some(ValuePopup::Presets { label, suffix, presets }))
}

#[derive(Clone, Copy)]
enum ValuePopup<'a> {
    Slider(&'a str),
    Presets { label: &'a str, suffix: &'a str, presets: &'a [f32] },
}

#[derive(Clone, Copy)]
enum NumberFormat {
    Standard,
    Fine,
    FixedHundredths,
}

impl NumberFormat {
    fn for_range(range: &std::ops::RangeInclusive<f32>) -> Self {
        // Small ranges such as gamma 0.01–9.99 need finer scrubbing.
        if range.end() - range.start() <= 10.0 { Self::Fine } else { Self::Standard }
    }

    fn display(self, value: f64) -> String {
        match self {
            Self::Standard => fmt_num(value),
            Self::Fine => fmt_num2(value),
            Self::FixedHundredths => format!("{value:.2}"),
        }
    }
}

fn value_field_formatted(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    width: f32,
    format: NumberFormat,
    popup: Option<ValuePopup<'_>>,
) -> Response {
    const TRIGGER_WIDTH: f32 = 16.0;
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    surface(ui, rect, t.field, false);
    let percentage = suffix == "%";
    let separate_unit = !percentage && !suffix.is_empty();
    let trigger_width = if popup.is_some() { TRIGGER_WIDTH } else { 0.0 };
    let end_space = trigger_width + if separate_unit { TRIGGER_WIDTH } else { 0.0 };
    let pad = if percentage { 2.0 } else { 4.0 };
    let field = Rect::from_min_max(rect.min + vec2(pad, 2.0), rect.max - vec2(pad + end_space, 2.0));
    // new_child (not scope_builder): a scope would move the parent cursor back to the child rect.
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field));
    // Numeric fields below a scrolled panel's clip must not appear as focusable controls
    // on top of a different panel. Keep allocating their IDs for stable scroll state.
    if !ui.is_rect_visible(rect) {
        child.set_invisible();
    }
    let mut resp = {
        let ui = &mut child;
        {
            let visuals = ui.visuals_mut();
            // DragValue paints a button during presses and drags. The text
            // editor and every button state share the same outer field.
            let widgets = &mut visuals.widgets;
            for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
                state.weak_bg_fill = Color32::TRANSPARENT;
                state.bg_stroke = Stroke::NONE;
                state.expansion = 0.0;
            }
            // TextEdit also uses this stroke's color for selected digits.
            visuals.selection.stroke.width = 0.0;
            visuals.text_edit_bg_color = Some(Color32::TRANSPARENT);
            ui.style_mut().override_font_id = Some(theme::mono(12.0));
            if percentage {
                ui.spacing_mut().button_padding.x = 0.0;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let layout = egui::Layout::centered_and_justified(ui.layout().main_dir());
                ui.allocate_ui_with_layout(field.size(), layout, |ui| number_edit(ui, value, range.clone(), format, percentage)).inner
            })
            .inner
        }
    };
    let focused = resp.has_focus();
    if focused || !t.bevel {
        let border = if focused { t.accent } else { t.input_border };
        let weight = if focused && t.kind.is_studio() { 2.0 } else { 1.0 };
        ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(weight, border), StrokeKind::Inside);
    }
    if separate_unit {
        ui.painter().text(pos2(rect.right() - 6.0 - trigger_width, rect.center().y), Align2::RIGHT_CENTER, suffix, theme::mono(11.0), t.text_faint);
    }
    if let Some(popup) = popup {
        let trigger_rect = Rect::from_min_max(pos2(rect.right() - trigger_width, rect.top()), rect.right_bottom());
        if value_popup(ui, rect, trigger_rect, resp.id, value, range, popup) {
            resp.mark_changed();
        }
    }
    resp
}

fn value_popup(
    ui: &Ui,
    field: Rect,
    trigger_rect: Rect,
    number: egui::Id,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    contents: ValuePopup<'_>,
) -> bool {
    if !ui.is_rect_visible(trigger_rect) {
        return false;
    }
    let t = Tokens::get(ui.ctx());
    let (label, width, id) = match contents {
        ValuePopup::Slider(label) => (label, 148.0, "percent-trigger"),
        ValuePopup::Presets { label, .. } => (label, field.width().max(66.0), "presets-trigger"),
    };
    let trigger = ui.interact(trigger_rect, number.with(id), Sense::click());
    let name = crate::i18n::fmt(tl!("{name} options"), &[("name", label.trim_end_matches([':', '：']))]);
    trigger.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, trigger.enabled(), &name));
    let trigger = trigger.on_hover_text(name);
    let popup = egui::Popup::from_toggle_button_response(&trigger)
        .anchor(field)
        .align(egui::RectAlign::BOTTOM_END)
        .align_alternatives(&[egui::RectAlign::TOP_END, egui::RectAlign::BOTTOM_START, egui::RectAlign::TOP_START])
        .gap(3.0)
        .width(width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let open = trigger.enabled() && (popup.is_open() || trigger.clicked());
    let hovered = crate::icons::pointer_hovered(ui, &trigger);
    let fill_rect = trigger_rect.shrink(2.0);
    let inner_radius = (t.radius_sm - 2.0).max(0.0);
    if open || hovered || trigger.is_pointer_button_down_on() || trigger.has_focus() {
        let fill = if open || trigger.is_pointer_button_down_on() { t.pressed } else { t.hover };
        let border = if trigger.has_focus() { Stroke::new(1.5, t.accent) } else { Stroke::NONE };
        ui.painter().rect(fill_rect, inner_radius, fill, border, StrokeKind::Inside);
    }
    ui.painter().vline(trigger_rect.left(), field.y_range().shrink(5.0), Stroke::new(1.0, t.separator));
    let tint = if hovered || open { t.text } else { t.text_dim };
    let center = trigger_rect.center();
    ui.painter().add(egui::Shape::convex_polygon(vec![center + vec2(-3.0, -1.5), center + vec2(3.0, -1.5), center + vec2(0.0, 2.0)], tint, Stroke::NONE));
    if !open {
        return false;
    }
    let screen = ui.ctx().content_rect();
    // The popup closes when clicked outside. A transparent layer catches that click before it can paint or select behind the popup.
    egui::Area::new(popup.get_id().with("input-shield"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .sense(Sense::click_and_drag())
        .fade_in(false)
        .show(ui.ctx(), |ui| ui.set_min_size(screen.size()));
    let shown = popup.show(|ui| match contents {
        ValuePopup::Slider(_) => {
            let response = slider(ui, value, range, None);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, ui.is_enabled(), label));
            response.changed()
        }
        ValuePopup::Presets { suffix, presets, .. } => {
            let before = *value;
            // A detached panel may have substantially less room than the main window.
            let above = field.top() - screen.top();
            let below = screen.bottom() - field.bottom();
            let height = (above.max(below) - 16.0).clamp(26.0, 330.0);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for preset in presets.iter().copied().filter(|preset| range.contains(preset)) {
                    let selected = preset == before;
                    let text = format!("{} {suffix}", fmt_num(f64::from(preset)));
                    if ui.selectable_label(selected, text).clicked() {
                        *value = preset;
                        ui.close();
                    }
                }
            });
            *value != before
        }
    });
    shown.is_some_and(|response| response.inner)
}

/// The number in a [`value_field`]. A typed number applies as it's typed; arithmetic waits for
/// Enter, Tab or click-away, because per keystroke `5/2` would land first and a caller that
/// rounds it would cut `5/2*2` short. `changed()` means a new value, not just a keystroke.
fn number_edit(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, format: NumberFormat, percentage: bool) -> Response {
    let (id, ctx) = (ui.next_auto_id(), ui.ctx().clone());
    let held = id.with("arithmetic");
    let math = ui.memory(|m| m.has_focus(id)) && ui.data(|d| d.get_temp(held)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(held, math));
    let before = *value;
    let edit = egui::DragValue::new(value).range(range).speed(if matches!(format, NumberFormat::Standard) { 0.5 } else { 0.01 });
    let edit = if percentage { edit.suffix("%") } else { edit };
    let mut resp = ui.add(
        edit.custom_formatter(move |v, _| format.display(v))
            .update_while_editing(!math)
            // Focus is read when parsing, not above: Tab hands it on inside `ui.add`.
            .custom_parser(move |s| {
                let s = if percentage { s.trim().strip_suffix('%').unwrap_or(s) } else { s };
                let v = parse_num(s);
                if ctx.memory(|m| m.has_focus(id)) && plain(s).is_none() {
                    // Still typing arithmetic: hold it, and stop applying keystrokes once it parses.
                    ctx.data_mut(|d| d.insert_temp(held, v.is_some()));
                    return None;
                }
                v
            }),
    );
    resp.flags.set(egui::response::Flags::CHANGED, *value != before);
    resp
}

/// Thin-track slider with a round knob. `gradient` paints the track (e.g. hue spectrum).
pub fn slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, gradient: Option<&[Color32]>) -> Response {
    let t = Tokens::get(ui.ctx());
    let width = ui.available_width().max(60.0);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 14.0, if gradient.is_some() { 5.0 } else { 3.0 }));
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.drag_stopped() || resp.clicked())
    {
        let f = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let nv = lo + f * (hi - lo);
        if (nv - *value).abs() > f32::EPSILON {
            *value = nv;
            resp.mark_changed();
        }
    }
    let f = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let knob_x = track.left() + f * track.width();
    let painter = ui.painter();
    match gradient {
        Some(colors) if colors.len() >= 2 => {
            let n = colors.len() - 1;
            for (i, w) in colors.windows(2).enumerate() {
                let x0 = track.left() + track.width() * i as f32 / n as f32;
                let x1 = track.left() + track.width() * (i + 1) as f32 / n as f32;
                let mut mesh = egui::Mesh::default();
                let r = Rect::from_min_max(pos2(x0, track.top()), pos2(x1, track.bottom()));
                mesh.colored_vertex(r.left_top(), w[0]);
                mesh.colored_vertex(r.right_top(), w[1]);
                mesh.colored_vertex(r.right_bottom(), w[1]);
                mesh.colored_vertex(r.left_bottom(), w[0]);
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                painter.add(mesh);
            }
        }
        _ => {
            painter.rect_filled(track, 2.0, theme::palette::color(ui.ctx(), ColorSlot::SliderTrack));
            let filled = Rect::from_min_max(track.min, pos2(knob_x, track.max.y));
            painter.rect_filled(filled, 2.0, theme::palette::color(ui.ctx(), ColorSlot::SliderFill));
        }
    }
    let knob = pos2(knob_x, rect.center().y);
    if t.bevel {
        let kr = Rect::from_center_size(knob, vec2(10.0, 16.0));
        surface(ui, kr, t.card, true);
    } else {
        let kr = if t.pro { 6.0 } else { 7.0 };
        painter.circle_filled(knob + vec2(0.0, 1.0), kr + 0.5, Color32::from_black_alpha(90));
        painter.circle_filled(knob, kr, theme::palette::color(ui.ctx(), ColorSlot::SliderHandle));
        if t.pro {
            painter.circle_stroke(knob, kr, Stroke::new(1.0, Color32::from_gray(40)));
        } else if t.kind.is_studio() {
            painter.circle_stroke(knob, kr, Stroke::new(1.0, t.input_border));
        }
        if resp.hovered() || resp.dragged() {
            painter.circle_stroke(knob, 9.5, Stroke::new(2.0, t.accent_soft));
        }
    }
    resp
}

/// Labelled slider row: `Label ........ [value field]` above a full-width thin slider.
pub fn slider_row(ui: &mut Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str, gradient: Option<&[Color32]>) -> Response {
    let format = NumberFormat::for_range(&range);
    slider_row_formatted(ui, label, value, range, suffix, gradient, format)
}

/// Slider row for values measured in hundredths even over a wide range.
pub(crate) fn slider_row_hundredths(ui: &mut Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) -> Response {
    slider_row_formatted(ui, label, value, range, "", None, NumberFormat::FixedHundredths)
}

fn slider_row_formatted(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    gradient: Option<&[Color32]>,
    format: NumberFormat,
) -> Response {
    let t = Tokens::get(ui.ctx());
    let mut changed_resp = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tl!(label)).color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed_resp = Some(value_field_formatted(ui, value, range.clone(), suffix, 74.0, format, None));
        });
    });
    let s = slider(ui, value, range, gradient);
    let mut r = s.clone();
    if let Some(v) = changed_resp
        && v.changed()
    {
        r.mark_changed();
    }
    ui.add_space(4.0);
    r
}

/// iOS-style toggle switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    if t.pro {
        return checkbox(ui, on, label);
    }
    let mut resp = ui
        .horizontal(|ui| {
            let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 17.0), Sense::click());
            let how_on = ui.ctx().animate_bool(resp.id, *on);
            let bg = if *on { t.accent } else { t.field_border };
            if t.bevel {
                surface(ui, rect, if *on { t.accent } else { t.field }, false);
            } else {
                ui.painter().rect_filled(rect, 8.5, bg);
            }
            let x = egui::lerp((rect.left() + 8.5)..=(rect.right() - 8.5), how_on);
            ui.painter().circle_filled(pos2(x, rect.center().y), 6.5, Color32::WHITE);
            ui.label(egui::RichText::new(tl!(label)).color(if *on { t.text } else { t.text_dim }));
            resp
        })
        .inner;
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// Big white primary button.
pub fn primary_button(ui: &mut Ui, label: &str, min_width: f32) -> Response {
    let t = Tokens::get(ui.ctx());
    button_impl(ui, label, min_width, t.primary_bg, t.primary_text, true)
}

pub fn secondary_button(ui: &mut Ui, label: &str, min_width: f32) -> Response {
    let t = Tokens::get(ui.ctx());
    button_impl(ui, label, min_width, t.field, t.text, false)
}

/// What a dialog button does, which decides where the platform's button order puts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonRole {
    /// The default answer (OK, Save, Yes), drawn as the primary button.
    Default,
    /// Another answer that closes the dialog (Don't Save, No).
    Alternate,
    /// Closes the dialog without acting.
    Cancel,
    /// Acts but keeps the dialog open (Apply).
    Apply,
}

impl ButtonRole {
    /// Position from the left in the platform's order. Windows and Linux put the default action
    /// first (OK Cancel Apply, Yes No Cancel); macOS puts it last, in the corner, with Cancel beside
    /// it and the other answers further left (Don't Save, Cancel, Save).
    fn slot(self, mac: bool) -> u8 {
        match (self, mac) {
            (Self::Default, false) | (Self::Alternate, true) => 0,
            (Self::Alternate, false) | (Self::Cancel, true) => 1,
            (Self::Cancel, false) | (Self::Apply, true) => 2,
            (Self::Apply, false) | (Self::Default, true) => 3,
        }
    }
}

/// One button of a [`dialog_buttons`] row.
#[derive(Clone, Copy)]
pub struct DialogButton<'a> {
    pub role: ButtonRole,
    pub label: &'a str,
    pub min_width: f32,
    pub enabled: bool,
}

impl<'a> DialogButton<'a> {
    pub fn new(role: ButtonRole, label: &'a str, min_width: f32) -> Self {
        Self { role, label, min_width, enabled: true }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }
}

/// A dialog's button row at the cursor, in the platform's order (see [`ButtonRole`]): every modal
/// draws its buttons through this, so they all agree. Inside a right-to-left row it sits at the
/// right edge. The buttons are laid out left to right, so Tab walks them in reading order.
/// Returns the role of the button clicked this frame.
pub fn dialog_buttons(ui: &mut Ui, buttons: &[DialogButton]) -> Option<ButtonRole> {
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let gap = ui.spacing().item_spacing.x;
    let size = buttons.iter().fold(Vec2::ZERO, |acc, b| {
        let s = button_size(ui, b.label, b.min_width);
        vec2(acc.x + s.x, acc.y.max(s.y))
    }) + vec2(gap * buttons.len().saturating_sub(1) as f32, 0.0);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        let mut hit = None;
        for slot in 0..4 {
            for b in buttons.iter().filter(|b| b.role.slot(mac) == slot) {
                let r = ui
                    .add_enabled_ui(b.enabled, |ui| {
                        if b.role == ButtonRole::Default { primary_button(ui, b.label, b.min_width) } else { secondary_button(ui, b.label, b.min_width) }
                    })
                    .inner;
                if r.clicked() {
                    hit = Some(b.role);
                }
            }
        }
        hit
    })
    .inner
}

/// The size of a primary or secondary button: its label plus padding, at least `min_width` wide.
fn button_size(ui: &Ui, label: &str, min_width: f32) -> Vec2 {
    button_layout(ui, label, min_width, Tokens::get(ui.ctx()).text).1
}

fn button_layout(ui: &Ui, label: &str, min_width: f32, fg: Color32) -> (std::sync::Arc<egui::Galley>, Vec2) {
    let galley = ui.painter().layout_no_wrap(tl!(label).to_owned(), theme::medium(13.0), fg);
    let h = if Tokens::get(ui.ctx()).pro { 28.0 } else { 30.0 };
    let size = vec2((galley.size().x + 28.0).max(min_width), h);
    (galley, size)
}

fn button_impl(ui: &mut Ui, label: &str, min_width: f32, bg: Color32, fg: Color32, primary: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let (galley, size) = button_layout(ui, label, min_width, fg);
    let h = size.y;
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    // Painted text: name the button for accessibility (and so tests and agents can find it).
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
    if resp.has_focus() {
        // Keyboard focus (Tab); clicks don't focus egui buttons.
        let r = if t.pro { h / 2.0 } else { t.radius_sm } + 2.0;
        ui.painter().rect_stroke(rect.expand(2.0), r, Stroke::new(2.0, t.accent), StrokeKind::Outside);
    }
    if t.pro {
        // Spectrum buttons: fully rounded; primary = filled accent, secondary = outline.
        let down = resp.is_pointer_button_down_on();
        let r = h / 2.0;
        if primary {
            let fill = if down {
                bg.gamma_multiply(0.8)
            } else if resp.hovered() {
                bg.gamma_multiply(0.9)
            } else {
                bg
            };
            ui.painter().rect_filled(rect, r, fill);
        } else {
            if resp.hovered() || down {
                ui.painter().rect_filled(rect, r, t.hover);
            }
            ui.painter().rect_stroke(rect, r, Stroke::new(1.5, if resp.hovered() { t.text } else { t.text_dim }), StrokeKind::Inside);
        }
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
        return resp;
    }
    let studio = t.kind.is_studio();
    let hovered = if studio { crate::icons::pointer_hovered(ui, &resp) } else { resp.hovered() };
    let fill = if resp.is_pointer_button_down_on() {
        if studio && !primary { t.pressed } else { bg.gamma_multiply(0.85) }
    } else if hovered {
        if primary { bg.gamma_multiply(0.93) } else { t.hover }
    } else {
        bg
    };
    surface(ui, rect, fill, !resp.is_pointer_button_down_on());
    if !t.bevel && !primary {
        ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

/// Cached RGB data; drawing work is bounded by the 256 display bins, never the image size.
pub fn rgb_histogram(ui: &mut Ui, histogram: &photocraft_algo::histogram::RgbHistogram, height: f32) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(1.0), height.max(1.0)), egui::Sense::hover());
    ui.painter().rect_filled(rect, t.radius_sm, t.histogram_background());
    let plot = rect.shrink(4.0);
    crate::rgb_histogram::paint(ui.painter(), plot, histogram, &t);
    ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
    response
}

/// Small caps section label.
pub fn section_label(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(tl!(text)).font(theme::medium(11.5)).color(t.text_faint));
}

/// Hairline separator.
pub fn hairline(ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0, t.separator));
}

/// Vertical hairline for horizontal layouts.
pub fn vline(ui: &mut Ui, height: f32) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(9.0, height), Sense::hover());
    ui.painter().line_segment([r.center_top(), r.center_bottom()], Stroke::new(1.0, t.separator));
}

/// Hue spectrum stops for colour sliders.
pub fn hue_stops() -> Vec<Color32> {
    (0..=12)
        .map(|i| {
            let h = i as f32 / 12.0;
            let rgb = egui::ecolor::Hsva::new(h, 0.85, 1.0, 1.0).to_srgb();
            Color32::from_rgb(rgb[0], rgb[1], rgb[2])
        })
        .collect()
}

/// A compact labelled dropdown in the studio style.
pub fn dropdown<T: PartialEq + Clone>(ui: &mut Ui, id: &str, current: &mut T, options: &[(T, &str)], width: f32) -> bool {
    let label = options.iter().find(|(v, _)| v == current).map(|(_, l)| tl!(l)).unwrap_or("—");
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(label).width(width).height(420.0).icon(chevron_icon).show_ui(ui, |ui| {
        for (v, l) in options {
            if ui.selectable_label(v == current, tl!(l)).clicked() {
                *current = v.clone();
                changed = true;
            }
        }
    });
    changed
}

/// The body of a right-click menu: as tall as its items up to the part of the window that can be
/// seen (clear of a taskbar a too-tall window runs under, #315), scrolling past that, so long
/// context menus (a layer's, the canvas tools') stay reachable on small windows instead of running
/// off the bottom. egui moves a popup up to keep it in the window, so a menu opened low on the
/// screen first shifts up and only scrolls when it is taller than the window.
pub fn menu_scroll<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    // The popup frame's margin and stroke, and a small gap to the window's edges.
    let frame = ui.spacing().menu_margin.sum().y + 2.0 + 2.0 * MENU_EDGE;
    let room = (crate::work_area::visible_rect(ui.ctx()).height() - frame).max(MENU_MIN_HEIGHT);
    // A popup's Ui is only as tall as the popup was last frame (400 pt on the first), so ask for
    // the whole room: the area still shrinks to its rows when they need less.
    egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .max_height(room)
        .min_scrolled_height(room)
        .show_palette(ui, add_contents)
        .inner
}

/// Gap kept between a context menu and the window's edges, and the shortest it gets.
const MENU_EDGE: f32 = 4.0;
const MENU_MIN_HEIGHT: f32 = 120.0;

/// The colour picker popup of a colour swatch: a click on `swatch` toggles it, a click outside
/// closes it. While open, its left edge stays where it first showed (at the swatch, or further
/// left when the window edge needs it), below the swatch or above it as room allows. The picker's
/// width follows its value readouts, and placing it anew every frame moved it under the pointer,
/// flipping it from side to side near the right edge of the window (#534).
pub fn swatch_popup(swatch: &Response) -> egui::Popup<'static> {
    // Room for the readouts to widen after the picker opened.
    const SLACK: f32 = 32.0;
    let popup = egui::Popup::from_toggle_button_response(swatch).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let ctx = &swatch.ctx;
    let key = popup.get_id().with("left");
    if !popup.is_open() {
        ctx.data_mut(|d| d.remove::<f32>(key));
        return popup;
    }
    // Its width is known from the frame after it opened (egui sizes it unseen first).
    let left = ctx.data(|d| d.get_temp::<f32>(key)).or_else(|| {
        let width = popup.get_expected_size()?.x;
        let screen = ctx.content_rect();
        let left = swatch.rect.left().min(screen.right() - width - SLACK).max(screen.left());
        ctx.data_mut(|d| d.insert_temp(key, left));
        Some(left)
    });
    let Some(left) = left else { return popup };
    popup
        .anchor(Rect::from_x_y_ranges(left..=left, swatch.rect.y_range()))
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[egui::RectAlign::TOP_START])
}

pub fn dropdown_with_tooltips<T: PartialEq + Clone>(ui: &mut Ui, id: &str, current: &mut T, options: &[(T, &str, &str)], width: f32) -> bool {
    let label = options.iter().find(|(v, _, _)| v == current).map(|(_, l, _)| tl!(l)).unwrap_or("—");
    let mut changed = false;
    let response = egui::ComboBox::from_id_salt(id).selected_text(label).width(width).height(420.0).icon(chevron_icon).show_ui(ui, |ui| {
        for (v, l, tip) in options {
            if ui.selectable_label(v == current, tl!(l)).on_hover_text(tl!(tip)).clicked() {
                *current = v.clone();
                changed = true;
            }
        }
    });
    if let Some((_, _, tip)) = options.iter().find(|(v, _, _)| v == current) {
        let _ = response.response.on_hover_text(tl!(tip));
    }
    changed
}

/// Paint a small checkerboard (transparency) in `rect`.
pub fn checker(painter: &egui::Painter, rect: Rect, cell: f32) {
    painter.rect_filled(rect, 0.0, Color32::from_gray(250));
    let nx = (rect.width() / cell).ceil() as i32;
    let ny = (rect.height() / cell).ceil() as i32;
    for j in 0..ny {
        for i in 0..nx {
            if (i + j) % 2 == 1 {
                let r = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * cell, rect.top() + j as f32 * cell), Vec2::splat(cell)).intersect(rect);
                painter.rect_filled(r, 0.0, Color32::from_gray(214));
            }
        }
    }
}

/// Spectrum-style checkbox (blue when checked).
pub fn checkbox(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let mut resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (rect, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
            let p = ui.painter();
            if *on {
                p.rect_filled(rect, 2.0, t.accent);
                let a = rect.left_center() + vec2(3.0, 0.5);
                let b = rect.center_bottom() + vec2(-1.0, -3.5);
                let c = rect.right_top() + vec2(-3.0, 3.5);
                p.line_segment([a, b], Stroke::new(1.8, Color32::WHITE));
                p.line_segment([b, c], Stroke::new(1.8, Color32::WHITE));
            } else {
                p.rect_filled(rect, 2.0, t.field);
                p.rect_stroke(rect, 2.0, Stroke::new(1.5, if resp.hovered() { t.text_dim } else { t.text_faint }), StrokeKind::Inside);
            }
            let l = ui.add(egui::Label::new(egui::RichText::new(tl!(label)).color(t.text_dim)).sense(Sense::click()));
            resp.union(l)
        })
        .inner;
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// Small chevron for dropdowns (replaces egui's filled triangle).
pub fn chevron_icon(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let c = rect.center();
    let s = 3.2;
    let stroke = Stroke::new(1.3, visuals.fg_stroke.color.gamma_multiply(0.8));
    ui.painter().line_segment([c + vec2(-s, -s * 0.5), c + vec2(0.0, s * 0.5)], stroke);
    ui.painter().line_segment([c + vec2(0.0, s * 0.5), c + vec2(s, -s * 0.5)], stroke);
}

/// Photoshop-style numbers: "100", "12.5" (never "100.0").
pub fn fmt_num(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r:.1}") }
}

/// Two-decimal variant of [`fmt_num`] for small ranges: `1.05`, `0.78`, `2`.
pub fn fmt_num2(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    format!("{r:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Parses a typed number or simple arithmetic such as `1280*2` or `20*2+5-2` (`+ - * /`,
/// `*` and `/` first). Like egui's own parser it ignores whitespace and reads `−` as `-`.
/// `None` for anything else, including a division by zero.
pub fn parse_num(text: &str) -> Option<f64> {
    let s = clean(text);
    s.parse().ok().or_else(|| sum(&s)).filter(|v: &f64| v.is_finite())
}

/// A plain typed number, no arithmetic.
fn plain(text: &str) -> Option<f64> {
    clean(text).parse().ok()
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '−' { '-' } else { c }).collect()
}

/// `a+b-c…`: a `+` or `-` right after an operand splits terms; anywhere else it is a sign.
fn sum(s: &str) -> Option<f64> {
    let (mut total, mut sign, mut start, mut prev) = (0.0, 1.0, 0, ' ');
    for (i, c) in s.char_indices() {
        if matches!(c, '+' | '-') && i > start && !matches!(prev, '*' | '/' | 'e' | 'E') {
            total += sign * product(s.get(start..i)?)?;
            sign = if c == '-' { -1.0 } else { 1.0 };
            start = i + 1;
        }
        prev = c;
    }
    Some(total + sign * product(s.get(start..)?)?)
}

/// `a*b/c…`, left to right.
fn product(s: &str) -> Option<f64> {
    let mut factors = s.split(['*', '/']).map(str::parse::<f64>);
    let mut acc = factors.next()?.ok()?;
    for (op, x) in s.matches(['*', '/']).zip(factors) {
        acc = if op == "*" { acc * x.ok()? } else { acc / x.ok()? };
    }
    Some(acc)
}

#[cfg(test)]
mod tests {
    /// A right-aligned OK / Cancel / Apply row as `os` draws it: labels left to right, and the
    /// row's right edge with the window's.
    fn button_row(os: egui::os::OperatingSystem) -> (Vec<String>, f32, f32) {
        use super::{ButtonRole, DialogButton};
        use egui_kittest::{Harness, kittest::Queryable};
        // Drawn from the second frame, once the theme's fonts are bound.
        let mut h = Harness::builder().with_size(egui::vec2(500.0, 80.0)).build_ui_state(
            |ui, ready: &mut bool| {
                if *ready {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let row = [
                            DialogButton::new(ButtonRole::Default, "OK", 84.0),
                            DialogButton::new(ButtonRole::Cancel, "Cancel", 84.0),
                            DialogButton::new(ButtonRole::Apply, "Apply", 84.0),
                        ];
                        super::dialog_buttons(ui, &row);
                    });
                }
            },
            false,
        );
        crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ALL[0]);
        h.ctx.set_os(os);
        *h.state_mut() = true;
        h.run();
        let mut drawn: Vec<(f32, f32, String)> =
            ["OK", "Cancel", "Apply"].iter().map(|l| (h.get_by_label(l).rect().left(), h.get_by_label(l).rect().right(), l.to_string())).collect();
        drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
        let right = drawn.last().map_or(0.0, |d| d.1);
        (drawn.into_iter().map(|d| d.2).collect(), right, h.ctx.content_rect().right())
    }

    #[test]
    fn dialog_buttons_follow_the_platform_order() {
        use egui::os::OperatingSystem as Os;
        for (os, want) in [(Os::Windows, ["OK", "Cancel", "Apply"]), (Os::Nix, ["OK", "Cancel", "Apply"]), (Os::Mac, ["Cancel", "Apply", "OK"])] {
            let (order, right, edge) = button_row(os);
            assert_eq!(order, want, "{os:?}");
            assert!(edge - right < 20.0, "{os:?}: the row hugs the right edge ({right} of {edge})");
        }
    }

    #[test]
    fn two_decimal_numbers_trim_zeros() {
        assert_eq!(super::fmt_num2(1.05), "1.05");
        assert_eq!(super::fmt_num2(0.78), "0.78");
        assert_eq!(super::fmt_num2(0.5), "0.5");
        assert_eq!(super::fmt_num2(2.0), "2");
    }

    #[test]
    fn typed_arithmetic_evaluates() {
        use super::parse_num;
        for (text, want) in [
            ("1280*2", 2560.0),
            ("658 * 1.5", 987.0),
            ("48/3", 16.0),
            ("20*2+5-2", 43.0),
            ("2+3*4", 14.0),
            ("10/4*2", 5.0),
            ("-5+3", -2.0),
            ("5--3", 8.0),
            ("2*-3+1", -5.0),
            ("−4", -4.0),
            ("1 234", 1234.0),
            ("1e3/2", 500.0),
        ] {
            assert_eq!(parse_num(text), Some(want), "{text}");
        }
        for text in ["", "abc", "5+", "*2", "4/0", "0/0", "1+*2", "(2+3)", "1e400"] {
            assert_eq!(parse_num(text), None, "{text}");
        }
    }

    /// Types `text` into a value field holding `start`, then presses `key`. Returns the value an OK
    /// button that also fires on Enter saw, as dialogs read it, else the field's value. `round`
    /// makes the caller round the value every frame, as pixel fields do.
    fn type_and_press(start: f32, text: &str, key: egui::Key, round: bool) -> f32 {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut h = Harness::builder().with_size(egui::vec2(300.0, 100.0)).build_ui_state(
            move |ui, (v, ok): &mut (f32, Option<f32>)| {
                super::value_field(ui, v, 0.0..=300000.0, "px", 90.0);
                if round {
                    *v = v.round();
                }
                if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    *ok = Some(*v);
                }
            },
            (start, None),
        );
        h.get_by_role(egui::accesskit::Role::SpinButton).click();
        h.run();
        for c in text.chars() {
            h.event(egui::Event::Text(c.to_string()));
            h.run();
        }
        h.key_press(key);
        h.run();
        let (v, ok) = *h.state();
        ok.unwrap_or(v)
    }

    /// Plain digits apply as they're typed; arithmetic doesn't report a change until it's committed.
    #[test]
    fn value_field_holds_arithmetic_until_committed() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut h = Harness::builder().with_size(egui::vec2(300.0, 100.0)).build_ui_state(
            |ui, (v, changes): &mut (f32, u32)| {
                if super::value_field(ui, v, 0.0..=100.0, "%", 90.0).changed() {
                    *changes += 1;
                }
            },
            (100.0, 0),
        );
        h.get_by_role(egui::accesskit::Role::SpinButton).click();
        h.run();
        for (c, want) in [('5', (5.0, 1)), ('0', (50.0, 2)), ('/', (50.0, 2)), ('2', (50.0, 2))] {
            h.event(egui::Event::Text(c.to_string()));
            h.run();
            assert_eq!(*h.state(), want, "after {c}");
        }
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(*h.state(), (25.0, 3));
    }

    #[test]
    fn value_field_applies_typed_arithmetic() {
        use egui::Key::{Enter, Tab};
        assert_eq!(type_and_press(500.0, "1280*2", Tab, false), 2560.0);
        assert_eq!(type_and_press(500.0, "1280*2", Enter, false), 2560.0);
        // `5/2` alone would round to 3 under the caller; the whole expression still applies.
        assert_eq!(type_and_press(1.0, "5/2*2", Tab, true), 5.0);
        assert_eq!(type_and_press(1.0, "1280/3*2", Enter, true), 853.0);
    }

    #[test]
    fn value_field_keeps_one_frame_during_press_release_edit_and_scrub() {
        use egui::{Event, Modifiers, PointerButton, Shape, vec2};
        use egui_kittest::{Harness, kittest::Queryable};

        // A distinctive pressed color detects the button embedded within the field.
        let flash = egui::Color32::from_rgb(240, 15, 155);
        let mut h = Harness::builder().with_size(vec2(300.0, 130.0)).build_ui_state(
            move |ui, value: &mut f32| {
                let pressed = &mut ui.visuals_mut().widgets.active;
                pressed.weak_bg_fill = flash;
                pressed.bg_stroke = egui::Stroke::new(1.0, flash);
                pressed.expansion = 2.0;
                super::value_field(ui, value, -100.0..=100.0, "%", 90.0);
            },
            15.0,
        );
        h.run();
        let point = h.get_by_role(egui::accesskit::Role::SpinButton).rect().center();
        let check_frame = |h: &Harness<'_, f32>, phase| {
            fn inspect(shape: &Shape, flash: egui::Color32, outer_count: &mut usize, inner_painted: &mut bool) {
                match shape {
                    Shape::Rect(rect) => {
                        *outer_count += usize::from((rect.rect.width() - 90.0).abs() < 0.1 && !rect.stroke.is_empty());
                        *inner_painted |= rect.fill == flash || rect.stroke.color == flash;
                    }
                    Shape::Vec(shapes) => shapes.iter().for_each(|shape| inspect(shape, flash, outer_count, inner_painted)),
                    _ => {}
                }
            }
            let (mut edges, mut inner_painted) = (0, false);
            for shape in &h.output().shapes {
                inspect(&shape.shape, flash, &mut edges, &mut inner_painted);
            }
            assert_eq!(edges, 1, "one outer stroke on {phase}");
            assert!(!inner_painted, "inner pressed button painted on {phase}");
        };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        h.hover_at(point);
        h.run_steps(2);
        check_frame(&h, "hover");
        h.event(button(point, true));
        h.run_steps(1);
        check_frame(&h, "initial press");
        h.run_steps(1);
        check_frame(&h, "held press");
        h.event(button(point, false));
        h.run_steps(1);
        check_frame(&h, "release");
        h.run_steps(2);
        check_frame(&h, "editing");
        h.event(Event::Text("27".to_owned()));
        h.run();
        assert_eq!(*h.state(), 27.0);
        h.key_press(egui::Key::Enter);
        h.run();
        check_frame(&h, "commit");
        h.event(button(point, true));
        h.run_steps(1);
        let end = point + vec2(30.0, 0.0);
        h.event(Event::PointerMoved(end));
        h.run_steps(2);
        check_frame(&h, "scrub");
        assert!(*h.state() > 27.0);
        h.event(button(end, false));
        h.run_steps(1);
        check_frame(&h, "scrub release");
    }

    #[test]
    fn percentage_field_displays_one_unit_and_accepts_typed_percent() {
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};

        let mut h = Harness::builder().with_size(egui::vec2(300.0, 130.0)).build_ui_state(
            |ui, value: &mut f32| {
                super::percentage_field(ui, value, 1.0..=100.0, 62.0, "Opacity");
            },
            98.0,
        );
        h.run_steps(2);
        assert_eq!(h.get_by_role(Role::SpinButton).value().as_deref(), Some("98%"));
        h.get_by_role(Role::SpinButton).click();
        h.run_steps(2);
        h.event(egui::Event::Text("35%".into()));
        h.run_steps(2);
        assert_eq!(*h.state(), 35.0);
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert_eq!(h.get_by_role(Role::SpinButton).value().as_deref(), Some("35%"));
    }

    #[test]
    fn percentage_popup_keeps_input_in_the_popup_and_updates_during_drag() {
        use egui::{Event, Modifiers, PointerButton, pos2, vec2};
        use egui_kittest::{Harness, kittest::Queryable};

        let mut h = Harness::builder().with_size(vec2(240.0, 132.0)).build_ui_state(
            |ui, (value, outside): &mut (f32, u32)| {
                if ui.button("Background action").clicked() {
                    *outside += 1;
                }
                ui.add_space(65.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    super::percentage_field(ui, value, 1.0..=100.0, 62.0, "Opacity");
                });
            },
            (98.0, 0),
        );
        h.run_steps(2);
        let arrow = h.get_by_label("Opacity options").rect();
        h.get_by_label("Opacity options").click();
        h.run_steps(3);
        let track = h.get_by_label("Opacity").rect();
        assert!(track.bottom() < arrow.top(), "the popup flips above a near-bottom field");
        assert!(track.left() >= 0.0 && track.right() <= 240.0);
        let at = |x: f32| pos2(x, track.center().y);
        h.drag_at(at(track.right() - 7.0));
        h.run_steps(1);
        h.hover_at(at(track.center().x));
        h.run_steps(2);
        assert!((h.state().0 - 50.5).abs() < 0.1, "value changes before release");
        h.drop_at(at(track.left() + 7.0));
        h.run_steps(2);
        assert_eq!(h.state().0, 1.0);
        assert!(h.query_by_label("Opacity").is_some(), "a drag leaves the popup open");

        let point = h.get_by_label("Background action").rect().center();
        for pressed in [true, false] {
            h.hover_at(point);
            h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert_eq!(h.state().1, 0, "the dismissing click must not invoke the background");
        assert!(h.query_by_label("Opacity").is_none());
        h.get_by_label("Opacity options").click();
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.query_by_label("Opacity").is_none());
    }

    #[test]
    fn numbers_drop_trailing_zero() {
        assert_eq!(super::fmt_num(100.0), "100");
        assert_eq!(super::fmt_num(12.46), "12.5");
        assert_eq!(super::fmt_num(-3.0), "-3");
    }
}
