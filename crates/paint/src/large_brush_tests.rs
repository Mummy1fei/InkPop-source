use super::*;
use crate::{Smoothing, presets};
use photocraft_color::SampleType;

fn points() -> Vec<StrokePoint> {
    (0..24)
        .map(|index| StrokePoint {
            time: f64::from(index) * 8.,
            ..StrokePoint::new(-410.3 + f64::from(index) * 53.3, -154.8 + f64::from(index % 3) * 81.2, 0.83)
        })
        .collect()
}

#[test]
fn large_parallel_raster_matches_sequential_rows_at_same_coordinates() {
    let builtins = presets::builtin();
    let sampled = presets::find(&builtins, "Chalk").unwrap().brush.clone();
    let computed = BrushSettings { hardness: 0.15, noise: true, wet_edges: true, roundness: 0.8, ..Default::default() };
    for brush in [sampled, computed] {
        let brush = BrushSettings { size: 730., pressure_size: false, seed: 53, ..brush };
        let mut renderer = StrokeRenderer::new(&brush, None, 1.).record_dabs();
        renderer.push(&[points()[0]]);
        renderer.finish();
        let dab = renderer.dabs().first().unwrap();
        let rect = renderer.ctx.dab_rect(dab, false);
        assert!(rect.width() * rect.height() >= 128 * 1024);
        let (mut large, mut band) = (Vec::new(), Vec::new());
        renderer.ctx.rasterize(dab, false, rect, &mut large);
        let row_width = rect.width() as usize;
        for y in (rect.y0..rect.y1).step_by(16) {
            let rows = Rect::new(rect.x0, y, rect.x1, (y + 16).min(rect.y1));
            renderer.ctx.rasterize(dab, false, rows, &mut band);
            let start = (y - rect.y0) as usize * row_width;
            assert!(band.iter().zip(&large[start..]).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
    }
}

#[test]
fn direct_rgba8_matches_generic_composite_through_incremental_and_tail_updates() {
    let builtins = presets::builtin();
    let sampled = presets::find(&builtins, "Chalk").unwrap().brush.clone();
    let computed = BrushSettings { hardness: 1., ..Default::default() };
    let white_selection = Surface::with_default(PixelFormat::GRAY8, &[1.]);
    let mut pre = Surface::with_default(PixelFormat::RGBA8, &[0.14, 0.02, 0.66, 0.16]);
    pre.fill_rect(Rect::new(-430, -308, 510, 240), &[0.62, 0.32, 0.21, 0.61]);
    for (brush, color, opacity) in [(computed, [0.73, 0.27, 0.53, 1.], 1.), (sampled, [0.19, 0.48, 0.78, 0.7], 0.63)] {
        let brush = BrushSettings {
            size: 720.,
            spacing: 0.17,
            color,
            opacity,
            pressure_size: false,
            smoothing: Smoothing { amount: 0.27, catch_up_on_end: true, ..Default::default() },
            ..brush
        };
        let (mut fast, mut oracle) = (pre.clone(), pre.clone());
        let mut direct = StrokeRenderer::new(&brush, Some(pre.format()), 1.);
        let mut generic = direct.clone();
        for chunk in points().chunks(4) {
            direct.push(chunk);
            generic.push(chunk);
            assert_eq!(direct.composite(&pre, &mut fast, None, false, false), generic.composite(&pre, &mut oracle, Some(&white_selection), false, false));
            assert_eq!(fast, oracle);
            if let (Some(mut direct_tail), Some(mut generic_tail)) = (direct.tail_preview(), generic.tail_preview()) {
                let (mut fast_tail, mut oracle_tail) = (fast.clone(), oracle.clone());
                let fast_damage = direct_tail.composite(&pre, &mut fast_tail, None, false, false);
                let oracle_damage = generic_tail.composite(&pre, &mut oracle_tail, Some(&white_selection), false, false);
                assert_eq!(fast_damage, oracle_damage);
                assert_eq!(fast_tail, oracle_tail);
            }
        }
        direct.finish();
        generic.finish();
        assert_eq!(direct.composite(&pre, &mut fast, None, false, true), generic.composite(&pre, &mut oracle, Some(&white_selection), false, true));
        assert_eq!(fast, oracle);
    }
}

#[test]
fn large_eraser_and_locked_selection_match_one_shot_at_every_rgb_depth() {
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(Rect::new(-480, -450, 410, 260), &[0.67]);
    let pts = points();
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA8.with_sample(SampleType::U16), PixelFormat::RGBA32F] {
        let pre = Surface::with_default(fmt, &[0.49, 0.02, 0.64, 0.83]);
        for (erase, locked) in [(true, false), (false, true)] {
            let brush = BrushSettings { size: 520., opacity: 0.53, color: [0.73, 0.12, 0.92, 0.84], erase, pressure_size: false, ..Default::default() };
            let (mut interactive, mut one_shot) = (pre.clone(), pre.clone());
            let mut renderer = StrokeRenderer::new(&brush, Some(fmt), 1.);
            for chunk in pts.chunks(5) {
                renderer.push(chunk);
                renderer.composite(&pre, &mut interactive, Some(&selection), locked, false);
            }
            renderer.finish();
            renderer.composite(&pre, &mut interactive, Some(&selection), locked, false);
            render_stroke(&mut one_shot, &brush, &pts, Some(&selection), locked, 1.);
            assert_eq!(interactive, one_shot);
        }
    }
}
