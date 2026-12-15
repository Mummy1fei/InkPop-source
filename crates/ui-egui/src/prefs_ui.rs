//! Edit › Preferences, Keyboard Shortcuts and Menus, Color Settings and the rest of the Edit
//! menu's dialogs, plus the shell side of preferences: loading and saving them through
//! [`crate::Services`], applying the interface theme, autosave and crash recovery, and the
//! history log.
//!
//! The values live in the engine ([`photocraft_engine::prefs::Preferences`], so agents read and
//! change them with `prefs.get` / `prefs.set`); this module only edits a working copy in a dialog
//! and commits it with those commands on Apply or OK.

use std::collections::{BTreeMap, HashMap};

use egui::{Color32, RichText, Sense, vec2};
use photocraft_doc::DocId;
use photocraft_engine::prefs::view::ViewSettings;
use photocraft_engine::prefs::{self, SECTIONS, Theme};
use photocraft_engine::snap::{SnapLine, SnapTargets};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::state::DialogKind;
use crate::theme::palette::ScrollAreaPaletteExt;
use crate::theme::{ThemeKind, Tokens};

#[cfg(test)]
#[path = "prefs_capabilities_v78/tests.rs"]
mod capabilities_tests_v78;

/// Shell runtime state for preferences, autosave and snapping (not serialised).
#[derive(Default)]
pub struct Runtime {
    loaded: bool,
    /// Preferences revision last written to storage (or loaded from it).
    saved_rev: u64,
    saved_content_rev: u64,
    /// This instance's preferences as of `saved_rev`: the base of the three-way merge on save.
    saved_value: Option<Value>,
    save_retry: SaveRetry,
    theme_pref: Option<Theme>,
    view_settings: ViewSettings,
    next_autosave_ms: f64,
    autosaved: HashMap<DocId, u64>,
    log_len: usize,
    /// Snapping state of the drag in progress (see `snap_ui`).
    pub(crate) snap: Option<crate::snap_ui::ActiveSnap>,
    pub(crate) snap_lines: Vec<SnapLine>,
    pub(crate) guide_targets: Option<((DocId, u64), SnapTargets)>,
    /// Checkerboard colours the cached CPU checker texture was built with.
    pub(crate) checker_key: Option<[[u8; 3]; 2]>,
    /// Style last sent to the GPU canvas.
    pub(crate) gpu_style: Option<crate::gpu_canvas::CanvasStyle>,
}

/// The GPU canvas colours from Preferences › Transparency & Gamut.
pub fn canvas_style(app: &PhotocraftApp) -> crate::gpu_canvas::CanvasStyle {
    let t = &app.session.prefs().transparency_and_gamut;
    let [l, d] = t.colors();
    let f = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    let g = prefs::parse_hex(&t.gamut_warning_color).unwrap_or([128; 3]);
    crate::gpu_canvas::CanvasStyle {
        checker_square: t.square().unwrap_or(0.0),
        checker_light: f(l),
        checker_dark: f(d),
        gamut_color: f(g),
        gamut_opacity: t.gamut_warning_opacity as f32 / 100.0,
    }
}

/// Pasteboard colour from Preferences › Interface (`None` = the theme's default canvas).
pub fn pasteboard_color(app: &PhotocraftApp) -> Option<Color32> {
    use prefs::CanvasColor;
    let i = &app.session.prefs().interface;
    if app.ui.theme == ThemeKind::StudioLight
        && let Some(rgb) = i.studio_light_colors.colors.get(&prefs::palette::ColorSlot::Canvas)
    {
        let [r, g, b] = rgb.rgb();
        return Some(Color32::from_rgb(r, g, b));
    }
    Some(match i.canvas_color {
        CanvasColor::Default => return None,
        CanvasColor::Black => Color32::BLACK,
        CanvasColor::DarkGray => Color32::from_gray(40),
        CanvasColor::MediumGray => Color32::from_gray(83),
        CanvasColor::LightGray => Color32::from_gray(184),
        CanvasColor::Custom => color_of(&i.canvas_custom_color),
    })
}

fn theme_kind(t: Theme) -> ThemeKind {
    match t {
        Theme::Pro => ThemeKind::Pro,
        Theme::ProMedium => ThemeKind::ProMedium,
        Theme::Studio => ThemeKind::Studio,
        Theme::StudioLight => ThemeKind::StudioLight,
        Theme::Classic => ThemeKind::Classic,
    }
}

fn theme_pref(k: ThemeKind) -> Theme {
    match k {
        ThemeKind::Pro => Theme::Pro,
        ThemeKind::ProMedium => Theme::ProMedium,
        ThemeKind::Studio => Theme::Studio,
        ThemeKind::StudioLight => Theme::StudioLight,
        ThemeKind::Classic => Theme::Classic,
    }
}

// ------------------------------------------------------------------ lifecycle

/// Load saved preferences (once) and recover autosaved documents. Called when the app is
/// created.
pub fn load(app: &mut PhotocraftApp) {
    if app.prefs_rt.loaded {
        return;
    }
    app.prefs_rt.loaded = true;
    if let Some(text) = app.services.load_prefs.as_mut().and_then(|f| f())
        && let Err(e) = app.session.load_prefs_json(&text)
    {
        app.ui.status = format!("Preferences were reset: {e}");
    }
    if let Some(text) = app.services.load_workspace.as_mut().and_then(|f| f())
        && let Ok(layout) = serde_json::from_str::<Value>(&text)
        && layout.is_object()
    {
        app.session.prefs.set_panel_layout(layout);
    }
    // Saved dock indices already use the saved theme's tab order. Establish that theme
    // before restoring them, so first-frame sync does not remap them a second time.
    app.ui.theme = theme_kind(app.session.prefs().interface.theme);
    crate::dock::restore(app);
    sync_view_settings(app);
    app.sync_recent();
    crate::tool_brush_persistence::load(app);
    crate::sampling_ui::load(app);
    app.prefs_rt.saved_rev = app.session.prefs.rev();
    app.prefs_rt.saved_content_rev = app.session.prefs.content_rev();
    app.prefs_rt.saved_value = Some(app.session.prefs_value());
    // Record the loaded baseline first: the one-time migration must be a real edit so
    // ordinary persistence writes the newly effective pixel-placement default to disk.
    // Version 0 was an unused hidden true flag, not an intentional smart-object choice.
    if app.session.prefs().general.place_mode_version == 0 {
        app.session.prefs.edit(|p| {
            p.general.always_create_smart_objects_when_placing = false;
            p.general.place_mode_version = 1;
        });
    }
    if app.session.prefs().file_handling.recover_on_launch
        && let Some(recover) = app.services.recover.as_mut()
    {
        let docs = recover();
        let n = docs.len();
        for r in docs {
            app.session.add_document(r.doc, r.path);
            // Recovered documents are unsaved.
            let Some(st) = app.session.active_mut() else { continue };
            st.saved_revision = 0;
            // Their entry already holds this revision: it stays until a newer autosave replaces
            // it or the document is saved or closed (see `autosave`).
            let (id, revision) = (st.doc.id, st.revision);
            app.prefs_rt.autosaved.insert(id, revision);
            if let Some(adopt) = app.services.adopt_autosave.as_mut() {
                adopt(id.0, &r.key);
            }
        }
        if n > 0 {
            app.sync_views();
            app.ui.status = format!("Recovered {n} document{}", if n == 1 { "" } else { "s" });
        }
    }
}

/// Apply a loaded or edited preference to the live menu and canvas.
pub(crate) fn sync_view_settings(app: &mut PhotocraftApp) {
    let settings = app.session.prefs().view_settings;
    if settings != app.prefs_rt.view_settings {
        app.ui.view.extras = settings.extras;
        app.ui.view.show = settings.show;
        app.ui.view.snap_to = settings.snap_to;
        app.ui.extras = settings.overlays;
        app.prefs_rt.view_settings = settings;
    }
}

/// Store an explicit View change via the same revision and merge path as other preferences.
pub(crate) fn remember_view_settings(app: &mut PhotocraftApp) {
    let settings = ViewSettings { extras: app.ui.view.extras, show: app.ui.view.show, snap_to: app.ui.view.snap_to, overlays: app.ui.extras };
    if settings != app.session.prefs().view_settings {
        app.session.prefs.edit(|p| p.view_settings = settings);
    }
    app.prefs_rt.view_settings = settings;
}

/// Attach the brush preset store once its background load finishes, and surface write
/// failures in the status bar.
fn presets_store(app: &mut PhotocraftApp) {
    if let Some(rx) = &app.services.preset_store {
        match rx.try_recv() {
            Ok(opened) => {
                app.services.preset_store = None;
                let warnings = app.session.attach_preset_store(opened);
                if let Some(w) = warnings.first() {
                    app.ui.status = if warnings.len() == 1 { w.clone() } else { format!("{w} (+{} more brush preset warnings)", warnings.len() - 1) };
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => app.services.preset_store = None,
        }
    }
    if let Some(w) = app.session.preset_store.as_mut().map(|s| s.take_warnings()).and_then(|w| w.into_iter().next()) {
        app.ui.status = w;
    }
}

/// Resolve an absolute pixels-per-point preference without multiplying the OS DPI twice.
/// Monitor dimensions are physical pixels, independent of window size and UI zoom.
fn display_scale(pref: prefs::UiScale, native: Option<f32>, monitor_px: Option<egui::Vec2>) -> f32 {
    let native = native.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    match pref {
        prefs::UiScale::Auto => {
            // Keep room for the working area on QHD screens, including portrait and ultrawide.
            // Use OS DPI when the integration cannot report the desktop monitor dimensions.
            match monitor_px.filter(|s| s.is_finite() && s.x > 0.0 && s.y > 0.0).map(|s| s.x.min(s.y)) {
                Some(s) if s >= 2880.0 => 2.0,
                Some(s) if s >= 2160.0 => 1.5,
                Some(s) if s >= 1800.0 => 1.25,
                Some(_) => 1.0,
                None => native,
            }
        }
        fixed => fixed.name().parse::<f32>().map_or(1.0, |pct| pct / 100.0),
    }
}

fn physical_monitor_size(viewport: &egui::ViewportInfo, zoom: f32) -> Option<egui::Vec2> {
    let native = viewport.native_pixels_per_point.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    viewport.monitor_size.map(|s| s * (native * zoom))
}

const DISPLAY_SCALE_INPUT: &str = "display-scale-input";

/// Native monitor geometry comes from before egui applies a pending UI zoom. Capture
/// physical pixels in the same coordinate system used by the backend to report the size.
pub(crate) fn observe_display_scale_input(ctx: &egui::Context, raw: &egui::RawInput) {
    if raw.viewport_id == egui::ViewportId::ROOT {
        let sample = physical_monitor_size(raw.viewport(), ctx.zoom_factor());
        ctx.data_mut(|data| data.insert_temp(egui::Id::new(DISPLAY_SCALE_INPUT), sample));
    }
}

fn sync_display_scale(app: &PhotocraftApp, ctx: &egui::Context) {
    let native = ctx.native_pixels_per_point();
    let native_scale = native.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    let zoom = ctx.zoom_factor();
    let monitor_px = ctx
        .data(|data| data.get_temp::<Option<egui::Vec2>>(egui::Id::new(DISPLAY_SCALE_INPUT)))
        .unwrap_or_else(|| ctx.input(|i| physical_monitor_size(i.viewport(), zoom)));
    let scale = display_scale(app.session.prefs().interface.ui_scale, native, monitor_px);
    ctx.set_zoom_factor(scale / native_scale);
}

/// Interface › Show Tooltips and Tools › Show Tooltips (either one off hides them): egui never
/// shows a tooltip whose delay is infinite. Re-checked every frame because a theme change
/// rebuilds the style; that's one style read, and a write only when it differs.
fn sync_tooltips(app: &PhotocraftApp, ctx: &egui::Context) {
    let p = app.session.prefs();
    let delay = if p.interface.show_tooltips && p.tools.show_tooltips { crate::theme::TOOLTIP_DELAY } else { f32::INFINITY };
    if ctx.global_style().interaction.tooltip_delay != delay {
        ctx.global_style_mut(|s| s.interaction.tooltip_delay = delay);
    }
}

/// Per-frame upkeep: theme sync, persistence, autosave and the history log.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.prefs_rt.loaded {
        load(app);
    }
    sync_view_settings(app);
    sync_display_scale(app, ctx);
    // Interface theme: a preference change applies to the UI; a theme picked from the Window
    // menu is stored as the preference.
    let pref = app.session.prefs().interface.theme;
    if app.prefs_rt.theme_pref != Some(pref) {
        app.prefs_rt.theme_pref = Some(pref);
        if app.ui.theme != theme_kind(pref) {
            app.set_theme(ctx, theme_kind(pref));
        }
    } else if theme_pref(app.ui.theme) != pref {
        let t = theme_pref(app.ui.theme);
        app.session.prefs.edit(|p| p.interface.theme = t);
        app.prefs_rt.theme_pref = Some(t);
    }
    crate::theme::palette::apply(ctx, app.ui.theme, &app.session.prefs().interface.studio_light_colors);
    crate::theme::set_ui_font_size(ctx, app.session.prefs().interface.ui_font_size);
    presets_store(app);
    if let Some(wait) = crate::tool_brush_persistence::persist(app, ctx.input(|i| i.time), false) {
        ctx.request_repaint_after(std::time::Duration::try_from_secs_f64(wait).unwrap_or_default());
    }
    sync_tooltips(app, ctx);
    app.sync_recent();
    if let Some(wait) = persist(app, ctx.input(|i| i.time)) {
        ctx.request_repaint_after(std::time::Duration::try_from_secs_f64(wait).unwrap_or_default());
    }
    let style = canvas_style(app);
    if let Some(gpu) = app.gpu.as_ref()
        && app.prefs_rt.gpu_style != Some(style)
    {
        gpu.set_style(style);
        app.prefs_rt.gpu_style = Some(style);
    }
    autosave(app);
    history_log(app);
}

/// First retry delay after a failed preferences write, in seconds; it doubles with every further
/// failure up to [`SAVE_RETRY_MAX_S`]. A new change retries sooner, but no sooner than this.
const SAVE_RETRY_S: f64 = 2.0;
const SAVE_RETRY_MAX_S: f64 = 30.0;
/// Failed writes in a row before a notice says preferences aren't being saved.
const SAVE_NOTICE_AFTER: u32 = 3;

