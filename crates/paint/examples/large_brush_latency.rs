//! Interactive CPU brush benchmark on a materialized 24 MP layer.
//! Run with `cargo run --release -p photocraft-paint --example large_brush_latency`.

use std::time::Instant;

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_paint::{BrushSettings, StrokePoint, StrokeRenderer, presets};
use photocraft_raster::Surface;

fn measure(pre: &Surface, points: &[StrokePoint], label: &str, brush: &BrushSettings) {
    let mut result = pre.clone();
    let mut renderer = StrokeRenderer::new(brush, Some(pre.format()), 1.);
    let mut frames = Vec::new();
    let mut raster_ms = 0.;
    let mut composite_ms = 0.;
    for chunk in points.chunks(4) {
        let start = Instant::now();
        renderer.push(chunk);
        let raster = start.elapsed();
        renderer.composite(pre, &mut result, None, false, false);
        let total = start.elapsed();
        raster_ms += raster.as_secs_f64() * 1000.;
        composite_ms += (total - raster).as_secs_f64() * 1000.;
        frames.push(total.as_secs_f64() * 1000.);
    }
    renderer.finish();
    renderer.composite(pre, &mut result, None, false, false);
    frames.sort_by(f64::total_cmp);
    let mut hash = 0xcbf29ce484222325_u64;
    for (_, pixels) in result.tiles() {
        for &byte in pixels.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    println!(
        "{label},{},{hash:016x},{raster_ms:.3},{composite_ms:.3},{:.3},{:.3},{:.3}",
        renderer.dab_count(),
        frames[frames.len() / 2],
        frames[(frames.len() * 95).div_ceil(100) - 1],
        frames[frames.len() - 1],
    );
}

fn main() {
    let mut pre = Surface::new(PixelFormat::RGBA8);
    pre.fill_rect(Rect::new(0, 0, 6000, 4000), &[0.8, 0.7, 0.6, 1.0]);
    let points: Vec<_> = (0..120)
        .map(|i| {
            let t = f64::from(i) / 119.;
            StrokePoint::new(1100. + t * 3800., 2000. + (t * 10.).sin() * 550., 1.)
        })
        .collect();
    let base = BrushSettings { color: [0.15, 0.23, 0.74, 1.], seed: 7, spacing: 0.15, pressure_size: false, ..Default::default() };
    let builtin = presets::builtin();
    let chalk = &presets::find(&builtin, "Chalk").expect("the built-in Chalk preset").brush;
    println!("case,dabs,pixel_fnv1a64,raster_ms,composite_ms,median_ms,p95_ms,max_ms");
    for _ in 0..5 {
        for (label, size, hardness) in
            [("hard-120", 120., 1.), ("hard-550", 550., 1.), ("hard-1000", 1000., 1.), ("soft-1000", 1000., 0.), ("hard-2000", 2000., 1.)]
        {
            measure(&pre, &points, label, &BrushSettings { size, hardness, ..base.clone() });
        }
        measure(&pre, &points, "chalk-1000", &BrushSettings { size: 1000., pressure_size: false, seed: 7, ..chalk.clone() });
    }
}
