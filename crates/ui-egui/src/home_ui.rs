//! Home screen: local recent-document previews, with no UI-thread file I/O.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui::emath::GuiRounding as _;
use egui::{Color32, Rect, Sense, TextureHandle, pos2, vec2};

use crate::{PhotocraftApp, RecentThumbnail, theme::Tokens};

const RECENT_LIMIT: usize = 100;
const VISIBLE_LIMIT: usize = 20;
const GAP: f32 = 16.0;
const CAPTION_HEIGHT: f32 = 28.0;
const MIN_PREVIEW_SIDE: f32 = 112.0;
const MAX_PREVIEW_SIDE: f32 = 248.0;
const RECHECK_SECONDS: f64 = 5.0;

struct Pending {
    path: String,
    receiver: Receiver<RecentThumbnail>,
    invalidated: bool,
}

struct Preview {
    texture: TextureHandle,
    has_alpha: bool,
}

struct Cached {
    missing: bool,
    preview: Option<Preview>,
    checked_at: f64,
}

/// At most the recent-list limit of completed previews and one request. Failures are cached too:
/// neither a missing file nor an unsupported format is retried every frame.
#[derive(Default)]
pub(crate) struct HomeState {
    cache: HashMap<String, Cached>,
    checker: Option<TextureHandle>,
    pending: Option<Pending>,
    last_frame: Option<u64>,
}

impl HomeState {
    pub(crate) fn invalidate(&mut self, path: &str) {
        self.cache.remove(path);
        if let Some(pending) = &mut self.pending
            && pending.path == path
        {
            pending.invalidated = true;
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: u64, recent: &[String], limit: usize, service: Option<&crate::RecentThumbnailFn>) {
        // A document was shown between Home frames. Recheck the service once;
        // its path/mtime/length cache determines whether pixels need rebuilding.
        if self.last_frame.is_some_and(|previous| frame > previous.saturating_add(1)) {
            self.cache.clear();
            if let Some(pending) = &mut self.pending {
                pending.invalidated = true;
            }
        }
        self.last_frame = Some(frame);
        self.cache.retain(|path, _| recent.contains(path));
        let now = ctx.input(|input| input.time);
        while let Some(pending) = &self.pending {
            let image = match pending.receiver.try_recv() {
                Ok(image) => Some(image),
                Err(TryRecvError::Disconnected) => Some(RecentThumbnail::Available(None)),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(image) = image {
                let path = pending.path.clone();
                let keep = !pending.invalidated && recent.contains(&path);
                let loading = matches!(image, RecentThumbnail::Loading);
                if !loading {
                    self.pending = None;
                }
                if keep {
                    let (missing, image) = match image {
                        RecentThumbnail::Missing => (true, None),
                        RecentThumbnail::Loading => (false, None),
                        RecentThumbnail::Available(image) => (false, image),
                    };
                    let preview = image.filter(valid_image).map(|image| {
                        let has_alpha = image.pixels.iter().any(|pixel| pixel.a() < 255);
                        if has_alpha && self.checker.is_none() {
                            let (light, dark) = (Color32::from_gray(250), Color32::from_gray(214));
                            let tile = egui::ColorImage::new([2, 2], vec![light, dark, dark, light]);
                            self.checker = Some(ctx.load_texture("home-transparency", tile, egui::TextureOptions::NEAREST_REPEAT));
                        }
                        Preview { texture: ctx.load_texture("home-recent-preview", image, egui::TextureOptions::LINEAR), has_alpha }
                    });
                    if loading {
                        // A valid file is already clickable while its thumbnail is built.
                        // A refresh retains its old image until the replacement arrives.
                        let entry = self.cache.entry(path).or_insert(Cached { missing: false, preview: None, checked_at: now });
                        entry.missing = false;
                    } else {
                        self.cache.insert(path, Cached { missing, preview, checked_at: now });
                    }
                }
            } else {
                break;
            }
        }
        if self.pending.is_none()
            && let Some(service) = service
        {
            let mut slots = limit;
            let mut deadline = f64::INFINITY;
            let mut expired = None;
            let mut unknown = None;
            // Inspect the same prefix used for layout, walking past known
            // missing slots to backfill with later files.
            for path in recent {
                if slots == 0 {
                    break;
                }
                match self.cache.get(path) {
                    Some(entry) => {
                        let recheck_at = entry.checked_at + RECHECK_SECONDS;
                        if now >= recheck_at {
                            expired.get_or_insert(path);
                        } else {
                            deadline = deadline.min(recheck_at);
                        }
                        slots -= usize::from(!entry.missing);
                    }
                    None => {
                        unknown = Some(path);
                        break;
                    }
                }
            }
            if let Some(path) = unknown.or(expired) {
                self.pending = Some(Pending { path: path.clone(), receiver: service(path), invalidated: false });
            } else if deadline.is_finite() {
                ctx.request_repaint_after(Duration::from_secs_f64(deadline - now));
            }
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(24));
        }
    }

    fn is_missing(&self, path: &str) -> bool {
        self.cache.get(path).is_some_and(|entry| entry.missing)
    }
}

fn valid_image(image: &egui::ColorImage) -> bool {
    let [width, height] = image.size;
    width > 0 && height > 0 && width <= 1024 && height <= 1024 && width.checked_mul(height) == Some(image.pixels.len())
}

fn columns(width: f32) -> usize {
    // Add a fifth column on wide workspaces while retaining the compact breakpoints.
    if width >= 5.0 * 216.0 + 4.0 * GAP { 5 } else { (((width + GAP) / (168.0 + GAP)).floor() as usize).clamp(1, 4) }
}

pub(crate) fn drop_hint(is_wayland: bool) -> &'static str {
    if is_wayland { tl!("Use File › Open to open an image.") } else { tl!("Drop an image or PSD anywhere to open it.") }
}