/// Retry state of a failed preferences write (times are egui input time, in seconds).
#[derive(Default)]
struct SaveRetry {
    failures: u32,
    /// When the next retry is due.
    at: f64,
    /// When the last write was tried, and the revision it carried.
    tried_at: f64,
    tried_rev: u64,
    /// The "not saved" notice, while it's shown.
    notice: Option<u64>,
}

/// Save changed preferences. A failed write stays pending and is retried with a backoff (a newer
/// change retries sooner); the status bar reports the first failure and a notice a persistent
/// one. Returns the seconds until the next retry while one is pending.
pub(crate) fn persist(app: &mut PhotocraftApp, now: f64) -> Option<f64> {
    let rev = app.session.prefs.rev();
    if rev == app.prefs_rt.saved_rev {
        return None;
    }
    let r = &app.prefs_rt.save_retry;
    if r.failures > 0 {
        let due = if rev == r.tried_rev { r.at } else { r.at.min(r.tried_at + SAVE_RETRY_S) };
        if now < due {
            return Some(due - now);
        }
    }
    let layout_only =
        app.services.save_workspace.is_some() && app.prefs_rt.saved_content_rev == app.session.prefs.content_rev() && app.prefs_rt.saved_value.is_some();
    let ours = if layout_only { app.session.prefs().panel_layout.clone() } else { app.session.prefs_value() };
    // A change that was undone (or set a value to what it already was) leaves nothing to write.
    let written = if layout_only {
        write_workspace_if_changed(app)
    } else {
        (if app.prefs_rt.saved_value.as_ref() == Some(&ours) { Ok(()) } else { write_prefs(app, &ours) }).and_then(|()| write_workspace_if_changed(app))
    };
    match written {
        Ok(()) => {
            app.prefs_rt.saved_rev = rev;
            app.prefs_rt.saved_content_rev = app.session.prefs.content_rev();
            if layout_only {
                if let Some(Value::Object(base)) = &mut app.prefs_rt.saved_value {
                    base.insert("panelLayout".into(), ours);
                }
            } else {
                app.prefs_rt.saved_value = Some(ours);
            }
            let r = std::mem::take(&mut app.prefs_rt.save_retry);
            if r.failures > 0 {
                app.ui.status = "Preferences saved".into();
                app.ui.status_error = false;
                if let Some(id) = r.notice {
                    crate::notices::resolve(app, id);
                }
            }
            None
        }
        Err(e) => {
            let r = &mut app.prefs_rt.save_retry;
            r.failures = r.failures.saturating_add(1);
            (r.tried_at, r.tried_rev) = (now, rev);
            let delay = (SAVE_RETRY_S * 2f64.powi(r.failures.min(16) as i32 - 1)).min(SAVE_RETRY_MAX_S);
            r.at = now + delay;
            let failures = r.failures;
            if failures == 1 {
                app.ui.status = format!("Couldn't save preferences: {e}. Retrying…");
                app.ui.status_error = true;
            } else if failures == SAVE_NOTICE_AFTER {
                let lines = vec![e, "InkPop keeps retrying; until a save succeeds, preference changes are lost when it closes.".into()];
                let id = crate::notices::post(app, "Preferences can't be saved", lines, true, None);
                app.prefs_rt.save_retry.notice = Some(id);
            }
            Some(delay)
        }
    }
}

/// Keep the independent workspace current when this instance actually changed its layout.
/// Unrelated preference edits must never replace another instance's more recent workspace.
fn write_workspace_if_changed(app: &mut PhotocraftApp) -> Result<(), String> {
    let layout = &app.session.prefs().panel_layout;
    if app.prefs_rt.saved_value.as_ref().and_then(|saved| saved.get("panelLayout")) == Some(layout) {
        return Ok(());
    }
    let Some(save) = app.services.save_workspace.as_mut() else { return Ok(()) };
    let text = serde_json::to_string(layout).map_err(|e| e.to_string())?;
    save(&text)
}

/// Write `ours` over the stored preferences, keeping what another instance (a second browser
/// tab, another app window) changed there since this one last loaded or saved them.
fn write_prefs(app: &mut PhotocraftApp, ours: &Value) -> Result<(), String> {
    let Some(save) = app.services.save_prefs.as_mut() else { return Ok(()) };
    let stored = app.services.load_prefs.as_mut().and_then(|load| load()).and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let text = match (stored, &app.prefs_rt.saved_value) {
        (Some(mut theirs @ Value::Object(_)), Some(base)) => {
            // Load already normalized the old hidden placeholder default. Normalize the
            // on-disk merge target too: otherwise an unchanged version=2 in `base` would
            // leave version=1 on disk and erase a newly enabled placeholder on restart.
            // A newer instance's intentional version-2 choice passes through untouched.
            if ours.get("version").and_then(Value::as_u64) == Some(2) && theirs.get("version").is_none_or(|v| v.as_u64() == Some(1)) {
                if let Some(obj) = theirs.get_mut("type").and_then(Value::as_object_mut) {
                    obj.insert("fillNewTypeLayersWithPlaceholder".into(), json!(false));
                }
                theirs["version"] = json!(2);
            }
            merge_changes(base, ours, &mut theirs);
            serde_json::to_string_pretty(&theirs)
        }
        _ => serde_json::to_string_pretty(ours),
    }
    .map_err(|e| e.to_string())?;
    save(&text)
}

/// Three-way merge of preference trees: whatever `ours` changed since `base` goes over `theirs`
/// (what storage holds now) and the rest of `theirs` is kept. Objects merge key by key; any
/// other value, arrays included, is replaced whole.
fn merge_changes(base: &Value, ours: &Value, theirs: &mut Value) {
    if ours == base {
        return;
    }
    match (base, ours, theirs) {
        (Value::Object(b), Value::Object(o), Value::Object(t)) => {
            for (k, ov) in o {
                match (b.get(k), t.get_mut(k)) {
                    (Some(bv), Some(tv)) => merge_changes(bv, ov, tv),
                    // Removed there, unchanged here: it stays removed.
                    (Some(bv), None) if bv == ov => {}
                    _ => {
                        t.insert(k.clone(), ov.clone());
                    }
                }
            }
            for k in b.keys().filter(|k| !o.contains_key(*k)) {
                t.remove(k);
            }
        }
        (_, _, theirs) => *theirs = ours.clone(),
    }
}

/// Write the preferences now, through the same merge as [`persist`], for recovery choices that
/// need the result immediately. The pending revision stays unsaved when the write fails.
pub(crate) fn save_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    let rev = app.session.prefs.rev();
    let ours = app.session.prefs_value();
    write_prefs(app, &ours)?;
    write_workspace_if_changed(app)?;
    app.prefs_rt.saved_rev = rev;
    app.prefs_rt.saved_content_rev = app.session.prefs.content_rev();
    app.prefs_rt.saved_value = Some(ours);
    if let Some(id) = std::mem::take(&mut app.prefs_rt.save_retry).notice {
        crate::notices::resolve(app, id);
    }
    Ok(())
}

/// Background autosave of documents with unsaved changes every N minutes (File Handling).
fn autosave(app: &mut PhotocraftApp) {
    let fh = &app.session.prefs().file_handling;
    let (on, minutes) = (fh.autosave, fh.autosave_minutes.max(1));
    if app.services.autosave.is_none() {
        return;
    }
    let now = crate::gpu_canvas::now_ms();
    // Saved or closed documents drop their recovery data.
    let live: HashMap<DocId, bool> = app.session.documents().iter().map(|d| (d.doc.id, d.is_dirty())).collect();
    let stale: Vec<DocId> = app.prefs_rt.autosaved.keys().filter(|id| live.get(id) != Some(&true)).copied().collect();
    for id in stale {
        app.prefs_rt.autosaved.remove(&id);
        if let Some(d) = app.services.discard_autosave.as_mut() {
            d(id.0);
        }
    }
    if !on {
        return;
    }
    let interval = minutes as f64 * 60_000.0;
    if app.prefs_rt.next_autosave_ms == 0.0 || app.prefs_rt.next_autosave_ms > now + interval {
        app.prefs_rt.next_autosave_ms = now + interval;
        return;
    }
    if now < app.prefs_rt.next_autosave_ms {
        return;
    }
    app.prefs_rt.next_autosave_ms = now + interval;
    let jobs: Vec<_> = app
        .session
        .documents()
        .iter()
        .filter(|d| d.is_dirty() && app.prefs_rt.autosaved.get(&d.doc.id) != Some(&d.revision))
        .map(|d| (d.doc.clone(), d.revision, d.path.clone()))
        .collect();
    for (doc, rev, path) in jobs {
        if let Some(save) = app.services.autosave.as_mut() {
            match save(&doc, rev, path.as_deref()) {
                Ok(()) => {
                    app.prefs_rt.autosaved.insert(doc.id, rev);
                }
                Err(e) => app.ui.status = format!("Autosave failed: {e}"),
            }
        }
    }
}

/// Force the autosave timer to fire on the next tick (tests, `prefs` changes).
pub fn autosave_now(app: &mut PhotocraftApp) {
    app.prefs_rt.next_autosave_ms = f64::MIN_POSITIVE;
}

/// History Log preference: append executed commands to a text file.
fn history_log(app: &mut PhotocraftApp) {
    let n = app.session.journal.len();
    if n <= app.prefs_rt.log_len {
        app.prefs_rt.log_len = n;
        return;
    }
    let hl = app.session.prefs().history_log.clone();
    let start = app.prefs_rt.log_len;
    app.prefs_rt.log_len = n;
    if !hl.enabled || hl.file_path.is_empty() || hl.destination == prefs::LogDestination::Metadata {
        return;
    }
    let Some(append) = app.services.append_text.as_mut() else { return };
    let mut text = String::new();
    for (id, params) in &app.session.journal[start..] {
        let label = photocraft_engine::commands::find(id).map_or(id.as_str(), |c| c.label).trim_end_matches('…');
        match hl.detail {
            prefs::LogDetail::SessionsOnly => {
                if matches!(id.as_str(), "file.new" | "file.open" | "file.close" | "file.openAs") {
                    text.push_str(&format!("{label}\n"));
                }
            }
            prefs::LogDetail::Concise => text.push_str(&format!("{label}\n")),
            prefs::LogDetail::Detailed => text.push_str(&format!("{label}  {id} {params}\n")),
        }
    }
    if !text.is_empty() {
        let _ = append(&hl.file_path, &text);
    }
}

// ------------------------------------------------------------------ shortcuts

pub use crate::shortcuts::{default_shortcut, effective_shortcut};

/// Every shortcut-bearing command (engine registry plus shell commands): (id, label, menu path,
/// default shortcut), menu items first in Photoshop order.
pub fn shortcut_items(app: &PhotocraftApp) -> Vec<(String, String, Vec<String>, Option<String>)> {
    let mut out: Vec<(String, String, Vec<String>, Option<String>)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for it in crate::menus::menu_items(app) {
        if it.label == "---" || !seen.insert(it.id.clone()) {
            continue;
        }
        let default = default_shortcut(&it.id).or(it.shortcut.clone().filter(|_| !app.session.prefs().shortcuts.contains_key(&it.id)));
        // Menu labels reflect the active layer; shortcut rows name stable commands.
        let label = if it.id == "layer.createClippingMask" { "Create Clipping Mask".into() } else { it.label };
        out.push((it.id, label, it.path, default));
    }
    // Commands without a menu item: the colour and fill keys (D, X, ⌥⌫…) sit under Tools, as
    // Photoshop lists its colour keys in the Tools shortcut set, after the rest; then the held
    // temporary tools (#249).
    let tools_key = |id: &str| id.starts_with("tools.") || photocraft_engine::fill_key_cmds::IDS.contains(&id);
    let mut tools = Vec::new();
    let mut layer = Vec::new();
    for c in photocraft_engine::command_specs() {
        if seen.insert(c.id.to_string()) && (c.shortcut.is_some() || !c.menu.is_empty()) {
            let item = (c.id.to_string(), c.label.to_string(), c.menu.iter().map(|s| s.to_string()).collect::<Vec<_>>(), c.shortcut.map(Into::into));
            if c.menu.is_empty() && tools_key(c.id) {
                tools.push((item.0, item.1, vec!["Tools".to_string()], item.3));
            } else if (c.menu.is_empty() && c.id.starts_with("layer.")) || c.id == "layer.releaseClippingMask" {
                // Stamp Visible / Stamp Down (#217): no menu item in Photoshop; listed at the end
                // of the Layer section. The explicit Release command is also kept here when
                // the visible clipping menu uses one stateful Create/Release row.
                layer.push((item.0, item.1, vec!["Layer".to_string()], item.3));
            } else {
                out.push(item);
            }
        }
    }
    let at = out.iter().rposition(|i| i.2.first().map(String::as_str) == Some("Layer")).map_or(out.len(), |i| i + 1);
    out.splice(at..at, layer);
    out.extend(tools);
    for tool in crate::state::Tool::ALL {
        let id = tool.shortcut_id();
        out.push((id.clone(), tool.label().to_string(), vec!["Tools".into()], default_shortcut(&id)));
    }
    for (id, label, def) in prefs::TEMPORARY_TOOLS {
        if seen.insert(id.to_string()) {
            out.push((id.to_string(), label.to_string(), vec!["Tools".into(), "Temporary".into()], Some(def.to_string())));
        }
    }
    out
}

/// Text of a key press for the shortcut editor (`Cmd+Shift+K`), `None` for bare modifiers.
pub fn shortcut_text(key: egui::Key, m: egui::Modifiers) -> Option<String> {
    if is_modifier_key(key) {
        return None;
    }
    let mut parts = Vec::new();
    if m.command || m.mac_cmd {
        parts.push(tl!("Cmd").to_string());
    }
    if m.ctrl && !m.command {
        parts.push(tl!("Ctrl").into());
    }
    if m.alt {
        parts.push(tl!("Alt").into());
    }
    if m.shift {
        parts.push(tl!("Shift").into());
    }
    let name = match key {
        egui::Key::Equals => "=",
        egui::Key::Minus => "-",
        egui::Key::OpenBracket => "[",
        egui::Key::CloseBracket => "]",
        egui::Key::Semicolon => ";",
        egui::Key::Quote => "'",
        egui::Key::Plus => "",
        k => k.name(),
    };
    parts.push(name.to_string());
    prefs::normalize_shortcut(&parts.join("+"))
}

