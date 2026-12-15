//! Fotufilm stock selection in the Camera Raw toolbar.
use super::film_thumbnails::Frame;
use crate::theme::Tokens;
use crate::theme::palette::ScrollAreaPaletteExt;
use crate::widgets;
use egui::{Color32, Rect, Sense, Stroke, Ui, vec2};
use photocraft_algo::camera_raw::{CameraRaw, FilmCategory, FilmSimulation};
use serde_json::{Value, json};

use super::slider_with_reset;

const GROUPS: [(FilmCategory, &str, &str); 6] = [
    (FilmCategory::ColorNegative, "colorNegative", "Color Negative"),
    (FilmCategory::ColorReversal, "colorReversal", "Color Reversal"),
    (FilmCategory::Monochrome, "monochrome", "Black and White"),
    (FilmCategory::MotionPicture, "motionPicture", "Motion Picture"),
    (FilmCategory::Instant, "instant", "Instant Film"),
    (FilmCategory::Infrared, "infrared", "Infrared Film"),
];

fn tr(s: &str) -> &str {
    crate::i18n::tr_ctx(crate::i18n::current(), "cameraRaw", s)
}

struct Group {
    id: &'static str,
    label: &'static str,
    rect: Option<Rect>,
    count: usize,
    open: bool,
}

struct StockRow {
    group: &'static str,
    thumbnail: Option<Rect>,
    stock: FilmSimulation,
    label: Option<Rect>,
    star: Option<Rect>,
    favorite: bool,
}