fn actions(app: &mut PhotocraftApp, ui: &mut egui::Ui, compact: bool) {
    let t = Tokens::get(ui.ctx());
    ui.label(
        egui::RichText::new(photocraft_engine::build_info::CUSTOM_PRODUCT_NAME).font(crate::theme::semibold(if compact { 26.0 } else { 30.0 })).color(t.text),
    );
    ui.add_space(if compact { 8.0 } else { 16.0 });
    let new_label = if compact { tl!("New document…").to_string() } else { crate::shortcuts::command_label(app, "New document…", "file.new") };
    let open_label = if compact { tl!("Open…").to_string() } else { crate::shortcuts::command_label(app, "Open…", "file.open") };
    let mut buttons = |ui: &mut egui::Ui| {
        let width = if compact { ((ui.available_width() - 12.0) / 2.0).max(80.0) } else { ui.available_width().min(208.0) };
        if crate::widgets::primary_button(ui, &new_label, width).clicked() {
            app.ui.open_dialog(crate::state::DialogKind::NewDocument, crate::state::UiState::new_document_fields());
        }
        if !compact {
            ui.add_space(8.0);
        }
        if crate::widgets::secondary_button(ui, &open_label, width).clicked() {
            app.open_dialog_file();
        }
    };
    if compact {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            buttons(ui);
        });
    } else {
        buttons(ui);
        ui.add_space(18.0);
        ui.label(egui::RichText::new(tl!("Create a new document or open an existing file.")).size(12.5).color(t.text_dim));
    }
}