/// A modifier key on its own. egui reports Ctrl, Shift, Alt and ⌘ presses as key events too
/// (`ControlLeft`…), before the key pressed with them: they are never a shortcut's key, so
/// shortcut capture waits for the real key (#292: Ctrl+F was recorded as "Ctrl+ControlLeft").
pub fn is_modifier_key(key: egui::Key) -> bool {
    use egui::Key::*;
    matches!(key, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight)
}

// ------------------------------------------------------------------ menu routing

/// Shell front ends for Edit-menu commands invoked without parameters (dialogs, pickers).
/// `None` when `id` isn't handled here.
pub fn invoke(app: &mut PhotocraftApp, _ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let empty = params.as_object().is_none_or(|o| o.is_empty());
    if !empty {
        return None;
    }
    if let Some(section) = id.strip_prefix("edit.preferences.") {
        return Some(Ok(json!({"dialog": open_preferences(app, section)})));
    }
    let dialog = |d: Option<u64>| Some(d.map(|d| json!({"dialog": d})).ok_or_else(|| "not available".to_string()));
    match id {
        "edit.keyboardShortcuts" => Some(Ok(json!({"dialog": open_shortcuts(app, 0)}))),
        "edit.menus" => Some(Ok(json!({"dialog": open_shortcuts(app, 1)}))),
        "edit.toolbar" => Some(Ok(json!({"dialog": open_shortcuts(app, 2)}))),
        "edit.colorSettings" => {
            let d = crate::filter_dialog::open(app, "edit.colorSettings");
            let cur = serde_json::to_value(&app.session.color.settings).unwrap_or_default();
            // What Monitor Profile resolves to, so a fallback to sRGB is visible (#569): read the
            // displays again now, and the dialog refreshes this line as it draws.
            crate::monitor_status::read_now(app);
            let note = crate::monitor_status::note(app);
            if let Some(dm) = d.and_then(|d| app.ui.dialog_mut(d)) {
                for (k, v) in cur.as_object().into_iter().flatten() {
                    if dm.fields.contains_key(k) {
                        dm.fields.insert(k.clone(), v.clone());
                    }
                }
                dm.fields.insert("__note".into(), json!(note));
            }
            dialog(d)
        }
        "edit.fade" | "edit.findAndReplaceText" | "edit.defineBrushPreset" | "edit.defineCustomShape" | "edit.autoAlignLayers" | "edit.autoBlendLayers" => {
            if !app.session.is_enabled(id) {
                return Some(Err(photocraft_engine::commands::find(id)
                    .map_or("not available".into(), |c| format!("{} is not available right now", c.label.trim_end_matches('…')))));
            }
            let d = crate::filter_dialog::open(app, id);
            if let Some(dm) = d.and_then(|d| app.ui.dialog_mut(d)) {
                // Optional parameters the generic dialog can't express keep their defaults.
                for k in ["reference", "path"] {
                    dm.fields.remove(k);
                }
            }
            dialog(d)
        }
        "edit.contentAwareFill" => {
            if !app.session.is_enabled(id) {
                return Some(Err("Content-Aware Fill needs a selection on a pixel layer".into()));
            }
            let d = crate::filter_dialog::open(app, id);
            if let Some(dm) = d.and_then(|d| app.ui.dialog_mut(d)) {
                dm.fields.insert("__preview".into(), json!(true));
                for k in ["margin", "seed", "channel"] {
                    dm.fields.remove(k);
                }
            }
            dialog(d)
        }
        "edit.contentAwareScale" => {
            let st = app.session.active()?;
            let b = match &st.doc.selection {
                Some(s) => s.content_bounds(),
                None => st.active_layer.and_then(|l| st.doc.layer(l)).and_then(|l| l.surface()).map(|s| s.content_bounds()).unwrap_or_default(),
            };
            let d = crate::filter_dialog::open(app, id);
            if let Some(dm) = d.and_then(|d| app.ui.dialog_mut(d)) {
                dm.fields.insert("width".into(), json!(b.width()));
                dm.fields.insert("height".into(), json!(b.height()));
                dm.fields.remove("scaleX");
                dm.fields.remove("scaleY");
                dm.fields.insert("__preview".into(), json!(true));
            }
            dialog(d)
        }
        "edit.presets.presetManager" => {
            Some(Ok(json!({"dialog": open_kind(app, "presets", "Preset Manager", json!({"kind": "brushes", "selected": 0, "newName": ""}))})))
        }
        "edit.presets.exportImportPresets" => Some(Ok(
            json!({"dialog": open_kind(app, "presetsIO", "Export/Import Presets", json!({"action": "export", "brushes": true, "customShapes": true}))}),
        )),
        _ => None,
    }
}

fn open_kind(app: &mut PhotocraftApp, kind: &str, label: &str, fields: Value) -> u64 {
    let mut f = Map::new();
    f.insert("__prefsui".into(), json!(kind));
    f.insert("__label".into(), json!(label));
    if let Value::Object(m) = fields {
        f.extend(m);
    }
    app.ui.open_dialog(DialogKind::Command, f)
}

/// Is this a dialog rendered by this module?
pub fn owns(fields: &Map<String, Value>) -> bool {
    fields.contains_key("__prefsui")
}

/// Only Preferences supports applying changes without closing the dialog.
pub fn is_preferences(fields: &Map<String, Value>) -> bool {
    fields.get("__prefsui").and_then(Value::as_str) == Some("prefs")
}

fn preference_values(p: &prefs::Preferences) -> Map<String, Value> {
    let values = p.to_json();
    SECTIONS.iter().filter_map(|(id, _)| Some((id.to_string(), values.get(id)?.clone()))).collect()
}

/// Compare the editable sections, excluding settings managed outside Preferences.
pub fn preferences_changed(app: &PhotocraftApp, fields: &Map<String, Value>) -> bool {
    is_preferences(fields) && fields.get("values").and_then(Value::as_object).is_some_and(|values| *values != preference_values(app.session.prefs()))
}

/// Commit the working copy and keep the current section open. Failure leaves the draft intact.
pub fn apply(app: &mut PhotocraftApp, id: u64) -> Result<Value, String> {
    let d = app.ui.dialogs.iter().find(|d| d.id == id).ok_or_else(|| format!("no dialog {id}"))?;
    if d.kind != DialogKind::Command || !is_preferences(&d.fields) {
        return Err("Apply is only available for Preferences".into());
    }
    let fields = d.fields.clone();
    let result = confirm(app, &fields)?;
    let values = Value::Object(preference_values(app.session.prefs()));
    if let Some(d) = app.ui.dialog_mut(id) {
        // Use the validated values as the next draft, including any normalisation by prefs.set.
        d.fields.insert("values".into(), values);
    }
    Ok(result)
}

/// Max dialog width for our dialogs.
pub fn width(fields: &Map<String, Value>) -> Option<f32> {
    match fields.get("__prefsui").and_then(Value::as_str)? {
        "prefs" => Some(780.0),
        "shortcuts" => Some(720.0),
        _ => Some(460.0),
    }
}

/// Open Edit › Preferences on `section`.
pub fn open_preferences(app: &mut PhotocraftApp, section: &str) -> u64 {
    let section = if SECTIONS.iter().any(|(id, _)| *id == section) { section } else { "general" };
    let working = preference_values(app.session.prefs());
    let order = field_order(app.session.prefs(), &working);
    open_kind(app, "prefs", "Preferences", json!({"section": section, "values": working, "__order": order}))
}

/// Each section's keys in declaration order (JSON objects sort their keys; the serialised text
/// keeps the struct's order, which groups related settings like Photoshop's dialog).
fn field_order(p: &prefs::Preferences, sections: &Map<String, Value>) -> Value {
    let text = serde_json::to_string(p).unwrap_or_default();
    let mut out = Map::new();
    for (id, v) in sections {
        let Some(start) = text.find(&format!("\"{id}\":{{")) else { continue };
        let body = &text[start..];
        let end = body.find('}').unwrap_or(body.len());
        let region = &body[..end];
        let mut keys: Vec<(usize, String)> =
            v.as_object().into_iter().flatten().map(|(k, _)| (region.find(&format!("\"{k}\":")).unwrap_or(usize::MAX), k.clone())).collect();
        keys.sort();
        out.insert(id.clone(), json!(keys.into_iter().map(|(_, k)| k).collect::<Vec<_>>()));
    }
    Value::Object(out)
}

/// Open Keyboard Shortcuts and Menus on a tab (0 shortcuts, 1 menus, 2 toolbar).
pub fn open_shortcuts(app: &mut PhotocraftApp, tab: u64) -> u64 {
    let p = app.session.prefs();
    let fields = json!({
        "tab": tab,
        "filter": "",
        "overrides": p.shortcuts,
        "hidden": p.menus.hidden,
        "colors": p.menus.colors,
        "toolbarHidden": p.toolbar.hidden,
        "selected": "",
        "capture": false,
        "message": "",
    });
    open_kind(app, "shortcuts", tl!("Keyboard Shortcuts and Menus"), fields)
}

/// Open the Embedded Profile Mismatch prompt for the active document.
pub fn open_mismatch(app: &mut PhotocraftApp, report: &Value) -> u64 {
    let msg = if report.get("missing").and_then(Value::as_bool) == Some(true) {
        crate::i18n::fmt(
            tl!("The document does not have an embedded colour profile. Working space: {working}."),
            &[("working", report["working"].as_str().unwrap_or("?"))],
        )
    } else {
        crate::i18n::fmt(
            tl!("The document has an embedded colour profile that does not match the working space.\nEmbedded: {embedded}\nWorking: {working}"),
            &[("embedded", report["embedded"].as_str().unwrap_or("?")), ("working", report["working"].as_str().unwrap_or("?"))],
        )
    };
    let action = match report["action"].as_str() {
        Some("converted") => "convert",
        Some("discarded") => "discard",
        _ => "preserve",
    };
    open_kind(
        app,
        "mismatch",
        tl!("Embedded Profile Mismatch"),
        json!({"message": msg, "action": action, "applied": action, "missing": report.get("missing").is_some()}),
    )
}

// ------------------------------------------------------------------ bodies

/// Render one of our dialogs' bodies.
pub fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    match f.get("__prefsui").and_then(Value::as_str).unwrap_or("") {
        "prefs" => {
            f.insert("__gpuInfo".into(), json!(app.perf.gpu_info.lines()));
            prefs_body(app, ui, f);
        }
        "shortcuts" => shortcuts_body(app, ui, f),
        "presets" => presets_body(app, ui, f),
        "presetsIO" => presets_io_body(ui, f),
        "mismatch" => mismatch_body(ui, f),
        _ => {}
    }
}

fn humanize(key: &str) -> String {
    if key == "subjectRecognitionQuality" {
        return "Subject Recognition Quality".into();
    }
    if key == "effectCacheMb" {
        return "Effect cache (MB)".into();
    }
    let mut s = String::new();
    for (i, ch) in key.chars().enumerate() {
        if i == 0 {
            s.extend(ch.to_uppercase());
        } else if ch.is_uppercase() {
            s.push(' ');
            s.extend(ch.to_lowercase());
        } else {
            s.push(ch);
        }
    }
    s.replace("Psd", "PSD").replace("Gpu", "GPU").replace("Ui ", "UI ").replace("Mb", "(MB)").replace("Exif", "EXIF").replace("Hud", "HUD")
}

fn choice_label(v: &str) -> String {
    if v == "precise" {
        return tl!("Precise (CPU)").to_owned();
    }
    if v == "fast" {
        return tl!("Fast").to_owned();
    }
    match v {
        "cm" => "Centimeters".into(),
        "mm" => "Millimeters".into(),
        "75" | "100" | "125" | "150" | "175" | "200" | "250" | "300" => format!("{v}%"),
        "8" => "8 Bits/Channel".into(),
        "16" => "16 Bits/Channel".into(),
        "postScript" => "PostScript (72 points/inch)".into(),
        "traditional" => "Traditional (72.27 points/inch)".into(),
        "vulkan" => "Vulkan".into(),
        "dx12" => "DirectX 12".into(),
        "metal" => "Metal".into(),
        "gl" => "OpenGL".into(),
        "cpu" => "CPU (no GPU acceleration)".into(),
        v => humanize(v),
    }
}