#[derive(Default)]
pub(super) struct Geometry {
    groups: Vec<Group>,
    search: Option<Rect>,
    toggle: Option<Rect>,
    reset: Option<Rect>,
    sliders: Vec<(&'static str, Option<Rect>)>,
    options: Vec<StockRow>,
}

impl Geometry {
    pub(super) fn describe(&self) -> Value {
        let points = |rect: Option<Rect>| rect.map(|r| [r.left(), r.top(), r.right(), r.bottom()]);
        let groups: Vec<_> = self.groups.iter().map(|g| json!({"id":g.id, "label":g.label,"rect":points(g.rect),"count":g.count,"open":g.open})).collect();
        let options: Vec<_> = self
            .options
            .iter()
            .map(|row| json!({"group":row.group,"thumbnail":points(row.thumbnail),"stock":row.stock, "label":tr(row.stock.label()), "rect":points(row.label), "star":points(row.star), "favorite":row.favorite}))
            .collect();
        let sliders: serde_json::Map<_, _> = self.sliders.iter().map(|(key, r)| ((*key).to_owned(), json!(points(*r)))).collect();
        json!({"groups":groups,"favoritesOnly":false,"favoriteFilter":points(self.groups.first().and_then(|g| g.rect)),"adjustments":points(self.toggle),"reset":points(self.reset),"sliders":sliders,"search":points(self.search), "stockCount":FilmSimulation::STOCKS.len(), "options":options})
    }
}

fn visible(ui: &Ui, rect: Rect) -> Option<Rect> {
    let clipped = ui.clip_rect().intersect(rect);
    clipped.is_positive().then_some(clipped)
}

const FAVORITES: &str = "filter.cameraRaw.favoriteFilms";

/// Personal catalog choices live outside CameraRaw and its edit history.
#[derive(Default)]
pub(super) struct Catalog {
    expanded: [Option<bool>; 7],
    search_collapsed: [bool; 6],
    search: String,
    favorites: std::collections::BTreeSet<String>,
    changed: bool,
}

impl Catalog {
    pub(super) fn load(session: &photocraft_engine::Session) -> Self {
        let mut catalog = Self::default();
        if let Some(Value::Array(ids)) = session.prefs().dialogs.get(FAVORITES) {
            catalog.favorites.extend(ids.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        catalog
    }

    pub(super) fn save_if_changed(&mut self, session: &mut photocraft_engine::Session) {
        if std::mem::take(&mut self.changed) {
            session.prefs.edit(|p| p.dialogs.insert(FAVORITES.into(), json!(self.favorites)));
        }
    }
}

fn adjustments(ui: &mut Ui, p: &mut CameraRaw, dirty: &mut bool, geometry: &mut Geometry) {
    let active = p.film_simulation != FilmSimulation::None;
    let id = ui.make_persistent_id("film-tuning-expanded");
    // Freeze the initial layout so selecting a stock never shifts the library under the pointer.
    let default = active && ui.available_height() >= 455.0;
    let mut expanded = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || default));
    ui.horizontal(|ui| {
        let toggle = ui.toggle_value(&mut expanded, tr("Film adjustments"));
        geometry.toggle = visible(ui, toggle.rect);
        if toggle.changed() {
            ui.data_mut(|d| d.insert_temp(id, expanded));
        }
        let reset = ui.add_enabled(active, egui::Button::new(tr("Reset sliders")));
        geometry.reset = visible(ui, reset.rect);
        if reset.clicked() {
            let defaults = CameraRaw::default();
            p.film_simulation_amount = defaults.film_simulation_amount;
            p.film_tone_amount = defaults.film_tone_amount;
            p.film_color_amount = defaults.film_color_amount;
            p.film_fade = defaults.film_fade;
            p.film_warmth = defaults.film_warmth;
            p.film_highlight_softness = defaults.film_highlight_softness;
            *dirty = true;
        }
    });
    if !expanded {
        return;
    }
    let max_height = (ui.available_height() - 166.0).max(48.0);
    egui::ScrollArea::vertical().id_salt("film-adjustments").min_scrolled_height(48.0).max_height(max_height).show_palette(ui, |ui| {
        if !active {
            ui.disable();
        }
        for (key, label, value, min, reset) in [
            ("filmToneAmount", "Tone strength", &mut p.film_tone_amount, 0.0, 100.0),
            ("filmColorAmount", "Color strength", &mut p.film_color_amount, 0.0, 100.0),
            ("filmFade", "Fade", &mut p.film_fade, 0.0, 0.0),
            ("filmWarmth", "Warmth", &mut p.film_warmth, -100.0, 0.0),
            ("filmHighlightSoftness", "Highlight softness", &mut p.film_highlight_softness, 0.0, 0.0),
        ] {
            let response = slider_with_reset(ui, dirty, label, value, min..=100.0, None, reset);
            geometry.sliders.push((key, visible(ui, response.rect)));
        }
    });
}

fn heading(ui: &mut Ui, geometry: &mut Geometry, id: &'static str, label: &'static str, count: usize, mut open: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    if response.clicked() {
        open = !open;
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, label));
    if ui.is_rect_visible(rect) {
        let fill = t.dock.lerp_to_gamma(t.text, if response.hovered() { 0.13 } else { 0.075 });
        ui.painter().rect_filled(rect, t.radius_sm, fill);
        if response.has_focus() {
            ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        let slot = |x| Rect::from_center_size(rect.left_center() + vec2(x, 0.0), vec2(16.0, 16.0));
        crate::icons::paint(ui, slot(12.0), if open { "chevron-down" } else { "chevron-right" }, 14.0, t.text);
        let offset = if id == "favorites" {
            crate::icons::paint(ui, slot(31.0), "star-filled", 14.0, t.text);
            44.0
        } else {
            24.0
        };
        ui.painter().text(rect.left_center() + vec2(offset, 0.0), egui::Align2::LEFT_CENTER, label, crate::theme::semibold(12.0), t.text);
        ui.painter().text(rect.right_center() - vec2(9.0, 0.0), egui::Align2::RIGHT_CENTER, count, egui::FontId::proportional(11.0), t.text_dim);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    geometry.groups.push(Group { id, label, rect: visible(ui, rect), count, open });
    open
}

struct Grid<'a, 'b> {
    params: &'a mut CameraRaw,
    dirty: &'a mut bool,
    catalog: &'a mut Catalog,
    geometry: &'a mut Geometry,
    thumbs: &'a mut Frame<'b>,
    reveal_selected: bool,
}

impl Grid<'_, '_> {
    fn tiles(&mut self, ui: &mut Ui, group: &'static str, stocks: &[FilmSimulation], compact: bool) {
        let width = ((ui.available_width() - 6.0) * 0.5).floor();
        let image_height = if compact { 52.0 } else { (width * 0.64).round() };
        let size = vec2(width, image_height + 20.0);
        for pair in stocks.chunks(2) {
            let (_, row) = ui.allocate_space(vec2(ui.available_width(), size.y));
            for (col, &stock) in pair.iter().enumerate() {
                let rect = Rect::from_min_size(row.min + vec2(col as f32 * (width + 6.0), 0.0), size);
                self.tile(ui, group, stock, rect);
            }
        }
    }

    fn tile(&mut self, ui: &mut Ui, group: &'static str, stock: FilmSimulation, rect: Rect) {
        if self.reveal_selected && group != "favorites" && stock == self.params.film_simulation {
            ui.scroll_to_rect_animation(rect, Some(egui::Align::Center), egui::style::ScrollAnimation::none());
        }
        let mut photo = rect;
        photo.max.y -= 20.0;
        let star_rect = Rect::from_min_size(photo.right_top() + vec2(-23.0, 1.0), vec2(22.0, 22.0));
        let mut favorite = self.catalog.favorites.contains(stock.id());
        let name = tr(stock.label());
        let id = ui.make_persistent_id(("film-tile", group, stock.id()));
        if ui.is_rect_visible(rect) {
            let t = Tokens::get(ui.ctx());
            let tile = ui.interact(rect, id, Sense::click());
            let star = ui.interact(star_rect, id.with("star"), Sense::click());
            if star.clicked() {
                if star.interact_pointer_pos().is_some() {
                    star.surrender_focus();
                }
                if favorite {
                    self.catalog.favorites.remove(stock.id());
                } else {
                    self.catalog.favorites.insert(stock.id().into());
                }
                favorite = !favorite;
                self.catalog.changed = true;
                ui.request_repaint();
            } else if tile.clicked() && self.params.film_simulation != stock {
                self.params.film_simulation = stock;
                *self.dirty = true;
            }
            let selected = self.params.film_simulation == stock;
            tile.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, name));
            let hint = if favorite { tr("Remove from Film Favorites") } else { tr("Add to Film Favorites") };
            star.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, favorite, format!("{hint} · {name}")));
            let accent = t.accent;
            let ink = if egui::Rgba::from(accent).intensity() > 0.18 { Color32::BLACK } else { Color32::WHITE };
            ui.painter().rect_filled(photo, 0.0, t.canvas);
            self.thumbs.paint(ui, photo, stock);
            let bar = Rect::from_min_max(photo.left_bottom(), rect.max);
            ui.painter().rect_filled(
                bar,
                0.0,
                if selected {
                    accent
                } else if tile.hovered() {
                    t.hover
                } else {
                    t.card
                },
            );
            let text = if selected { ink } else { t.text };
            // When the brand does not fit, retain the model and speed (e.g. RSX II 50 vs 200).
            let caption = |title: &str| {
                let mut job = egui::text::LayoutJob::simple_singleline(title.into(), crate::theme::medium(11.5), text);
                job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 8.0).max(1.0));
                ui.painter().layout_job(job)
            };
            let mut galley = caption(name);
            if galley.elided
                && let Some((_, model)) = name.split_once(' ')
            {
                galley = caption(model);
            }
            ui.painter().galley(bar.left_center() + vec2(4.0, -galley.size().y * 0.5), galley, text);
            let edge = if selected || tile.has_focus() {
                accent
            } else if tile.hovered() {
                t.icon
            } else {
                t.field_border
            };
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            if favorite || tile.hovered() || star.hovered() || star.has_focus() && !star.clicked() {
                let lit = favorite || star.hovered() || star.has_focus() && !star.clicked();
                ui.painter().rect_filled(star_rect.shrink(1.0), t.radius_sm, if lit { accent } else { Color32::from_black_alpha(165) });
                crate::icons::paint(ui, star_rect, if favorite { "star-filled" } else { "star" }, 14.0, if lit { ink } else { Color32::WHITE });
            }
            tile.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(name);
            star.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint);
        }
        self.geometry.options.push(StockRow { group, stock, label: visible(ui, rect), thumbnail: visible(ui, photo), star: visible(ui, star_rect), favorite });
    }

    fn favorites(&mut self, ui: &mut Ui) {
        let stocks: Vec<_> = FilmSimulation::STOCKS.iter().copied().filter(|s| self.catalog.favorites.contains(s.id())).collect();
        let open = heading(ui, self.geometry, "favorites", tr("Favorites"), stocks.len(), self.catalog.expanded[0].unwrap_or(false));
        self.catalog.expanded[0] = Some(open);
        if !open {
            return;
        }
        if stocks.is_empty() {
            ui.weak(tr("Add to Film Favorites"));
        } else {
            let max_height = (ui.available_height() - 286.0).clamp(72.0, 196.0);
            egui::ScrollArea::vertical().id_salt("film-favorites").min_scrolled_height(64.0).max_height(max_height).show_palette(ui, |ui| {
                self.tiles(ui, "favorites", &stocks, max_height < 100.0);
            });
        }
    }

    fn library(&mut self, ui: &mut Ui) {
        let changed = ui
            .horizontal(|ui| {
                let width = (ui.available_width() - 64.0 - ui.spacing().item_spacing.x).max(1.0);
                let id = ui.make_persistent_id("film-search");
                let input = ui.add(egui::TextEdit::singleline(&mut self.catalog.search).id(id).hint_text(tl!("Search…")).desired_width(width));
                self.geometry.search = visible(ui, input.rect);
                // egui drops keyboard focus at the start of an Escape frame.
                let clear = (input.has_focus() || input.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                if clear {
                    self.catalog.search.clear();
                    input.surrender_focus();
                }
                let none = FilmSimulation::None;
                let active = self.params.film_simulation == none;
                let response = ui.add_sized([64.0, 24.0], egui::Button::selectable(active, tr(none.label())).truncate());
                if response.clicked() && !active {
                    self.params.film_simulation = none;
                    *self.dirty = true;
                }
                self.geometry
                    .options
                    .insert(0, StockRow { group: "none", stock: none, label: visible(ui, response.rect), thumbnail: None, star: None, favorite: false });
                input.changed() || clear
            })
            .inner;
        let query = self.catalog.search.trim().to_lowercase();
        let mut list = egui::ScrollArea::vertical().id_salt("camera-raw-film-catalog").min_scrolled_height(92.0);
        if changed {
            self.catalog.search_collapsed.fill(false);
            list = list.vertical_scroll_offset(0.0);
        }
        let compact = ui.available_height() < 130.0;
        list.show_palette(ui, |ui| {
            let mut any = false;
            for (i, (group, id, title)) in GROUPS.into_iter().enumerate() {
                let stocks: Vec<_> = FilmSimulation::STOCKS
                    .iter()
                    .copied()
                    .filter(|stock| {
                        stock.category() == Some(group)
                            && (query.is_empty() || stock.label().to_lowercase().contains(&query) || stock.id().to_lowercase().contains(&query))
                    })
                    .collect();
                if stocks.is_empty() {
                    continue;
                }
                any = true;
                let default = self.params.film_simulation.category().unwrap_or(FilmCategory::ColorNegative) == group;
                let open = if query.is_empty() { self.catalog.expanded[i + 1].unwrap_or(default) } else { !self.catalog.search_collapsed[i] };
                let open = heading(ui, self.geometry, id, tr(title), stocks.len(), open);
                if query.is_empty() {
                    self.catalog.expanded[i + 1] = Some(open);
                } else {
                    self.catalog.search_collapsed[i] = !open;
                }
                if open {
                    self.tiles(ui, id, &stocks, compact);
                }
            }
            if !any {
                ui.label(tr("No matching film stocks"));
            }
        });
    }
}