fn card(app: &PhotocraftApp, ui: &mut egui::Ui, path: &str, side: f32) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(side, side + CAPTION_HEIGHT), Sense::click());
    let ppp = ui.pixels_per_point();
    let preview = Rect::from_min_size(rect.min.round_to_pixels(ppp), egui::Vec2::splat(side.round_to_pixels(ppp))).round_to_pixels(ppp);
    let painter = ui.painter_at(rect.union(preview));
    painter.rect_filled(preview, t.radius_sm, t.field);
    if let Some(Preview { texture, has_alpha }) = app.home.cache.get(path).and_then(|entry| entry.preview.as_ref()) {
        let size = texture.size_vec2();
        let short_side = size.x.min(size.y);
        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(short_side / size.x, short_side / size.y));
        let surface = egui::epaint::RectShape::filled(preview, t.radius_sm, Color32::WHITE);
        // Use one pixel-aligned outline for the checker, image and scissor. The
        // texture coordinates crop the image without adding empty bands.
        let image_painter = painter.with_clip_rect(preview);
        if *has_alpha && let Some(tile) = &app.home.checker {
            let checker_uv = Rect::from_min_size(egui::Pos2::ZERO, preview.size() / 12.0);
            image_painter.add(surface.clone().with_texture(tile.id(), checker_uv));
        }
        image_painter.add(surface.with_texture(texture.id(), uv));
    } else {
        crate::icons::paint(ui, preview, "image", 28.0, t.text_faint);
    }
    let name = crate::file_open::display_name(path);
    let galley = crate::tab_strip::elided(ui, &name, egui::FontId::proportional(12.5), t.text, side);
    let caption = pos2(rect.center().x - galley.size().x / 2.0, preview.bottom() + 6.0);
    painter.galley(caption, galley, t.text);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    response.on_hover_text(path).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn recent_grid(app: &mut PhotocraftApp, ui: &mut egui::Ui, recent: &[String]) {
    let t = Tokens::get(ui.ctx());
    let bounds = ui.available_rect_before_wrap();
    let count = columns(bounds.width());
    let title = ui.fonts_mut(|fonts| fonts.layout_no_wrap(tl!("Recent").into(), crate::theme::semibold(17.0), t.text));
    let top = bounds.top() + title.size().y + ui.spacing().item_spacing.y + 12.0;
    let height = (bounds.bottom() - top).max(0.0);
    // Keep Home on one screen. Size squares to fit the complete rows and let
    // File › Open Recent reach older entries or entries that don't fit.
    let max_rows = (((height + GAP) / (MIN_PREVIEW_SIDE + CAPTION_HEIGHT + GAP)).floor() as usize).min(5);
    let limit = (max_rows * count).min(VISIBLE_LIMIT);
    app.home.update(ui.ctx(), app.frame, recent, limit, app.services.request_recent_thumbnail.as_ref());
    let visible: Vec<_> = recent
        .iter()
        .filter(|path| app.services.request_recent_thumbnail.is_none() || app.home.cache.get(*path).is_some_and(|entry| !entry.missing))
        .take(limit)
        .collect();
    let rows = visible.len().div_ceil(count);
    let column_gaps = GAP * (count - 1) as f32;
    let mut side = ((bounds.width() - column_gaps) / count as f32).clamp(0.0, MAX_PREVIEW_SIDE);
    if rows > 0 {
        side = side.min((height + GAP) / rows as f32 - GAP - CAPTION_HEIGHT);
    }
    let grid_width = side * count as f32 + column_gaps;
    let left = bounds.left() + ((bounds.width() - grid_width) / 2.0).max(0.0);
    let mut heading = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, bounds.top()), bounds.max)));
    heading.label(title);
    if recent.iter().all(|path| app.home.is_missing(path)) {
        heading.label(egui::RichText::new(tl!("Create a new document or open an existing file.")).color(t.text_dim));
        return;
    }
    let card_h = side + CAPTION_HEIGHT;
    let mut open = None;
    for (index, path) in visible.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left + (index % count) as f32 * (side + GAP), top + (index / count) as f32 * (card_h + GAP)), vec2(side, card_h));
        let mut cell = ui.new_child(egui::UiBuilder::new().id_salt(index).max_rect(rect));
        if card(app, &mut cell, path, side) {
            open = Some((*path).clone());
        }
    }
    if let Some(path) = open
        && let Err(error) = app.open_path(&path)
    {
        app.open_failed(&crate::file_open::display_name(&path), &error);
    }
}

pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let recent: Vec<String> = if cfg!(target_arch = "wasm32") { Vec::new() } else { app.ui.recent_files.iter().take(RECENT_LIMIT).cloned().collect() };
    let area = ui.available_rect_before_wrap().shrink2(vec2(24.0, 18.0));
    let compact = area.width() < 720.0;
    let inset = ((area.width() - 960.0) * 0.1).clamp(0.0, 160.0);
    let body_width = (area.width() - inset * 2.0).min(1760.0);
    let left = area.center().x - body_width / 2.0;
    let footer_top = (area.bottom() - 64.0).max(area.top());
    let bottom = (footer_top - 44.0).max(area.top());
    let top = (area.top() + if compact { 12.0 } else { (area.height() * 0.08).clamp(24.0, 104.0) }).min(bottom);
    let body = Rect::from_min_max(pos2(left, top), pos2(left + body_width, bottom));
    let mut main = ui.new_child(egui::UiBuilder::new().id_salt("home-body").max_rect(body));
    main.set_clip_rect(main.clip_rect().intersect(body));
    if compact {
        actions(app, &mut main, true);
        main.add_space(24.0);
        recent_grid(app, &mut main, &recent);
    } else {
        let actions_rect = Rect::from_min_max(body.min, pos2(body.left() + 208.0, body.bottom()));
        let mut sidebar = main.new_child(egui::UiBuilder::new().max_rect(actions_rect));
        actions(app, &mut sidebar, false);
        let grid = Rect::from_min_max(pos2(actions_rect.right() + 32.0, body.top()), body.max);
        let mut content = main.new_child(egui::UiBuilder::new().max_rect(grid));
        recent_grid(app, &mut content, &recent);
    }
    let mut hint = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, bottom + 10.0), pos2(left + body_width, footer_top))));
    hint.label(egui::RichText::new(drop_hint(app.services.is_wayland)).size(12.0).color(Tokens::get(ui.ctx()).text_faint));
    let mut footer = ui.new_child(egui::UiBuilder::new().id_salt("home-footer").max_rect(Rect::from_min_max(pos2(area.left(), footer_top), area.max)));
    crate::welcome_links::show(&mut footer);
}

#[cfg(test)]
#[path = "home_ui_tests_v70.rs"]
mod tests;