/// An editable `#rrggbb` field beside a colour swatch (#668): typing a valid value sets the
/// colour; while it's being typed a partial value is kept, and it shows the colour otherwise.
pub(crate) fn hex_field(ui: &mut egui::Ui, key: &str, rgb: &mut [u8; 3]) {
    let id = egui::Id::new(("pref-hex", key));
    let shown = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut text).font(crate::theme::mono(11.5)).desired_width(72.0).char_limit(7));
    if r.changed()
        && let Some(c) = prefs::parse_hex(&text)
    {
        *rgb = c;
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

fn color_of(s: &str) -> Color32 {
    prefs::parse_hex(s).map_or(Color32::GRAY, |c| Color32::from_rgb(c[0], c[1], c[2]))
}

/// Use the visible client, not ScrollArea's unbounded available height, and
/// avoid depending on vertical position during native window sizing.
fn preferences_scroll_height(ui: &egui::Ui) -> f32 {
    let viewport = ui.ctx().content_rect().height();
    let room = if viewport.is_finite() && viewport > 0.0 { (viewport - 120.0).max(120.0) } else { 390.0 };
    let clip = ui.clip_rect().height();
    let bounded = if clip.is_finite() && clip > 0.0 { clip.min(room) } else { room };
    (bounded - 32.0).max(120.0)
}

/// Preferences: section list on the left, the section's settings on the right.
fn prefs_body(app: &mut PhotocraftApp, ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    let scroll_height = preferences_scroll_height(ui);
    let mut section = f.get("section").and_then(Value::as_str).unwrap_or("general").to_string();
    let mut values = f.get("values").cloned().unwrap_or(Value::Null);
    // The dialog follows the language being edited, so a change shows before OK.
    let lang = crate::i18n::Lang::from_pref(values.pointer("/interface/language").and_then(Value::as_str).unwrap_or("auto"));
    ui.horizontal_top(|ui| {
        // Section list.
        ui.vertical(|ui| {
            ui.set_width(170.0);
            for (id, title) in SECTIONS {
                let sel = section == id;
                let empty = !has_visible_fields(&values, id);
                let (rect, resp) = ui.allocate_exact_size(vec2(170.0, 22.0), Sense::click());
                if sel {
                    ui.painter().rect_filled(rect, t.radius_sm, t.row_selected);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, t.radius_sm, t.hover);
                }
                let color = if sel {
                    t.text
                } else if empty {
                    t.text_faint
                } else {
                    t.text_dim
                };
                // Translated section names can be longer than the column: elide them (the full
                // name is the tooltip) instead of drawing over the settings.
                let mut job = egui::text::LayoutJob::simple_singleline(tl!(title).to_string(), crate::theme::medium(12.5), color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 12.0);
                let galley = ui.painter().layout_job(job);
                let elided = galley.elided;
                ui.painter().galley(rect.left_center() + vec2(8.0, -galley.size().y / 2.0), galley, color);
                let resp = if elided { resp.on_hover_text(tl!(title)) } else { resp };
                if resp.clicked() {
                    section = id.to_string();
                }
            }
        });
        crate::widgets::vline(ui, 420.0);
        ui.vertical(|ui| {
            ui.set_width(540.0);
            let title = SECTIONS.iter().find(|(id, _)| *id == section).map_or("General", |(_, t)| *t);
            ui.label(RichText::new(tl!(&title)).font(crate::theme::semibold(14.0)).color(t.text));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(scroll_height).id_salt("prefs-scroll").show_palette(ui, |ui| {
                let order: Vec<String> =
                    f.get("__order").and_then(|o| o.get(&section)).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
                if !has_visible_fields(&values, &section) {
                    ui.add_space(4.0);
                    unavailable_section(ui, &section);
                } else if let Some(obj) = values.get_mut(&section).and_then(Value::as_object_mut) {
                    let mut palette_tab = f.get("__interfacePaletteTab").and_then(Value::as_bool).unwrap_or(false);
                    if section == "interface" {
                        ui.horizontal(|ui| {
                            if crate::widgets::pill_tab(ui, tl!("Interface Options"), !palette_tab).clicked() {
                                palette_tab = false;
                            }
                            if crate::widgets::pill_tab(ui, tl!("Module Colors"), palette_tab).clicked() {
                                palette_tab = true;
                            }
                        });
                        f.insert("__interfacePaletteTab".into(), json!(palette_tab));
                        ui.add_space(6.0);
                    }
                    if section == "interface" && palette_tab {
                        crate::color_palette_ui::editor(app, ui, obj, f);
                    } else {
                        section_fields(ui, &section, obj, &order, lang);
                    }
                    if section == "performance" {
                        gpu_status_rows(ui, f.get("__gpuInfo"), obj);
                    }
                    if section == "rawDefaults" {
                        ui.add_space(8.0);
                        ui.label(tl!("These defaults apply to Create Output Copy in a new Camera Raw session. The current document and stored smart filters keep their settings."));
                    }
                    ui.add_space(8.0);
                }
                if has_visible_fields(&values, &section)
                    && !(section == "interface" && f.get("__interfacePaletteTab").and_then(Value::as_bool).unwrap_or(false))
                    && crate::widgets::secondary_button(ui, tl!("Reset Section"), 110.0).clicked()
                    && let Some(def) = prefs::Preferences::default().get(&section)
                {
                    values[&section] = def;
                }
            });
        });
    });
    f.insert("section".into(), json!(section));
    f.insert("values".into(), values);
}

/// Explain the missing underlying capability rather than presenting a non-functional editor.
fn unavailable_section(ui: &mut egui::Ui, section: &str) {
    let message = match section {
        "scratchDisks" => {
            tl!("InkPop keeps image tiles in memory. Disk paging for image tiles is not implemented yet, so choosing a scratch disk would have no effect.")
        }
        "integrations" => tl!(
            "InkPop agent control is configured at launch with --control and explicit automation read/write folders. A Preferences switch cannot grant access or start the server in this session."
        ),
        _ => tl!("InkPop has no configurable options in this section yet."),
    };
    ui.label(RichText::new(message).color(Tokens::get(ui.ctx()).text_dim));
    if section == "scratchDisks" {
        ui.add_space(8.0);
        ui.label(tl!(
            "Use Performance to adjust memory usage, history states and the layer-effects cache. Autosave and recovery use the application data folder."
        ));
    }
}

/// Preferences › Performance: what the app renders with now, and a reset of the GPU backend
/// (a crashed start may have moved it to a safer choice).
fn gpu_status_rows(ui: &mut egui::Ui, info: Option<&Value>, obj: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(10.0);
    ui.label(RichText::new(tl!("Graphics")).font(crate::theme::semibold(12.5)).color(t.text));
    for line in info.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        ui.label(RichText::new(line).color(t.text_dim));
    }
    ui.add_space(4.0);
    ui.label(RichText::new(tl!("Applies at next launch.")).color(t.text_faint));
    ui.collapsing(tl!("Advanced"), |ui| {
        ui.horizontal(|ui| {
            ui.label(tl!("GPU Backend"));
            let mut current = obj.get("gpuBackend").and_then(Value::as_str).unwrap_or("auto").to_string();
            let options = prefs::choices("performance.gpuBackend").unwrap_or(&[]);
            let labels: Vec<String> = options.iter().map(|o| choice_label(o)).collect();
            let pairs: Vec<(String, &str)> = options.iter().map(|o| o.to_string()).zip(labels.iter().map(String::as_str)).collect();
            crate::widgets::dropdown(ui, "graphics-backend", &mut current, &pairs, 220.0);
            obj.insert("gpuBackend".into(), json!(current));
        });
    });
}

/// One user-facing choice; legacy flags remain compatible with older settings.
fn rendering_mode_row(ui: &mut egui::Ui, obj: &mut Map<String, Value>) {
    let mut current = rendering_mode_value(obj);
    ui.horizontal(|ui| {
        ui.label(tl!("Rendering Mode"));
        let pairs =
            vec![("auto".to_string(), tl!("Automatic (recommended)")), ("gpu".to_string(), tl!("GPU")), ("cpu".to_string(), tl!("CPU / Compatibility"))];
        let previous = current.clone();
        crate::widgets::dropdown(ui, "rendering-mode", &mut current, &pairs, 240.0);
        if current != previous {
            obj.insert("renderingMode".into(), json!(current));
            obj.insert("useGpu".into(), json!(current != "cpu"));
        }
    });
    ui.label(tl!("Automatic uses GPU acceleration when available and falls back to CPU rendering on errors."));
    ui.add_space(8.0);
}

fn rendering_mode_value(obj: &Map<String, Value>) -> String {
    obj.get("renderingMode").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
        if obj.get("useGpu").and_then(Value::as_bool) == Some(false) || obj.get("gpuBackend").and_then(Value::as_str) == Some("cpu") {
            "cpu".into()
        } else {
            "auto".into()
        }
    })
}

/// Does `section` have any setting the dialog shows (see [`prefs::HIDDEN_UNTIL_IMPLEMENTED`])?
fn has_visible_fields(values: &Value, section: &str) -> bool {
    values.get(section).and_then(Value::as_object).is_some_and(|o| o.keys().any(|k| !prefs::is_hidden(&format!("{section}.{k}"))))
}

/// Generic editor for a section's fields: checkboxes, dropdowns for choices, colour swatches,
/// number fields with the preference's range, text fields.
fn section_fields(ui: &mut egui::Ui, section: &str, obj: &mut Map<String, Value>, order: &[String], lang: crate::i18n::Lang) {
    let t = Tokens::get(ui.ctx());
    if section == "performance" {
        rendering_mode_row(ui, obj);
    }
    let mut keys: Vec<String> = order.iter().filter(|k| obj.contains_key(*k)).cloned().collect();
    keys.extend(obj.keys().filter(|k| !order.contains(k)).cloned());
    // Keep the two placement choices together even when a saved field order predates this toggle.
    if section == "general" && obj.contains_key("transformAfterPlacing") && obj.contains_key("alwaysCreateSmartObjectsWhenPlacing") {
        keys.retain(|k| k != "transformAfterPlacing");
        if let Some(index) = keys.iter().position(|k| k == "alwaysCreateSmartObjectsWhenPlacing") {
            keys.insert(index + 1, "transformAfterPlacing".into());
        }
    }
    egui::Grid::new(("prefs-grid", section)).num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
        for k in keys {
            let path = format!("{section}.{k}");
            // Settings nothing reads yet stay out of the dialog (issue #204); their stored values
            // pass through untouched.
            if path == "interface.studioLightColors"
                || prefs::is_hidden(&path)
                || (section == "performance" && matches!(k.as_str(), "useGpu" | "gpuBackend" | "renderingMode"))
            {
                continue;
            }
            let v = obj.get(&k).cloned().unwrap_or(Value::Null);
            let label =
                if path == "general.transformAfterPlacing" { tl!("Enter Free Transform after placing").to_string() } else { tl!(&humanize(&k)).to_string() };
            match &v {
                Value::Bool(b) if path == "general.alwaysCreateSmartObjectsWhenPlacing" => {
                    ui.label(RichText::new(tl!("Place external images as")).color(t.text_dim));
                    let pairs =
                        vec![("pixels".to_string(), tl!("Pixel layer (uses less memory)")), ("smart".to_string(), tl!("Smart object (editable source)"))];
                    let mut current = if *b { "smart" } else { "pixels" }.to_string();
                    crate::widgets::dropdown(ui, "place-image-mode", &mut current, &pairs, 280.0);
                    obj.insert(k, json!(current == "smart"));
                    obj.insert("placeModeVersion".into(), json!(1));
                }
                Value::Bool(b) => {
                    ui.label("");
                    let mut b = *b;
                    crate::widgets::checkbox(ui, &mut b, &label);
                    obj.insert(k, json!(b));
                }
                Value::String(s) if path == "interface.language" => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    let mut pairs: Vec<(String, &str)> = vec![("auto".into(), tl!("Auto"))];
                    pairs.extend(crate::i18n::Lang::all().map(|l| (l.code().to_string(), l.name())));
                    let mut cur = s.clone();
                    crate::widgets::dropdown(ui, &format!("pref-{path}"), &mut cur, &pairs, 220.0);
                    obj.insert(k, json!(cur));
                }
                Value::String(s) if prefs::choices(&path).is_some() => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    let opts = prefs::choices(&path).unwrap_or(&[]);
                    let labels: Vec<String> = opts.iter().map(|o| choice_label(o)).collect();
                    let pairs: Vec<(String, &str)> = opts.iter().map(|o| o.to_string()).zip(labels.iter().map(String::as_str)).collect();
                    let mut cur = s.clone();
                    crate::widgets::dropdown(ui, &format!("pref-{path}"), &mut cur, &pairs, 220.0);
                    obj.insert(k, json!(cur));
                }
                Value::String(s) if prefs::is_color(&path) => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    let c = prefs::parse_hex(s).unwrap_or([128, 128, 128]);
                    let mut rgb = c;
                    ui.horizontal(|ui| {
                        crate::color_picker_ui::edit_srgb(ui, &mut rgb);
                        hex_field(ui, &path, &mut rgb);
                    });
                    obj.insert(k, json!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])));
                    let _ = color_of(s);
                }
                Value::String(s) => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    let mut s = s.clone();
                    ui.add(egui::TextEdit::singleline(&mut s).desired_width(260.0));
                    obj.insert(k, json!(s));
                }
                Value::Number(n) => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    let (lo, hi) = prefs::range(&path).unwrap_or((-1e9, 1e9));
                    if n.is_u64() || n.is_i64() {
                        let mut x = n.as_i64().unwrap_or(0);
                        ui.add(egui::DragValue::new(&mut x).range(lo as i64..=hi as i64).custom_parser(crate::widgets::parse_num));
                        obj.insert(k, json!(x));
                    } else {
                        let mut x = n.as_f64().unwrap_or(0.0);
                        ui.add(egui::DragValue::new(&mut x).range(lo..=hi).speed(0.1).max_decimals(3).custom_parser(crate::widgets::parse_num));
                        obj.insert(k, json!(x));
                    }
                }
                Value::Array(items) if k == "disks" => {
                    ui.label(RichText::new(tl!("Scratch disks")).color(t.text_dim));
                    let mut items = items.clone();
                    ui.vertical(|ui| {
                        for d in &mut items {
                            ui.horizontal(|ui| {
                                let mut on = d.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                                let mut path = d.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                crate::widgets::checkbox(ui, &mut on, "");
                                ui.add(egui::TextEdit::singleline(&mut path).desired_width(240.0));
                                *d = json!({"enabled": on, "path": path});
                            });
                        }
                        if ui.small_button(tl!("Add disk")).clicked() {
                            items.push(json!({"enabled": true, "path": ""}));
                        }
                    });
                    obj.insert(k, Value::Array(items));
                }
                Value::Array(items) => {
                    ui.label(RichText::new(tl!(&label)).color(t.text_dim));
                    ui.label(RichText::new(crate::i18n::trn(lang, items.len() as u64, "{n} item", "{n} items")).color(t.text_faint));
                    if !items.is_empty() && ui.small_button(tl!("Clear")).clicked() {
                        obj.insert(k, json!([]));
                    }
                }
                _ => continue,
            }
            ui.end_row();
        }
    });
}

