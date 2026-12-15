use super::*;
use photocraft_engine::prefs::palette::{ColorSlot, PaletteRgb, StudioLightColors};

fn luminance(color: Color32) -> f32 {
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

fn contrast(first: Color32, second: Color32) -> f32 {
    let (first, second) = (luminance(first), luminance(second));
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

#[test]
fn studio_text_focus_and_selection_have_contrast_on_their_painted_surfaces() {
    for kind in [ThemeKind::Studio, ThemeKind::StudioLight] {
        let t = Tokens::for_kind(kind);
        let surfaces = [t.card, t.chrome, t.dock, t.tab_strip, t.field, t.hover, t.pressed];
        for surface in surfaces {
            for foreground in [t.text, t.text_dim, t.text_faint] {
                let ratio = contrast(foreground, surface);
                assert!(ratio >= 4.5, "{kind:?}: {foreground:?} on {surface:?} is {ratio:.2}:1");
            }
            assert!(contrast(t.accent_border, surface) >= 3.0, "{kind:?}: focus border on {surface:?}");
            assert!(contrast(t.input_border, surface) >= 3.0, "{kind:?}: input border on {surface:?}");
        }
        for surface in [t.card, t.chrome, t.dock, t.tab_strip, t.field] {
            let selected = surface.blend(t.accent_soft);
            assert_ne!(selected, surface, "{kind:?}: selected fill must be visible after compositing");
            assert!(contrast(t.accent_text, selected) >= 4.5, "{kind:?}: selected text on {surface:?}");
            assert!(contrast(t.text_faint, selected) >= 4.5, "{kind:?}: selected row metadata on {surface:?}");
            assert!(contrast(t.accent_border, selected) >= 3.0, "{kind:?}: selected outline on {surface:?}");
        }
        assert!(contrast(t.primary_text, t.primary_bg) >= 4.5, "{kind:?}: primary action text");
        assert!(contrast(t.accent, Color32::WHITE) >= 3.0, "{kind:?}: toggle thumb on the on fill");
        assert_eq!(t.row_selected, t.accent_soft);
    }
}

#[test]
fn studio_egui_states_use_distinct_treatments_and_reset_on_theme_switch() {
    let ctx = egui::Context::default();
    for kind in ThemeKind::ALL {
        apply(&ctx, kind);
        let t = Tokens::get(&ctx);
        let style = ctx.global_style();
        let v = &style.visuals;
        assert_eq!(v.widgets.inactive.weak_bg_fill, t.field);
        assert_eq!(v.widgets.hovered.weak_bg_fill, t.hover);
        assert_eq!(v.widgets.active.weak_bg_fill, t.pressed);
        if kind.is_studio() {
            assert_eq!(v.widgets.inactive.bg_stroke, Stroke::new(1.0, t.input_border));
            assert_eq!(v.widgets.active.bg_stroke, Stroke::new(2.0, t.accent_border));
            assert_eq!(v.widgets.open.weak_bg_fill, t.pressed);
            assert_eq!(v.selection.bg_fill, t.accent_soft);
            assert_eq!(v.selection.stroke, Stroke::new(2.0, t.accent_text));
            assert_ne!(t.field, t.hover);
            assert_ne!(t.hover, t.pressed);
        } else {
            assert_eq!(t.input_border, t.field_border);
            assert_eq!(v.widgets.active.bg_stroke.width, 1.0);
            assert_eq!(v.widgets.open.weak_bg_fill, t.hover);
            assert_eq!(v.selection.stroke.width, 1.0);
        }
    }
}

#[test]
fn studio_light_palette_keeps_custom_input_boundaries_and_selected_rows_in_sync() {
    let ctx = egui::Context::default();
    let mut config = StudioLightColors::default();
    config.colors.insert(ColorSlot::FieldBorder, PaletteRgb::new([103, 112, 132]));
    config.colors.insert(ColorSlot::Accent, PaletteRgb::new([54, 126, 160]));
    palette::apply(&ctx, ThemeKind::StudioLight, &config);
    let t = Tokens::get(&ctx);
    let border = Color32::from_rgb(103, 112, 132);
    assert_eq!(t.input_border, border);
    assert_eq!(t.field_border, border);
    assert_eq!(ctx.global_style().visuals.widgets.inactive.bg_stroke.color, border);
    assert_eq!(t.row_selected, t.accent_soft);
    assert_eq!(t.accent_soft.a(), Tokens::for_kind(ThemeKind::StudioLight).accent_soft.a());

    config.colors.insert(ColorSlot::Selection, PaletteRgb::new([209, 229, 241]));
    palette::apply(&ctx, ThemeKind::StudioLight, &config);
    let fill = Color32::from_rgb(209, 229, 241);
    let t = Tokens::get(&ctx);
    assert_eq!(ctx.global_style().visuals.selection.bg_fill, fill);
    assert_eq!(t.row_selected, fill);
    assert_eq!(t.accent_soft, fill);

    palette::apply(&ctx, ThemeKind::Studio, &config);
    assert_eq!(Tokens::get(&ctx), Tokens::for_kind(ThemeKind::Studio));
    palette::apply(&ctx, ThemeKind::StudioLight, &StudioLightColors::default());
    assert_eq!(Tokens::get(&ctx), Tokens::for_kind(ThemeKind::StudioLight));
}