pub(super) fn panel(ui: &mut Ui, params: &mut CameraRaw, dirty: &mut bool, catalog: &mut Catalog, geometry: &mut Geometry, thumbs: &mut Frame<'_>) {
    let reveal_selected = catalog.expanded[1].is_none();
    let mut grid = Grid { params, dirty, catalog, geometry, thumbs, reveal_selected };
    grid.favorites(ui);
    let controls = |ui: &mut Ui| {
        if ui.available_height() >= 300.0 {
            widgets::section_label(ui, tr("Fotufilm color and tone profiles"));
        }
        ui.label(tr(grid.params.film_simulation.label()));
        ui.add_enabled_ui(grid.params.film_simulation != FilmSimulation::None, |ui| {
            let amount = slider_with_reset(ui, grid.dirty, "Amount", &mut grid.params.film_simulation_amount, 0.0..=100.0, None, 100.0);
            grid.geometry.sliders.push(("filmSimulationAmount", visible(ui, amount.rect)));
        });
        adjustments(ui, grid.params, grid.dirty, grid.geometry);
    };
    // Even with both favorites and tuning expanded, keep one row available to browse.
    if ui.available_height() < 274.0 {
        let limit = (ui.available_height() - 134.0).max(54.0);
        egui::ScrollArea::vertical().id_salt("film-controls").min_scrolled_height(54.0).max_height(limit).show_palette(ui, controls);
    } else {
        let mut controls = controls;
        controls(ui);
    }
    grid.library(ui);
}