/// Keyboard Shortcuts and Menus: a searchable list of commands by menu with editable shortcuts
/// (click a shortcut, press keys; ⌫ removes it), menu visibility and colours, toolbar tools.
fn shortcuts_body(app: &mut PhotocraftApp, ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let body_top = ui.cursor().top();
    let t = Tokens::get(ui.ctx());
    let mut tab = f.get("tab").and_then(Value::as_u64).unwrap_or(0);
    ui.horizontal(|ui| {
        for (i, name) in [tl!("Keyboard Shortcuts"), tl!("Menus"), tl!("Toolbar")].iter().enumerate() {
            if crate::widgets::pill_tab(ui, name, tab == i as u64).clicked() {
                tab = i as u64;
                f.insert("capture".into(), json!(false));
            }
        }
    });
    f.insert("tab".into(), json!(tab));
    ui.add_space(6.0);
    let mut filter = f.get("filter").and_then(Value::as_str).unwrap_or("").to_string();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Search")).color(t.text_dim));
        ui.add(egui::TextEdit::singleline(&mut filter).desired_width(260.0).hint_text(tl!("command or shortcut")));
    });
    f.insert("filter".into(), json!(filter));
    let mut overrides: BTreeMap<String, String> = f.get("overrides").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let mut hidden: Vec<String> = f.get("hidden").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let mut colors: BTreeMap<String, String> = f.get("colors").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let mut selected = f.get("selected").and_then(Value::as_str).unwrap_or("").to_string();
    let mut capture = f.get("capture").and_then(Value::as_bool).unwrap_or(false);
    let mut message = f.get("message").and_then(Value::as_str).unwrap_or("").to_string();
    let mut message_warning = f.get("messageWarning").and_then(Value::as_bool).unwrap_or(false);
    let items = shortcut_items(app);
    let mut toolbar_hidden: Vec<String> = f.get("toolbarHidden").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    // Menu path and command label as shown in the menus, in the UI language.
    let shown = |id: &str, label: &str, path: &[String]| -> (Vec<String>, String) {
        let lang = crate::i18n::current();
        (path.iter().map(|p| crate::i18n::tr(lang, p).to_string()).collect(), crate::i18n::tr_id(lang, id, label).to_string())
    };
    let eff = |overrides: &BTreeMap<String, String>, id: &str, def: &Option<String>| -> Option<String> {
        match overrides.get(id) {
            Some(s) if s.is_empty() => None,
            Some(s) => Some(s.clone()),
            None => def.clone(),
        }
    };
    // Key capture for the selected command.
    if capture && tab != 1 && !selected.is_empty() {
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } if !is_modifier_key(*key) => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if let Some((key, m)) = pressed {
            ui.input_mut(|i| {
                i.consume_key(m, key);
            });
            if key == egui::Key::Escape {
                capture = false;
            } else if matches!(key, egui::Key::Backspace | egui::Key::Delete) && m.is_none() {
                overrides.insert(selected.clone(), String::new());
                capture = false;
                message = tl!("Shortcut removed.").into();
                message_warning = false;
            } else if let Some(sc) = shortcut_text(key, m) {
                let clash: Vec<String> = items
                    .iter()
                    .filter(|(id, _, _, def)| *id != selected && eff(&overrides, id, def).as_deref().and_then(prefs::normalize_shortcut) == Some(sc.clone()))
                    .map(|(id, label, path, _)| {
                        let (path, label) = shown(id, label, path);
                        format!("{} › {}", path.join(" › "), label.trim_end_matches('…'))
                    })
                    .collect();
                overrides.insert(selected.clone(), sc.clone());
                message = if clash.is_empty() {
                    crate::i18n::fmt(tl!("{shortcut} assigned."), &[("shortcut", &crate::shortcuts::pretty(&sc))])
                } else {
                    crate::i18n::fmt(
                        tl!("{shortcut} is already in use by {commands} and will be removed from it when you click OK."),
                        &[("shortcut", &crate::shortcuts::pretty(&sc)), ("commands", &clash.join(", "))],
                    )
                };
                message_warning = !clash.is_empty();
                capture = false;
            }
        }
    }
    let needle = filter.to_ascii_lowercase();
    let footer_room = if ui.available_width() < 500.0 { 96.0 } else { 64.0 } + if message.is_empty() { 0.0 } else { 64.0 };
    let list_height = (ui.clip_rect().height() - (ui.cursor().top() - body_top) - footer_room).max(48.0);
    egui::ScrollArea::vertical().max_height(list_height).auto_shrink([false, true]).id_salt("shortcuts-scroll").show_palette(ui, |ui| {
        let mut last_top = String::new();
        let name_width = (ui.available_width() - if tab == 1 { 178.0 } else { 208.0 }).max(100.0);
        egui::Grid::new("shortcut-grid").num_columns(3).spacing([12.0, 3.0]).striped(true).show(ui, |ui| {
            for (id, label, path, def) in &items {
                if tab == 2 && !id.starts_with("tools.select.") {
                    continue;
                }
                if tab == 1 && id.starts_with("tools.select.") {
                    continue;
                }
                let cur = eff(&overrides, id, def);
                let (shown_path, shown_label) = shown(id, label, path);
                // Match what is shown and the English name (commands are documented in English).
                let hay = format!("{} {} {} {} {}", shown_path.join(" "), shown_label, path.join(" "), label, cur.clone().unwrap_or_default()).to_lowercase();
                if !needle.is_empty() && !hay.contains(&needle) && !id.to_ascii_lowercase().contains(&needle) {
                    continue;
                }
                let top = shown_path.first().cloned().unwrap_or_else(|| tl!("Other").into());
                if top != last_top {
                    ui.label(RichText::new(&top).font(crate::theme::semibold(12.5)).color(t.text));
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                    last_top = top;
                }
                let name = match shown_path.get(1..) {
                    Some(rest) if !rest.is_empty() => format!("{} › {}", rest.join(" › "), shown_label),
                    _ => shown_label,
                };
                let sel = selected == *id;
                if tab == 2 {
                    let tool_name = id.strip_prefix("tools.select.").unwrap_or(id);
                    let mut on = !toolbar_hidden.iter().any(|t| t == tool_name);
                    ui.allocate_ui_with_layout(vec2(name_width, ui.spacing().interact_size.y), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(name_width);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        crate::widgets::checkbox(ui, &mut on, &name);
                    });
                    if on {
                        toolbar_hidden.retain(|t| t != tool_name);
                    } else if !toolbar_hidden.iter().any(|t| t == tool_name) {
                        toolbar_hidden.push(tool_name.into());
                    }
                } else if ui
                    .add_sized(vec2(name_width, 20.0), egui::Button::selectable(sel, ()).left_text(RichText::new(&name).color(t.text_dim)).truncate())
                    .on_hover_text(&name)
                    .clicked()
                {
                    selected = id.clone();
                }
                if tab != 1 {
                    let text = if sel && capture { tl!("Press keys…").to_string() } else { cur.as_deref().map(crate::shortcuts::pretty).unwrap_or_default() };
                    let changed = overrides.contains_key(id);
                    let r = ui.add(
                        egui::Button::new(RichText::new(tl!(&text)).size(12.0).color(if changed { t.accent_text } else { t.text })).min_size(vec2(120.0, 18.0)),
                    );
                    if r.clicked() {
                        selected = id.clone();
                        capture = true;
                        message.clear();
                        message_warning = false;
                    }
                    ui.label(if changed { RichText::new(tl!("modified")).color(t.text_faint).size(10.5) } else { RichText::new("") });
                } else {
                    let mut visible = !hidden.contains(id);
                    crate::widgets::checkbox(ui, &mut visible, tl!("Visible"));
                    if visible {
                        hidden.retain(|h| h != id);
                    } else if !hidden.contains(id) {
                        hidden.push(id.clone());
                    }
                    let mut col = colors.get(id).cloned().unwrap_or_else(|| "none".into());
                    let opts: Vec<(String, &str)> =
                        ["none", "red", "orange", "yellow", "green", "blue", "violet", "gray"].iter().map(|c| (c.to_string(), *c)).collect();
                    crate::widgets::dropdown(ui, &format!("menu-color-{id}"), &mut col, &opts, 90.0);
                    if col == "none" {
                        colors.remove(id);
                    } else {
                        colors.insert(id.clone(), col);
                    }
                }
                ui.end_row();
            }
        });
    });
    ui.add_space(6.0);
    if tab != 1 {
        ui.horizontal_wrapped(|ui| {
            let has_sel = !selected.is_empty();
            if ui.add_enabled(has_sel, egui::Button::new(tl!("Use Default"))).clicked() {
                // Restoring a default claims that key back from a custom assignment. Otherwise
                // confirm() treats that assignment as its owner and disables this row again.
                // Tools that already share the same default key keep their group binding.
                if let Some(default) =
                    items.iter().find(|(id, _, _, _)| *id == selected).and_then(|(_, _, _, def)| def.as_deref()).and_then(prefs::normalize_shortcut)
                {
                    for (id, _, _, def) in &items {
                        if *id != selected && overrides.get(id).and_then(|sc| prefs::normalize_shortcut(sc)).as_deref() == Some(default.as_str()) {
                            if def.as_deref().and_then(prefs::normalize_shortcut).as_deref() == Some(default.as_str()) {
                                overrides.remove(id);
                            } else {
                                overrides.insert(id.clone(), String::new());
                            }
                        }
                    }
                }
                overrides.remove(&selected);
                capture = false;
                message = tl!("Default restored.").into();
                message_warning = false;
            }
            if ui.add_enabled(has_sel, egui::Button::new(tl!("Delete Shortcut"))).clicked() {
                overrides.insert(selected.clone(), String::new());
                capture = false;
                message = tl!("Shortcut removed.").into();
                message_warning = false;
            }
            if ui.button(tl!("Reset All to Defaults")).clicked() {
                overrides.clear();
                capture = false;
                message = tl!("All shortcuts reset to Photoshop defaults.").into();
                message_warning = false;
            }
        });
    } else if ui.button(tl!("Show All Menu Items")).clicked() {
        hidden.clear();
        colors.clear();
    }
    if !message.is_empty() {
        ui.label(RichText::new(&message).color(if message_warning { t.warning } else { t.text_dim }));
    }
    f.insert("overrides".into(), json!(overrides));
    f.insert("toolbarHidden".into(), json!(toolbar_hidden));
    f.insert("hidden".into(), json!(hidden));
    f.insert("colors".into(), json!(colors));
    f.insert("selected".into(), json!(selected));
    f.insert("capture".into(), json!(capture));
    f.insert("message".into(), json!(message));
    f.insert("messageWarning".into(), json!(message_warning));
}

fn presets_body(app: &mut PhotocraftApp, ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    let mut kind = f.get("kind").and_then(Value::as_str).unwrap_or("brushes").to_string();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Preset Type")).color(t.text_dim));
        let opts = [("brushes".to_string(), tl!("Brushes")), ("customShapes".to_string(), tl!("Custom Shapes")), ("patterns".to_string(), tl!("Patterns"))];
        crate::widgets::dropdown(ui, "preset-kind", &mut kind, &opts, 180.0);
    });
    let list = app
        .session
        .execute("edit.presets.presetManager", json!({"kind": kind}))
        .ok()
        .and_then(|v| v.get(&kind).cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    let mut selected = f.get("selected").and_then(Value::as_u64).unwrap_or(0) as usize;
    egui::ScrollArea::vertical().max_height(260.0).id_salt("preset-list").show_palette(ui, |ui| {
        for (i, name) in list.iter().enumerate() {
            if ui.selectable_label(i == selected, name).clicked() {
                selected = i;
                f.insert("newName".into(), json!(name));
            }
        }
        if list.is_empty() {
            ui.label(RichText::new(tl!("No presets of this type.")).color(t.text_faint));
        }
    });
    let mut new_name = f.get("newName").and_then(Value::as_str).unwrap_or("").to_string();
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut new_name).desired_width(200.0));
        if ui.add_enabled(selected < list.len() && !new_name.trim().is_empty(), egui::Button::new(tl!("Rename"))).clicked() {
            let _ = app.run("edit.presets.presetManager", json!({"action": "rename", "kind": kind, "index": selected, "newName": new_name}));
        }
        if ui.add_enabled(selected < list.len(), egui::Button::new(tl!("Delete"))).clicked() {
            let _ = app.run("edit.presets.presetManager", json!({"action": "delete", "kind": kind, "index": selected}));
        }
        // Load Photoshop brushes (.abr) into the library.
        if kind == "brushes" && ui.button(tl!("Load…")).on_hover_text(tl!("Import Photoshop brushes (.abr)")).clicked() {
            app.open_dialog_file();
        }
    });
    f.insert("kind".into(), json!(kind));
    f.insert("selected".into(), json!(selected));
    f.insert("newName".into(), json!(new_name));
}

fn presets_io_body(ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    let mut action = f.get("action").and_then(Value::as_str).unwrap_or("export").to_string();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Action")).color(t.text_dim));
        crate::widgets::dropdown(
            ui,
            "presets-io",
            &mut action,
            &[("export".to_string(), tl!("Export Presets")), ("import".to_string(), tl!("Import Presets"))],
            180.0,
        );
    });
    for (k, label) in [("brushes", tl!("Brushes")), ("customShapes", tl!("Custom Shapes"))] {
        let mut on = f.get(k).and_then(Value::as_bool).unwrap_or(true);
        crate::widgets::checkbox(ui, &mut on, label);
        f.insert(k.into(), json!(on));
    }
    f.insert("action".into(), json!(action));
}

fn mismatch_body(ui: &mut egui::Ui, f: &mut Map<String, Value>) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(f.get("message").and_then(Value::as_str).unwrap_or("")).color(t.text));
    ui.add_space(6.0);
    let mut action = f.get("action").and_then(Value::as_str).unwrap_or("preserve").to_string();
    let missing = f.get("missing").and_then(Value::as_bool).unwrap_or(false);
    let opts: &[(&str, &str)] = if missing {
        &[("preserve", tl!("Leave as is (don't color manage)")), ("assignWorking", tl!("Assign working space"))]
    } else {
        &[
            ("preserve", tl!("Use the embedded profile (instead of the working space)")),
            ("convert", tl!("Convert document's colors to the working space")),
            ("discard", tl!("Discard the embedded profile (don't color manage)")),
        ]
    };
    for (v, label) in opts {
        ui.radio_value(&mut action, v.to_string(), *label);
    }
    f.insert("action".into(), json!(action));
}

// ------------------------------------------------------------------ confirm

/// OK on one of our dialogs.
pub fn confirm(app: &mut PhotocraftApp, f: &Map<String, Value>) -> Result<Value, String> {
    match f.get("__prefsui").and_then(Value::as_str).unwrap_or("") {
        "prefs" => {
            let values = f.get("values").cloned().unwrap_or(Value::Null);
            app.run("prefs.set", json!({"path": "", "value": values}))
        }
        "shortcuts" => {
            let overrides = f.get("overrides").cloned().unwrap_or(json!({}));
            // Shortcuts moved to another command are taken from their old owner (shell
            // commands included, which the engine doesn't know).
            let mut ov: BTreeMap<String, String> = serde_json::from_value(overrides).unwrap_or_default();
            let items = shortcut_items(app);
            let changed: Vec<(String, String)> = ov.iter().filter(|(_, s)| !s.is_empty()).map(|(k, s)| (k.clone(), s.clone())).collect();
            for (id, sc) in changed {
                for (other, _, _, def) in &items {
                    if *other != id
                        && !ov.contains_key(other)
                        && def.as_deref().and_then(prefs::normalize_shortcut).as_deref() == prefs::normalize_shortcut(&sc).as_deref()
                    {
                        ov.insert(other.clone(), String::new());
                    }
                }
            }
            let hidden = f.get("hidden").cloned().unwrap_or(json!([]));
            let colors = f.get("colors").cloned().unwrap_or(json!({}));
            let toolbar = f.get("toolbarHidden").cloned().unwrap_or(json!([]));
            app.run("edit.keyboardShortcuts", json!({"reset": true, "set": ov, "allowUnknown": true, "removeConflicts": false}))?;
            app.run("prefs.set", json!({"values": {"menus": {"hidden": hidden, "colors": colors}, "toolbar": {"hidden": toolbar}}}))
        }
        "presets" => Ok(Value::Null),
        "presetsIO" => {
            let kinds: Vec<&str> = ["brushes", "customShapes"].into_iter().filter(|k| f.get(*k).and_then(Value::as_bool).unwrap_or(true)).collect();
            if f.get("action").and_then(Value::as_str) == Some("import") {
                let (name, bytes) = app.pick_file_bytes().ok_or_else(|| "cancelled".to_string())??;
                let text = String::from_utf8(bytes).map_err(|_| format!("{name} is not a preset file"))?;
                app.run("edit.presets.exportImportPresets", json!({"action": "import", "kinds": kinds, "data": text}))
            } else {
                let out = app.run("edit.presets.exportImportPresets", json!({"action": "export", "kinds": kinds}))?;
                let text = serde_json::to_string_pretty(&out["data"]).map_err(|e| e.to_string())?;
                let path = app.services.pick_save.as_mut().and_then(|p| p("Presets.pcpresets")).ok_or("cancelled")?;
                let write = app.services.write.as_mut().ok_or("no writer configured")?;
                write(&path, text.as_bytes())?;
                app.ui.status = format!("Exported presets to {path}");
                Ok(json!({"path": path}))
            }
        }
        "mismatch" => {
            let action = f.get("action").and_then(Value::as_str).unwrap_or("preserve");
            let applied = f.get("applied").and_then(Value::as_str).unwrap_or("preserve");
            if action == applied {
                return Ok(json!({"action": action}));
            }
            app.run("color.profileMismatch", json!({"action": action}))
        }
        _ => Err("unknown dialog".into()),
    }
}

#[cfg(test)]
#[path = "shortcut_capture_tests.rs"]
mod shortcut_capture_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn colour_preferences_take_a_typed_hex_value() {
        // #668: the canvas colour (and every colour preference) showed its hex but couldn't take one.
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::new_ui_state(|ui, rgb: &mut [u8; 3]| super::hex_field(ui, "interface.canvasCustomColor", rgb), [0x28, 0x28, 0x28]);
        h.run();
        assert_eq!(h.get_by_role(Role::TextInput).value().as_deref(), Some("#282828"));
        h.get_by_role(Role::TextInput).click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        for ch in "#80".chars() {
            h.event(egui::Event::Text(ch.to_string()));
            h.run_steps(1);
        }
        // A partial value stays as typed and leaves the colour alone.
        assert_eq!(h.get_by_role(Role::TextInput).value().as_deref(), Some("#80"));
        assert_eq!(*h.state(), [0x28, 0x28, 0x28]);
        for ch in "8080".chars() {
            h.event(egui::Event::Text(ch.to_string()));
            h.run_steps(1);
        }
        assert_eq!(*h.state(), [0x80, 0x80, 0x80]);
    }

    #[test]
    fn rendering_mode_display_respects_explicit_mode_and_legacy_disable() {
        let legacy = serde_json::json!({"useGpu": false, "gpuBackend": "auto"});
        assert_eq!(super::rendering_mode_value(legacy.as_object().unwrap()), "cpu");
        let explicit = serde_json::json!({"renderingMode": "gpu", "useGpu": false, "gpuBackend": "cpu"});
        assert_eq!(super::rendering_mode_value(explicit.as_object().unwrap()), "gpu");
        let automatic = serde_json::json!({"renderingMode": null, "useGpu": true, "gpuBackend": "auto"});
        assert_eq!(super::rendering_mode_value(automatic.as_object().unwrap()), "auto");
    }
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Every generated preference label, section title and choice label has an entry in each
    /// language that claims complete menus (Japanese, Traditional Chinese, ...).
    #[test]
    fn preference_labels_are_translated() {
        let session = photocraft_engine::Session::new();
        let v: Value = serde_json::from_str(&session.prefs_to_json()).expect("prefs json");
        for lang in crate::i18n::Lang::all().filter(|l| l.complete_menus()) {
            let mut missing = Vec::new();
            for (sec, title) in SECTIONS {
                if !crate::i18n::has(lang, title) {
                    missing.push(title.to_string());
                }
                let Some(obj) = v.get(sec).and_then(Value::as_object) else { continue };
                for k in obj.keys() {
                    // Internal migration metadata never generates a user-facing label.
                    // Keep checking all pre-existing preference labels, including hidden ones.
                    let path = format!("{sec}.{k}");
                    if matches!(
                        path.as_str(),
                        "general.placeModeVersion" | "tools.brushPickerCollapsedGroups" | "tools.brushPickerDisplay" | "tools.brushPickerRecent"
                    ) {
                        assert!(prefs::is_hidden(&path));
                        continue;
                    }
                    // The General editor supplies the full Free Transform command name
                    // instead of the generic label derived from the stored field name.
                    let mut labels = vec![if path == "general.transformAfterPlacing" { "Enter Free Transform after placing".into() } else { humanize(k) }];
                    labels.extend(prefs::choices(&format!("{sec}.{k}")).into_iter().flatten().map(|c| choice_label(c)));
                    missing.extend(labels.into_iter().filter(|l| !crate::i18n::has(lang, l)));
                }
            }
            missing.sort();
            missing.dedup();
            assert!(missing.is_empty(), "{}: untranslated preference labels: {missing:#?}", lang.code());
        }
    }

    fn app_with_store() -> (PhotocraftApp, Arc<Mutex<Option<String>>>) {
        app_with_saved(None)
    }

    fn app_with_saved(text: Option<String>) -> (PhotocraftApp, Arc<Mutex<Option<String>>>) {
        let store: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(text));
        (app_on(&store, Arc::default()), store)
    }

    /// An app whose preferences live in `store`; writes fail while `fail` is set.
    fn app_on(store: &Arc<Mutex<Option<String>>>, fail: Arc<std::sync::atomic::AtomicBool>) -> PhotocraftApp {
        let (a, b) = (store.clone(), store.clone());
        let services = crate::Services {
            load_prefs: Some(Box::new(move || a.lock().unwrap().clone())),
            save_prefs: Some(Box::new(move |s: &str| {
                if fail.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err("storage is full".into());
                }
                *b.lock().unwrap() = Some(s.to_string());
                Ok(())
            })),
            ..Default::default()
        };
        PhotocraftApp::new(photocraft_engine::Session::new(), services)
    }

    fn stored(store: &Arc<Mutex<Option<String>>>) -> Value {
        serde_json::from_str(store.lock().unwrap().as_deref().unwrap_or("null")).unwrap()
    }
    #[test]
    fn closing_flushes_the_latest_panel_layout_and_reopens_it() {
        struct Storage;
        impl eframe::Storage for Storage {
            fn get_string(&self, _key: &str) -> Option<String> {
                None
            }
            fn set_string(&mut self, _key: &str, _value: String) {}
            fn remove_string(&mut self, _key: &str) {}
            fn flush(&mut self) {}
        }
        let store = Arc::new(Mutex::new(None));
        let mut app = app_on(&store, Arc::default());
        app.ui.panels.brush_settings = true;
        app.ui.dock.containers = vec![crate::panel_workspace::Container {
            id: 50,
            tabs: vec![crate::panel_workspace::Tab { group: crate::dock::Group::Brush, index: 1 }],
            floating: true,
            position: [212., 156.],
            size: [760., 540.],
            ..Default::default()
        }];
        eframe::App::save(&mut app, &mut Storage);
        let reopened = app_on(&store, Arc::default());
        assert_eq!(reopened.ui.dock.containers, app.ui.dock.containers);
        assert!(reopened.ui.panels.brush_settings);
    }

    #[test]
    fn merge_keeps_changes_made_elsewhere() {
        let base = json!({"a": {"x": 1, "y": 1}, "list": [1], "gone": 1, "kept": 1});
        // Here: a.x changed, `gone` removed, `new` added.
        let ours = json!({"a": {"x": 2, "y": 1}, "list": [1], "kept": 1, "new": 1});
        // There: a.y, `list` and `kept` changed, and a key this version doesn't know.
        let mut theirs = json!({"a": {"x": 1, "y": 3}, "list": [1, 2], "gone": 1, "kept": 5, "future": true});
        merge_changes(&base, &ours, &mut theirs);
        assert_eq!(theirs, json!({"a": {"x": 2, "y": 3}, "list": [1, 2], "kept": 5, "new": 1, "future": true}));
        // Arrays are leaves: a list changed here replaces the stored one whole.
        merge_changes(&json!({"list": [1]}), &json!({"list": [1, 3]}), &mut theirs);
        assert_eq!(theirs["list"], json!([1, 3]));
        // Nothing changed here: storage is left as it is, whatever it holds.
        let mut odd = json!({"x": [7]});
        merge_changes(&ours, &ours, &mut odd);
        assert_eq!(odd, json!({"x": [7]}));
        // A value that changed type here replaces the stored one.
        merge_changes(&json!({"a": 1}), &json!({"a": {"b": 2}}), &mut theirs);
        assert_eq!(theirs["a"], json!({"b": 2}));
    }

    #[test]
    fn saving_keeps_preferences_another_instance_changed() {
        let store = Arc::new(Mutex::new(None));
        let ctx = egui::Context::default();
        // Two browser tabs (or app windows) on the same storage.
        let (mut a, mut b) = (app_on(&store, Arc::default()), app_on(&store, Arc::default()));
        tick(&mut a, &ctx);
        tick(&mut b, &ctx);
        a.run("prefs.set", json!({"values": {"interface.theme": "studio"}})).unwrap();
        tick(&mut a, &ctx);
        assert_eq!(stored(&store)["interface"]["theme"], "studio");
        // The other one, never reloaded, saves an unrelated change: the theme stays.
        b.run("prefs.set", json!({"values": {"performance.historyStates": 12}})).unwrap();
        tick(&mut b, &ctx);
        let v = stored(&store);
        assert_eq!((v["interface"]["theme"].as_str(), v["performance"]["historyStates"].as_u64()), (Some("studio"), Some(12)));
        // And the first one's next save keeps the second one's change.
        a.run("prefs.set", json!({"values": {"interface.showTooltips": false}})).unwrap();
        tick(&mut a, &ctx);
        let v = stored(&store);
        assert_eq!(v["performance"]["historyStates"], 12);
        assert_eq!(v["interface"]["showTooltips"], false);
        // A value changed in both: the latest save wins.
        b.run("prefs.set", json!({"values": {"interface.theme": "classic"}})).unwrap();
        tick(&mut b, &ctx);
        assert_eq!(stored(&store)["interface"]["theme"], "classic");
        // Unreadable storage is overwritten with this instance's preferences.
        *store.lock().unwrap() = Some("not json".into());
        a.run("prefs.set", json!({"values": {"performance.historyStates": 30}})).unwrap();
        tick(&mut a, &ctx);
        let (mut c, _) = app_with_saved(store.lock().unwrap().clone());
        tick(&mut c, &ctx);
        assert_eq!(c.session.prefs().performance.history_states, 30);
        assert_eq!(c.session.prefs().interface.theme, Theme::Studio);
    }

    #[test]
    fn unrelated_preference_saves_cannot_restore_a_stale_workspace() {
        let original = json!({"dock":{"width":300}});
        let latest = json!({"dock":{"width":420}});
        let workspace = Arc::new(Mutex::new(original.to_string()));
        let make = || {
            let read = workspace.clone();
            let write = workspace.clone();
            PhotocraftApp::new(
                photocraft_engine::Session::new(),
                crate::Services {
                    load_workspace: Some(Box::new(move || Some(read.lock().unwrap().clone()))),
                    save_workspace: Some(Box::new(move |text| {
                        *write.lock().unwrap() = text.to_owned();
                        Ok(())
                    })),
                    ..Default::default()
                },
            )
        };
        let (mut stale, mut writer) = (make(), make());
        assert_eq!(stale.session.prefs().panel_layout, original);
        writer.session.prefs.set_panel_layout(latest.clone());
        assert_eq!(persist(&mut writer, 1.0), None);

        stale.run("prefs.set", json!({"path":"performance.historyStates","value":23})).unwrap();
        assert_eq!(persist(&mut stale, 2.0), None);
        assert_eq!(make().session.prefs().panel_layout, latest);
        stale.run("prefs.set", json!({"path":"performance.historyStates","value":24})).unwrap();
        save_preferences(&mut stale).unwrap();
        assert_eq!(make().session.prefs().panel_layout, latest);

        let intentional = json!({"dock":{"width":360}});
        stale.session.prefs.set_panel_layout(intentional.clone());
        save_preferences(&mut stale).unwrap();
        assert_eq!(make().session.prefs().panel_layout, intentional);
    }

    #[test]
    fn failed_preference_saves_are_retried() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let store = Arc::new(Mutex::new(None));
        let fail = Arc::new(AtomicBool::new(true));
        let mut app = app_on(&store, fail.clone());
        tick(&mut app, &egui::Context::default());
        app.run("prefs.set", json!({"values": {"interface.theme": "studio"}})).unwrap();
        // The write fails: reported, and retried after a backoff rather than marked saved.
        assert_eq!(persist(&mut app, 100.0), Some(SAVE_RETRY_S));
        assert!(app.ui.status.starts_with("Couldn't save preferences: storage is full") && app.ui.status_error);
        assert!(store.lock().unwrap().is_none());
        assert_eq!(persist(&mut app, 101.0), Some(1.0), "not due yet");
        // Storage works again: the pending change is written without another edit.
        fail.store(false, Ordering::Relaxed);
        assert_eq!(persist(&mut app, 102.0), None);
        assert_eq!(stored(&store)["interface"]["theme"], "studio");
        assert_eq!(app.ui.status, "Preferences saved");
        assert_eq!(persist(&mut app, 103.0), None, "nothing left to save");

        // A persistent failure backs off up to a cap and raises a notice once.
        fail.store(true, Ordering::Relaxed);
        app.run("prefs.set", json!({"values": {"interface.theme": "classic"}})).unwrap();
        let mut now = 200.0;
        let mut delays = Vec::new();
        for _ in 0..6 {
            let wait = persist(&mut app, now).unwrap();
            delays.push(wait);
            now += wait;
        }
        assert_eq!(delays, [2.0, 4.0, 8.0, 16.0, SAVE_RETRY_MAX_S, SAVE_RETRY_MAX_S]);
        assert_eq!(app.ui.notices.iter().filter(|n| n.error && n.title == "Preferences can't be saved").count(), 1);
        // A newer change retries sooner than the backoff, but not on every frame.
        app.run("prefs.set", json!({"values": {"interface.theme": "pro"}})).unwrap();
        assert_eq!(persist(&mut app, now - 29.0), Some(1.0));
        let ctx = egui::Context::default();
        let draw_notices = |app: &mut PhotocraftApp, time| {
            let raw = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| crate::notices::show(app, ui.ctx()));
            output.textures_delta.clear();
        };
        draw_notices(&mut app, now - 29.5); // first pass sizes the Area
        draw_notices(&mut app, now - 29.0);
        fail.store(false, Ordering::Relaxed);
        assert_eq!(persist(&mut app, now - 28.0), None);
        assert_eq!(stored(&store)["interface"]["theme"], "pro");
        draw_notices(&mut app, now - 28.0);
        assert_eq!(app.ui.notices.len(), 1, "a quick recovery preserves the minimum visible duration");
        draw_notices(&mut app, now - 26.0);
        assert!(app.ui.notices.is_empty(), "the recovered warning expires once the minimum passes");
    }

    #[test]
    fn auto_scale_preserves_qhd_workspace_and_uses_system_dpi_when_geometry_is_missing() {
        use prefs::UiScale::Auto;
        for size in [vec2(3840.0, 2160.0), vec2(4096.0, 2160.0), vec2(2160.0, 3840.0)] {
            assert_eq!(display_scale(Auto, Some(1.0), Some(size)), 1.5);
        }
        assert_eq!(display_scale(Auto, Some(3.0), Some(vec2(5120.0, 2880.0))), 2.0);
        for size in [vec2(1920.0, 1080.0), vec2(3840.0, 1080.0)] {
            assert_eq!(display_scale(Auto, Some(1.0), Some(size)), 1.0);
        }
        for size in [vec2(2560.0, 1440.0), vec2(1440.0, 2560.0), vec2(5120.0, 1440.0)] {
            assert_eq!(display_scale(Auto, Some(1.0), Some(size)), 1.0);
            assert_eq!(display_scale(Auto, Some(1.5), Some(size)), 1.0);
        }
        assert_eq!(display_scale(Auto, Some(1.0), Some(vec2(2880.0, 1800.0))), 1.25);
        assert_eq!(display_scale(Auto, None, None), 1.0);
        assert_eq!(display_scale(Auto, Some(1.5), None), 1.5);
        assert_eq!(display_scale(Auto, Some(f32::NAN), Some(vec2(f32::INFINITY, 2160.0))), 1.0);
    }

    #[test]
    fn scale_preferences_and_monitor_changes_apply_live() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        {
            let mut step = |physical: egui::Vec2, native: f32, expected: f32| {
                let mut input = egui::RawInput::default();
                let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
                viewport.native_pixels_per_point = Some(native);
                viewport.monitor_size = Some(physical / (native * ctx.zoom_factor()));
                observe_display_scale_input(&ctx, &input);
                ctx.run_ui(input, |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
                // Scale changes take effect on the following pass.
                let mut input = egui::RawInput::default();
                let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
                viewport.native_pixels_per_point = Some(native);
                viewport.monitor_size = Some(physical / (native * ctx.zoom_factor()));
                observe_display_scale_input(&ctx, &input);
                ctx.run_ui(input, |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
                assert!((ctx.pixels_per_point() - expected).abs() < 1e-4);
            };
            for _ in 0..4 {
                step(vec2(3840.0, 2160.0), 1.0, 1.5);
            }
            step(vec2(1920.0, 1080.0), 1.0, 1.0);
            step(vec2(2560.0, 1440.0), 1.0, 1.0);
            step(vec2(2880.0, 1800.0), 1.25, 1.25);
            step(vec2(3840.0, 2160.0), 1.5, 1.5);
        }
        for (pref, expected) in [("200", 2.0), ("125", 1.25), ("150", 1.5), ("100", 1.0), ("auto", 1.5)] {
            app.run("prefs.set", json!({"values": {"interface.uiScale": pref}})).unwrap();
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
            observe_display_scale_input(&ctx, &input);
            ctx.run_ui(input.clone(), |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
            ctx.run_ui(input, |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
            assert!((ctx.pixels_per_point() - expected).abs() < 1e-4);
        }
    }

    #[test]
    fn native_monitor_geometry_keeps_its_scale_during_zoom_changes() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        let mut step = |physical, native| {
            let mut raw = egui::RawInput::default();
            let viewport = raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.native_pixels_per_point = Some(native);
            viewport.monitor_size = Some(physical / (ctx.zoom_factor() * native));
            observe_display_scale_input(&ctx, &raw);
            let _ = ctx.run_ui(raw, |ui| tick(&mut app, ui.ctx()));
            ctx.pixels_per_point()
        };
        assert_eq!(step(vec2(3840.0, 2160.0), 1.0), 1.0);
        assert_eq!(step(vec2(3840.0, 2160.0), 1.0), 1.5);
        assert_eq!(step(vec2(2560.0, 1440.0), 1.0), 1.5);
        assert_eq!(step(vec2(2560.0, 1440.0), 1.0), 1.0);
        assert_eq!(step(vec2(2560.0, 1440.0), 1.0), 1.0);
        assert_eq!(step(vec2(1920.0, 1080.0), 1.0), 1.0);
        assert_eq!(step(vec2(1920.0, 1080.0), 1.0), 1.0);
        assert_eq!(step(vec2(1920.0, 1080.0), 1.0), 1.0);
        assert_eq!(app.session.prefs().interface.ui_scale, prefs::UiScale::Auto);
    }

    #[test]
    fn ui_font_size_commands_follow_themes_and_dpi_and_reset_live() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        PhotocraftApp::setup_context(&ctx, ThemeKind::Pro);
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
        for (theme, scale, expected) in
            [("pro", "100", 1.0), ("studio", "auto", 1.5), ("studioLight", "200", 2.0), ("proMedium", "100", 1.0), ("classic", "auto", 1.5)]
        {
            app.run("prefs.set", json!({"values": {"interface.uiFontSize": "large", "interface.theme": theme, "interface.uiScale": scale}})).unwrap();
            for _ in 0..3 {
                ctx.run_ui(input.clone(), |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
            }
            assert!((ctx.pixels_per_point() - expected).abs() < 1e-4);
            assert_eq!(ctx.fonts(|f| f.definitions().font_data["Inter"].tweak.scale), 16.0 / 12.0);
        }
        app.run("prefs.reset", json!({"path": "interface.uiFontSize"})).unwrap();
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |ui| tick(&mut app, ui.ctx())).textures_delta.clear();
        }
        assert_eq!(ctx.fonts(|f| f.definitions().font_data["Inter"].tweak.scale), 1.0);
        assert!((ctx.pixels_per_point() - 1.5).abs() < 1e-4, "resetting font size keeps UI Scale");
    }

    #[test]
    fn recent_files_survive_a_restart_and_honour_the_count() {
        let (mut app, store) = app_with_store();
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        app.push_recent("/work/a.psd");
        app.push_recent("/work/b.png");
        tick(&mut app, &ctx);
        let saved = store.lock().unwrap().clone().unwrap();
        // A new app instance (a restart) gets the list back, newest first.
        let (mut app2, _) = app_with_saved(Some(saved));
        tick(&mut app2, &ctx);
        assert_eq!(app2.ui.recent_files, vec!["/work/b.png".to_string(), "/work/a.psd".to_string()]);
        // Lowering "Recent File List Contains" shortens the menu at once; 0 turns it off.
        app2.run("prefs.set", json!({"values": {"fileHandling.recentFileCount": 1}})).unwrap();
        tick(&mut app2, &ctx);
        assert_eq!(app2.ui.recent_files, vec!["/work/b.png".to_string()]);
        app2.push_recent("/work/c.tif");
        assert_eq!(app2.session.prefs().file_handling.recent_files, vec!["/work/c.tif".to_string()]);
        app2.run("prefs.set", json!({"values": {"fileHandling.recentFileCount": 0}})).unwrap();
        tick(&mut app2, &ctx);
        app2.push_recent("/work/d.tif");
        assert!(app2.ui.recent_files.is_empty());
        // Clearing the list in the Preferences dialog (or by an agent) reaches the menu.
        app2.run("prefs.set", json!({"values": {"fileHandling.recentFileCount": 20, "fileHandling.recentFiles": ["/x.psd"]}})).unwrap();
        tick(&mut app2, &ctx);
        assert_eq!(app2.ui.recent_files, vec!["/x.psd".to_string()]);
        // A hostile count from a hand-edited preferences file is capped, not trusted.
        app2.run("prefs.set", json!({"values": {"fileHandling.recentFileCount": 100}})).unwrap();
        app2.session.prefs.edit(|p| p.file_handling.recent_file_count = u32::MAX);
        assert_eq!(app2.recent_cap(), 100);
    }

    #[test]
    fn show_tooltips_preferences_turn_tooltips_off() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        assert_eq!(ctx.global_style().interaction.tooltip_delay, crate::theme::TOOLTIP_DELAY);
        for path in ["interface.showTooltips", "tools.showTooltips"] {
            app.run("prefs.set", json!({"values": {path: false}})).unwrap();
            tick(&mut app, &ctx);
            assert!(ctx.global_style().interaction.tooltip_delay.is_infinite(), "{path} off hides tooltips");
            app.run("prefs.set", json!({"values": {path: true}})).unwrap();
            tick(&mut app, &ctx);
            assert_eq!(ctx.global_style().interaction.tooltip_delay, crate::theme::TOOLTIP_DELAY);
        }
    }

    #[test]
    fn unimplemented_preferences_are_hidden_from_the_dialog() {
        let values = prefs::Preferences::default().to_json();
        assert!(has_visible_fields(&values, "general"));
        assert!(has_visible_fields(&values, "fileHandling"));
        for section in ["integrations", "scratchDisks"] {
            assert!(!has_visible_fields(&values, section), "{section}");
        }
        for section in ["type", "enhancedControls", "rawDefaults"] {
            assert!(has_visible_fields(&values, section), "{section}");
        }
        assert!(prefs::is_hidden("rawDefaults.applyAutoTone"));
        assert!(!prefs::is_hidden("general.autoShowHomeScreen"));
        assert!(!prefs::is_hidden("interface.uiScale"));
        assert!(!prefs::is_hidden("interface.uiFontSize"));
        // Hidden values still round-trip through the dialog untouched.
        let (mut app, _) = app_with_store();
        app.run("prefs.set", json!({"values": {"type.smartQuotes": false}})).unwrap();
        let id = open_preferences(&mut app, "type");
        let fields = app.ui.dialogs.iter().find(|d| d.id == id).map(|d| d.fields.clone()).unwrap();
        confirm(&mut app, &fields).unwrap();
        assert!(!app.session.prefs().type_.smart_quotes);
    }

    #[test]
    fn preferences_persist_through_services_and_theme_follows() {
        let (mut app, store) = app_with_store();
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        app.run("prefs.set", json!({"values": {"interface.theme": "studioLight", "performance.historyStates": 12}})).unwrap();
        tick(&mut app, &ctx);
        assert_eq!(app.ui.theme, ThemeKind::StudioLight);
        let saved = store.lock().unwrap().clone().unwrap();
        assert!(saved.contains("\"historyStates\": 12"));
        // A new app instance loads them.
        let (mut app2, store2) = app_with_saved(Some(saved));
        tick(&mut app2, &ctx);
        assert_eq!(app2.session.prefs().performance.history_states, 12);
        assert_eq!(app2.ui.theme, ThemeKind::StudioLight);
        // Picking a theme from the Window menu becomes the preference.
        crate::menus::invoke(&mut app2, &ctx, "window.theme.classic", json!({})).unwrap();
        tick(&mut app2, &ctx);
        assert_eq!(app2.session.prefs().interface.theme, Theme::Classic);
        assert!(store2.lock().unwrap().as_ref().unwrap().contains("classic"));
    }

    #[test]
    fn brush_preset_store_attaches_when_loaded_and_persists() {
        use photocraft_engine::preset_store::{MemBackend, open};
        let mem = MemBackend::default();
        let ctx = egui::Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { preset_store: Some(rx), ..Default::default() });
        // Still loading: presets made now are kept and written once the store arrives.
        tick(&mut app, &ctx);
        app.run("brush.presets.save", json!({"name": "Early"})).unwrap();
        assert!(mem.files.lock().unwrap().is_empty());
        tx.send(open(Box::new(mem.clone()))).unwrap();
        tick(&mut app, &ctx);
        assert!(app.services.preset_store.is_none() && app.session.preset_store.is_some());
        app.run("brush.presets.save", json!({"name": "Late"})).unwrap();
        let mut s2 = photocraft_engine::Session::new();
        assert!(s2.attach_preset_store(open(Box::new(mem))).is_empty());
        for n in ["Early", "Late"] {
            assert!(s2.tools.presets.iter().any(|p| p.name == n), "{n}");
        }
    }

    #[test]
    fn preferences_dialog_round_trip() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        let r = crate::menus::invoke(&mut app, &ctx, "edit.preferences.cursors", json!({})).unwrap();
        let id = r["dialog"].as_u64().unwrap();
        let d = app.ui.dialogs.iter().find(|d| d.id == id).unwrap().clone();
        assert_eq!(d.fields["section"], "cursors");
        let mut values = d.fields["values"].clone();
        values["cursors"]["painting"] = json!("fullSizeTip");
        values["unitsAndRulers"]["rulers"] = json!("inches");
        app.ui.dialog_mut(id).unwrap().fields.insert("values".into(), values);
        crate::dialogs::confirm(&mut app, id).unwrap();
        assert_eq!(app.session.prefs().cursors.painting, prefs::PaintingCursor::FullSizeTip);
        assert_eq!(app.session.prefs().units_and_rulers.rulers, prefs::Unit::Inches);
        // Invalid values are rejected and nothing changes.
        let id = open_preferences(&mut app, "performance");
        let mut values = app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields["values"].clone();
        values["performance"]["historyStates"] = json!(0);
        app.ui.dialog_mut(id).unwrap().fields.insert("values".into(), values);
        assert!(crate::dialogs::confirm(&mut app, id).is_err());
        assert_eq!(app.session.prefs().performance.history_states, 50);
    }

    #[test]
    fn preferences_apply_button_saves_without_closing_and_cancel_keeps_applied_values() {
        use egui_kittest::{
            Harness,
            kittest::{NodeT, Queryable},
        };

        let (mut app, store) = app_with_store();
        app.run("prefs.set", json!({"values": {"interface.language": "en", "type.smartQuotes": false}})).unwrap();
        let id = open_preferences(&mut app, "interface");
        let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            app
        });
        h.run_steps(4);
        assert!(h.get_by_label("Apply").accesskit_node().is_disabled());

        let values = h.state_mut().ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap();
        values["interface"]["theme"] = json!("studioLight");
        values["interface"]["uiFontSize"] = json!("large");
        values["performance"]["historyStates"] = json!(12);
        h.run_steps(2);
        assert!(!h.get_by_label("Apply").accesskit_node().is_disabled());
        h.get_by_label("Apply").click();
        h.run_steps(4);

        assert_eq!(h.state().session.prefs().performance.history_states, 12);
        assert_eq!(h.state().ui.theme, ThemeKind::StudioLight);
        assert_eq!(h.ctx.fonts(|f| f.definitions().font_data["Inter"].tweak.scale), 16.0 / 12.0);
        assert!(!h.state().session.prefs().type_.smart_quotes, "hidden settings round-trip unchanged");
        let d = h.state().ui.dialogs.iter().find(|d| d.id == id).unwrap();
        assert_eq!(d.fields["section"], "interface");
        assert_eq!(d.fields["values"]["performance"]["historyStates"], 12);
        assert!(h.get_by_label("Apply").accesskit_node().is_disabled());
        let saved: Value = serde_json::from_str(store.lock().unwrap().as_ref().unwrap()).unwrap();
        assert_eq!(saved["performance"]["historyStates"], 12);
        assert_eq!(saved["interface"]["theme"], "studioLight");
        assert_eq!(saved["interface"]["uiFontSize"], "large");

        // Repeated Apply starts from the validated values, not the dialog's original snapshot.
        h.state_mut().ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["performance"]["historyStates"] = json!(22);
        h.run_steps(2);
        h.get_by_label("Apply").click();
        h.run_steps(4);
        assert_eq!(h.state().session.prefs().performance.history_states, 22);
        h.state_mut().ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["performance"]["historyStates"] = json!(33);
        h.state_mut().ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["interface"]["uiFontSize"] = json!("tiny");
        h.run_steps(2);
        h.get_by_label("Cancel").click();
        h.run_steps(4);
        assert!(h.state().ui.dialogs.iter().all(|d| d.id != id));
        assert_eq!(h.state().session.prefs().performance.history_states, 22);
        assert_eq!(h.ctx.fonts(|f| f.definitions().font_data["Inter"].tweak.scale), 16.0 / 12.0);
        let saved = store.lock().unwrap().clone().unwrap();
        let (mut restarted, _) = app_with_saved(Some(saved));
        tick(&mut restarted, &egui::Context::default());
        assert_eq!(restarted.session.prefs().performance.history_states, 22);
        assert_eq!(restarted.ui.theme, ThemeKind::StudioLight);
        assert_eq!(restarted.session.prefs().interface.ui_font_size, prefs::UiFontSize::Large);
    }

    #[test]
    fn preferences_confirm_after_apply_commits_later_edits() {
        let (mut app, _) = app_with_store();
        let id = open_preferences(&mut app, "cursors");
        app.ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["cursors"]["painting"] = json!("fullSizeTip");
        apply(&mut app, id).unwrap();
        app.ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["unitsAndRulers"]["rulers"] = json!("inches");
        crate::dialogs::confirm(&mut app, id).unwrap();
        assert!(app.ui.dialogs.iter().all(|d| d.id != id));
        assert_eq!(app.session.prefs().cursors.painting, prefs::PaintingCursor::FullSizeTip);
        assert_eq!(app.session.prefs().units_and_rulers.rulers, prefs::Unit::Inches);
    }

    #[test]
    fn preferences_apply_rejects_invalid_drafts_and_keeps_them_open() {
        let (mut app, _) = app_with_store();
        let before = app.session.prefs().to_json();
        for invalid in [json!(0), json!("invalid"), Value::Null] {
            let id = open_preferences(&mut app, "performance");
            app.ui.dialog_mut(id).unwrap().fields.get_mut("values").unwrap()["performance"]["historyStates"] = invalid;
            let draft = app.ui.dialog_mut(id).unwrap().fields.clone();
            assert!(apply(&mut app, id).is_err());
            assert_eq!(app.session.prefs().to_json(), before);
            assert_eq!(app.ui.dialog_mut(id).unwrap().fields, draft);
            app.ui.close_dialog(id);
        }
        let id = open_preferences(&mut app, "interface");
        app.ui.dialog_mut(id).unwrap().fields.remove("values");
        assert!(apply(&mut app, id).is_err());
        assert!(app.ui.dialog_mut(id).is_some());
        assert_eq!(app.session.prefs().to_json(), before);
    }

    #[test]
    fn apply_rejects_missing_and_non_preferences_dialogs() {
        let (mut app, _) = app_with_store();
        let before = app.session.prefs().to_json();
        assert!(apply(&mut app, u64::MAX).is_err());
        let id = open_shortcuts(&mut app, 0);
        assert!(apply(&mut app, id).is_err());
        assert!(app.ui.dialog_mut(id).is_some());
        let fields = json!({"__prefsui": "prefs", "values": preference_values(app.session.prefs())}).as_object().unwrap().clone();
        let id = app.ui.open_dialog(DialogKind::About, fields);
        assert!(apply(&mut app, id).is_err());
        assert!(app.ui.dialog_mut(id).is_some());
        assert_eq!(app.session.prefs().to_json(), before);
    }

    #[test]
    fn shortcut_dialog_moves_shortcuts_and_shell_dispatch_follows() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        let id = crate::menus::invoke(&mut app, &ctx, "edit.keyboardShortcuts", json!({})).unwrap()["dialog"].as_u64().unwrap();
        // ⌘O (File › Open, a shell command) given to Layer › New › Layer.
        app.ui.dialog_mut(id).unwrap().fields.insert("overrides".into(), json!({"layer.new.layer": "Cmd+O"}));
        crate::dialogs::confirm(&mut app, id).unwrap();
        assert_eq!(effective_shortcut(&app, "layer.new.layer", None).as_deref(), Some("Cmd+O"));
        assert_eq!(effective_shortcut(&app, "file.open", Some("Cmd+O")), None, "taken from File › Open");
        // Menu items show the effective shortcut.
        let items = crate::menus::menu_items(&app);
        assert!(items.iter().any(|i| i.id == "layer.new.layer" && i.shortcut.as_deref() == Some("Cmd+O")));
        assert!(items.iter().any(|i| i.id == "file.open" && i.shortcut.is_none()));
        assert_eq!(shortcut_text(egui::Key::K, egui::Modifiers { command: true, shift: true, ..Default::default() }).as_deref(), Some("Cmd+Shift+K"));
    }

    #[test]
    fn hidden_menu_items_disappear() {
        let (mut app, _) = app_with_store();
        app.run("edit.menus", json!({"hide": ["edit.fade"]})).unwrap();
        assert!(!crate::menus::menu_items(&app).iter().any(|i| i.id == "edit.fade"));
    }

    #[test]
    fn autosave_runs_for_dirty_documents() {
        type Saved = Arc<Mutex<Vec<(u64, u64)>>>;
        let saved: Saved = Arc::default();
        let s2 = saved.clone();
        let services = crate::Services {
            autosave: Some(Box::new(move |doc: &Arc<photocraft_doc::Document>, rev: u64, _path: Option<&str>| {
                s2.lock().unwrap().push((doc.id.0, rev));
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = egui::Context::default();
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        tick(&mut app, &ctx);
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert!(saved.lock().unwrap().is_empty(), "clean documents are not autosaved");
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert_eq!(saved.lock().unwrap().len(), 1);
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert_eq!(saved.lock().unwrap().len(), 1, "unchanged since the last autosave");

        // Loaded copies can have the same persisted identity and dirty revision.
        let original = app.session.active().unwrap().doc.clone();
        let original_id = original.id;
        app.session.add_document(original.as_ref().clone(), None);
        app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        {
            let saved = saved.lock().unwrap();
            assert_eq!(saved.len(), 2, "both dirty copies need independent autosaves");
            assert_eq!(saved[0].0, original_id.0);
            assert_ne!(saved[0].0, saved[1].0, "recovery ownership must be distinct");
            assert_eq!(saved[0].1, saved[1].1, "the revisions must match to reproduce suppression");
        }
        app.run("prefs.set", json!({"path": "fileHandling.autosave", "value": false})).unwrap();
        app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert_eq!(saved.lock().unwrap().len(), 2, "autosave off");
    }

    #[test]
    fn recovered_documents_adopt_their_entries_until_saved_or_closed() {
        type Log = Arc<Mutex<Vec<String>>>;
        let log: Log = Arc::default();
        let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
        use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
        let doc = || Document::with_background("R", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let services = crate::Services {
            autosave: Some(Box::new(move |d: &Arc<Document>, _: u64, _: Option<&str>| {
                l1.lock().unwrap().push(format!("save {}", d.id.0));
                Ok(())
            })),
            discard_autosave: Some(Box::new(move |id: u64| l2.lock().unwrap().push(format!("discard {id}")))),
            recover: Some(Box::new(move || ["a", "b"].map(|key| crate::Recovered { key: key.into(), path: None, doc: doc() }).into())),
            adopt_autosave: Some(Box::new(move |id: u64, key: &str| l3.lock().unwrap().push(format!("adopt {id} {key}")))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = egui::Context::default();
        let ids: Vec<u64> = app.session.documents().iter().map(|d| d.doc.id.0).collect();
        assert!(app.session.documents().iter().all(|d| d.is_dirty()), "recovered documents are unsaved");
        let take = || std::mem::take(&mut *log.lock().unwrap());
        assert_eq!(take(), [format!("adopt {} a", ids[0]), format!("adopt {} b", ids[1])]);
        // Their entries are current: nothing to autosave until they change.
        tick(&mut app, &ctx);
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert!(take().is_empty());
        // Closing one drops its entry; editing the other autosaves over its own.
        app.run("file.close", json!({"document": 0})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        autosave_now(&mut app);
        tick(&mut app, &ctx);
        assert_eq!(take(), [format!("discard {}", ids[0]), format!("save {}", ids[1])]);
    }

    #[test]
    fn edit_dialogs_open() {
        let (mut app, _) = app_with_store();
        let ctx = egui::Context::default();
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.sync_views();
        let d = crate::menus::invoke(&mut app, &ctx, "edit.colorSettings", json!({})).unwrap()["dialog"].as_u64().unwrap();
        assert_eq!(app.ui.dialogs.iter().find(|x| x.id == d).unwrap().fields["workingRgb"], "srgb");
        let note = app.ui.dialogs.iter().find(|x| x.id == d).unwrap().fields["__note"].as_str().unwrap().to_string();
        assert!(note.starts_with("Monitor profile in use: sRGB") && note.contains("fallback"), "{note}");
        assert!(crate::menus::invoke(&mut app, &ctx, "edit.fade", json!({})).is_err());
        app.run("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
        let d = crate::menus::invoke(&mut app, &ctx, "edit.contentAwareFill", json!({})).unwrap()["dialog"].as_u64().unwrap();
        assert_eq!(app.ui.dialogs.iter().find(|x| x.id == d).unwrap().fields["__preview"], true);
        crate::dialogs::confirm(&mut app, d).unwrap();
        let d = crate::menus::invoke(&mut app, &ctx, "edit.contentAwareScale", json!({})).unwrap()["dialog"].as_u64().unwrap();
        assert_eq!(app.ui.dialogs.iter().find(|x| x.id == d).unwrap().fields["width"], 8);
        let d = crate::menus::invoke(&mut app, &ctx, "edit.presets.presetManager", json!({})).unwrap()["dialog"].as_u64().unwrap();
        assert!(crate::dialogs::confirm(&mut app, d).is_ok());
    }
}

#[cfg(test)]
mod workspace_save_tests {
    use super::*;
    use std::{
        sync::{Arc, Mutex},
        time::Instant,
    };
    #[test]
    fn layout_saves_skip_full_preferences_and_reload_latest_layout() {
        let text = Arc::new(Mutex::new(None::<String>));
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let save = text.clone();
        app.services.save_workspace = Some(Box::new(move |s| {
            *save.lock().unwrap() = Some(s.to_owned());
            Ok(())
        }));
        load(&mut app);
        app.services.save_prefs = Some(Box::new(|_| panic!("layout must not save full preferences")));
        let layout = json!({"workspace":"custom","dock":{"containers":[]}});
        app.session.prefs.set_panel_layout(layout.clone());
        assert_eq!(persist(&mut app, 1.), None);
        assert_eq!(serde_json::from_str::<Value>(text.lock().unwrap().as_ref().unwrap()).unwrap(), layout);
        assert_eq!(app.prefs_rt.saved_value.as_ref().unwrap()["panelLayout"], layout);
        let services = crate::Services { load_workspace: Some(Box::new(move || text.lock().unwrap().clone())), ..Default::default() };
        let restored = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        assert_eq!(restored.session.prefs().panel_layout, layout);
    }
    #[test]
    #[ignore = "release microbenchmark with a large tool preset payload"]
    fn workspace_save_perf() {
        for fast in [false, true] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.session.presets.tool_presets.push(photocraft_engine::presets::tools::ToolPreset {
                favorite: false,
                name: "large test".into(),
                tool: "mixerBrush".into(),
                options: json!({"bitmap":"x".repeat(32*1024*1024)}),
            });
            load(&mut app);
            app.services.save_prefs = Some(Box::new(|_| Ok(())));
            if fast {
                app.services.save_workspace = Some(Box::new(|_| Ok(())));
            }
            let start = Instant::now();
            for i in 0..5 {
                app.session.prefs.set_panel_layout(json!({"position":[i,100]}));
                persist(&mut app, i as f64);
            }
            println!("workspace fast={fast} average_ms={:.3}", start.elapsed().as_secs_f64() * 200.);
        }
    }
}

#[cfg(test)]
#[path = "prefs_ui/place_mode_tests_v89.rs"]
mod place_mode_tests_v89;
