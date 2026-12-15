//! Camera Raw's manual optics and image-space depth-of-field controls.

use crate::blur2::{Prefix, Spans, polygon_radius};
use crate::camera_raw::{CameraRaw, LensBokeh};
use crate::fxutil::smoothstep;
use crate::photo_util::{linear_to_srgb, par_rows, srgb_to_linear};

pub(super) fn apply(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw) {
    let center = [(w as f32 - 1.0) * 0.5, (h as f32 - 1.0) * 0.5];
    let distortion = finite(p.optics_distortion, 0.0).clamp(-100.0, 100.0) * 0.0042;
    if distortion != 0.0 && w > 2 && h > 2 {
        let source = px.to_vec();
        par_rows(&mut px[w..(h - 1) * w], w, 1, |y, row| {
            let y = y + 1;
            let dy = y as f32 - center[1];
            let wy = 1.0 - (dy / center[1]).powi(2);
            for (x, dst) in row.iter_mut().enumerate().take(w - 1).skip(1) {
                let dx = x as f32 - center[0];
                // Keep each ray from the centre on itself and pin the entire border.
                // With |distortion| < 1/2 the source radius increases along each ray.
                let radial = 1.0 - distortion * (1.0 - (dx / center[0]).powi(2)) * wy;
                let pos = [center[0] + dx * radial, center[1] + dy * radial];
                if pos != [x as f32, y as f32] {
                    *dst = straight(sample(w, h, pos, |i| premultiply(source[i])), *dst);
                }
            }
        });
    }
    let shift = finite(p.film_color_shift, 0.0).clamp(-100.0, 100.0) * 0.0002;
    if shift != 0.0 {
        let source = px.to_vec();
        par_rows(px, w, 1, |y, row| {
            let dy = (y as f32 - center[1]) * shift;
            for (x, dst) in row.iter_mut().enumerate() {
                if dst[3] <= 0.0 {
                    continue;
                }
                let dx = (x as f32 - center[0]) * shift;
                let (x, y) = (x as f32, y as f32);
                dst[0] = sample_channel(&source, w, h, [x - dx, y - dy], 0, dst[0]);
                dst[2] = sample_channel(&source, w, h, [x + dx, y + dy], 2, dst[2]);
            }
        });
    }
    if p.lens_blur_active() && p.lens_blur_amount.is_finite() {
        blur(px, w, h, p);
    }
    let vignette = finite(p.optics_vignette, 0.0).clamp(-100.0, 100.0) * 0.015;
    if vignette == 0.0 {
        return;
    }
    let diagonal_sq = (center[0] * center[0] + center[1] * center[1]).max(1.0);
    let curves = p.color_spaces.working_curves();
    par_rows(px, w, 1, |y, row| {
        let dy = y as f32 - center[1];
        for (x, dst) in row.iter_mut().enumerate() {
            let dx = x as f32 - center[0];
            let radius_sq = (dx * dx + dy * dy) / diagonal_sq;
            let gain = (vignette * smoothstep(0.2, 1.0, radius_sq)).exp2();
            for (c, v) in dst[..3].iter_mut().enumerate() {
                // Require no encode/decode round trip in the unaffected center.
                if gain != 1.0 && *v > 0.0 {
                    *v = match curves.and_then(|curves| curves.get(c)) {
                        Some(curve) => curve.eval_inverse(curve.eval(*v) * gain),
                        None => linear_to_srgb(srgb_to_linear(*v) * gain),
                    };
                }
            }
        }
    });
}

fn finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn premultiply(p: [f32; 4]) -> [f32; 4] {
    if p[3] <= 0.0 {
        return [0.0; 4];
    }
    [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]
}

fn straight(p: [f32; 4], fallback: [f32; 4]) -> [f32; 4] {
    if p[3] > 0.0 { [p[0] / p[3], p[1] / p[3], p[2] / p[3], p[3]] } else { [fallback[0], fallback[1], fallback[2], p[3]] }
}

/// Edges extend their nearest texel. RGBA is interpolated in premultiplied form.
#[inline]
fn sample<const N: usize>(w: usize, h: usize, [x, y]: [f32; 2], load: impl Fn(usize) -> [f32; N]) -> [f32; N] {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (ix, iy) = (x as usize, y as usize);
    let (nx, ny) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let a = load(iy * w + ix);
    let b = load(iy * w + nx);
    let c = load(ny * w + ix);
    let d = load(ny * w + nx);
    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
}

#[inline]
fn sample_channel(source: &[[f32; 4]], w: usize, h: usize, pos: [f32; 2], channel: usize, original: f32) -> f32 {
    let [delta, coverage] = sample(w, h, pos, |i| {
        let px = source[i];
        if px[3] > 0.0 { [(px[channel] - original) * px[3], px[3]] } else { [0.0; 2] }
    });
    // Difference form keeps uniform colours bit-for-bit, including partial alpha.
    if coverage > 0.0 { original + delta / coverage } else { original }
}

/// An aperture over a reduced image provides dense, bounded samples for big
/// radii. Sliding spans reuse the same disk/polygon kernels as Lens Blur.
fn blur(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw) {
    let short = w.min(h) as f32;
    let radius = short * p.lens_blur_amount.clamp(0.0, 100.0) * 0.0003;
    if radius < 0.05 {
        return;
    }
    let focus = [
        (w as f32 - 1.0) * finite(p.lens_blur_focus_x, 50.0).clamp(0.0, 100.0) * 0.01,
        (h as f32 - 1.0) * finite(p.lens_blur_focus_y, 50.0).clamp(0.0, 100.0) * 0.01,
    ];
    let inner = short * finite(p.lens_blur_focus_range, 25.0).clamp(0.0, 100.0) * 0.005;
    let outer = inner + short * 0.25;
    let amount_at = |x: f32, y: f32| {
        let dx = x - focus[0];
        let dy = y - focus[1];
        smoothstep(inner, outer, (dx * dx + dy * dy).sqrt())
    };
    let highlights = finite(p.lens_blur_highlights, 0.0).clamp(0.0, 100.0) * 0.025;
    let stride = (radius / 8.0).ceil() as usize;
    let (bw, bh) = (w.div_ceil(stride), h.div_ceil(stride));
    let mut data = vec![0.0; bw * bh * 4];
    par_rows(&mut data, bw, 4, |by, row| {
        for (bx, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (left, top) = (bx * stride, by * stride);
            let (right, bottom) = (left.saturating_add(stride).min(w), top.saturating_add(stride).min(h));
            for iy in top..bottom {
                for ix in left..right {
                    let premult = premultiply(px[iy * w + ix]);
                    let mut gain = 1.0;
                    if highlights > 0.0 && premult[3] > 0.0 {
                        let brightness = premult[0].max(premult[1]).max(premult[2]) / premult[3];
                        gain += highlights * smoothstep(0.75, 1.05, brightness);
                    }
                    for c in 0..3 {
                        out[c] += premult[c] * gain;
                    }
                    out[3] += premult[3];
                }
            }
            let count = ((right - left) * (bottom - top)) as f32;
            for c in out {
                *c /= count;
            }
        }
    });
    const LEVELS: usize = 4;
    let coarse_radius = radius / stride as f32;
    let kernels: [Spans; LEVELS + 1] = std::array::from_fn(|i| {
        // 1-pixel aperture has no neighbor. The original sample is blended in
        // below, so even a fractional radius has a smooth transition.
        let r = if i == 0 { 0.0 } else { (coarse_radius * i as f32 / LEVELS as f32).max(1.2) };
        Spans::new(r, |x, y| match p.lens_blur_bokeh {
            LensBokeh::Circle => x * x + y * y <= 1.0,
            shape => {
                let sides = match shape {
                    LensBokeh::Hexagon => 6,
                    _ => 8,
                };
                let limit = polygon_radius(y.atan2(x), sides, std::f32::consts::FRAC_PI_2);
                x * x + y * y <= limit * limit
            }
        })
    });
    let kernel_average = |pre: &Prefix, x: usize, relative_y: usize, y: usize, out: &mut [f32]| {
        let xc = ((x as f32 + 0.5) * stride as f32).min(w as f32) - 0.5;
        let yc = ((y as f32 + 0.5) * stride as f32).min(h as f32) - 0.5;
        let level = amount_at(xc, yc) * LEVELS as f32;
        let low = level as usize;
        let mut a = [0.0; 4];
        pre.mean(&kernels[low], x as i32, relative_y as i32, &mut a);
        if level.fract() > 0.0 && low < LEVELS {
            let mut b = [0.0; 4];
            pre.mean(&kernels[low + 1], x as i32, relative_y as i32, &mut b);
            for c in 0..4 {
                a[c] += (b[c] - a[c]) * f64::from(level.fract());
            }
        }
        for (v, mean) in out.iter_mut().zip(a) {
            *v = mean as f32;
        }
    };
    // Prefix sums use f64. Construct once per row band so a small radius on a
    // large image does not allocate another full-resolution buffer of doubles.
    const BAND: usize = 32;
    const BORDER: usize = 8;
    if stride == 1 {
        for top in (0..h).step_by(BAND) {
            let bottom = top.saturating_add(BAND).min(h);
            let first = top.saturating_sub(BORDER);
            let last = bottom.saturating_add(BORDER).min(h);
            let pre = Prefix::new(&data[first * w * 4..last * w * 4], w, last - first, 4);
            par_rows(&mut px[top * w..bottom * w], w, 1, |dy, row| {
                let y = top + dy;
                for (x, q) in row.iter_mut().enumerate() {
                    let amount = amount_at(x as f32, y as f32);
                    if amount > 0.0 && q[3] > 0.0 {
                        let mut blurred = [0.0; 4];
                        kernel_average(&pre, x, y - first, y, &mut blurred);
                        blend_blur(q, blurred, (amount * radius).min(1.0));
                    }
                }
            });
        }
        return;
    }
    let mut blurred = vec![[0.0; 4]; bw * bh];
    for top in (0..bh).step_by(BAND) {
        let bottom = top.saturating_add(BAND).min(bh);
        let first = top.saturating_sub(BORDER);
        let last = bottom.saturating_add(BORDER).min(bh);
        let pre = Prefix::new(&data[first * bw * 4..last * bw * 4], bw, last - first, 4);
        par_rows(&mut blurred[top * bw..bottom * bw], bw, 1, |dy, row| {
            let y = top + dy;
            for (x, q) in row.iter_mut().enumerate() {
                kernel_average(&pre, x, y - first, y, q);
            }
        });
    }
    let rescale = |v: usize| (v as f32 + 0.5) / stride as f32 - 0.5;
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            let amount = amount_at(x as f32, y as f32);
            if amount > 0.0 && q[3] > 0.0 {
                let sample = sample(bw, bh, [rescale(x), rescale(y)], |i| blurred[i]);
                let mix = smoothstep(0.0, 1.0, amount * coarse_radius);
                blend_blur(q, sample, mix);
            }
        }
    });
}

fn blend_blur(q: &mut [f32; 4], average: [f32; 4], mix: f32) {
    let blurred = straight(average, *q);
    for (v, blur) in q[..3].iter_mut().zip(blurred) {
        *v += (blur - *v) * mix;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_raw::{develop, preview_halo};

    #[test]
    fn legacy_settings_and_disabled_blur_keep_original_samples() {
        let legacy: CameraRaw = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(legacy, CameraRaw::default());
        assert!(legacy.is_identity());
        assert_eq!(preview_halo(&legacy), Some(0));
        let p = CameraRaw { lens_blur_amount: 100.0, lens_blur_bokeh: LensBokeh::Octagon, ..legacy };
        assert!(p.is_identity());
        assert_eq!(preview_halo(&p), Some(0));
        let p = CameraRaw { lens_blur_enabled: true, lens_blur_amount: 0.0, ..p };
        assert!(p.is_identity());
        let invalid = CameraRaw { lens_blur_focus_x: f32::NAN, ..p };
        assert!(invalid.validate_optics().is_err());
    }

    #[test]
    fn radial_geometry_moves_alpha_without_mixing_hidden_rgb() {
        let (w, h) = (101, 81);
        let mut px = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                px.push(if x <= 20 { [0.0, 1.0, 0.0, 0.0] } else { [1.0, 0.0, 0.0, 1.0] });
            }
        }
        let p = CameraRaw { optics_distortion: 100.0, ..Default::default() };
        let center = px[40 * w + 50];
        assert_eq!(preview_halo(&p), None);
        develop(&mut px, w, h, &p, false);
        assert_eq!(px[40 * w + 50], center);
        let edge = px.iter().find(|q| q[3] > 0.0 && q[3] < 1.0).unwrap();
        assert_eq!(&edge[..3], &[1.0, 0.0, 0.0]);
    }

    #[test]
    fn distortion_pins_every_edge_and_changes_center_scale_symmetrically() {
        let (w, h) = (201, 101);
        let pixels: Vec<_> = (0..w * h).map(|i| [(i % w) as f32 / (w - 1) as f32, (i / w) as f32 / (h - 1) as f32, 0.25, 1.0]).collect();
        let mut barrel = pixels.clone();
        let mut pincushion = pixels.clone();
        develop(&mut barrel, w, h, &CameraRaw { optics_distortion: 100.0, ..Default::default() }, true);
        develop(&mut pincushion, w, h, &CameraRaw { optics_distortion: -100.0, ..Default::default() }, true);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                    assert_eq!(barrel[i], pixels[i]);
                    assert_eq!(pincushion[i], pixels[i]);
                }
                for warped in [&barrel, &pincushion] {
                    if x > 0 {
                        assert!(warped[i][0] > warped[i - 1][0], "no repeated edge texels or folds");
                    }
                    if y > 0 {
                        assert!(warped[i][1] > warped[i - w][1], "no repeated edge texels or folds");
                    }
                }
                for c in 0..2 {
                    assert!((barrel[i][c] + pincushion[i][c] - 2.0 * pixels[i][c]).abs() < 1e-6);
                }
            }
        }
        let center = 50 * w + 100;
        let center_derivative = |warped: &[[f32; 4]]| (warped[center + 1][0] - warped[center][0]) * (w - 1) as f32;
        assert!((0.57..0.59).contains(&center_derivative(&barrel)));
        assert!((1.41..1.43).contains(&center_derivative(&pincushion)));
        assert_eq!(barrel[center], pixels[center]);
        assert_eq!(pincushion[center], pixels[center]);
    }

    #[test]
    fn optical_vignette_preserves_center_and_alpha() {
        let mut flat = vec![[0.5, 0.5, 0.5, 0.3]; 25];
        let p = CameraRaw { optics_vignette: -100.0, ..Default::default() };
        assert_eq!(preview_halo(&p), None);
        develop(&mut flat, 5, 5, &p, false);
        assert!(flat[0][0] < 0.4);
        assert_eq!(flat[12], [0.5, 0.5, 0.5, 0.3]);
        assert!(flat.iter().all(|p| p[3] == 0.3));
    }

    #[test]
    fn chromatic_aberration_has_opposing_center_relative_fringes_and_keeps_green() {
        let (w, h) = (401, 301);
        let pixels: Vec<_> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let v = if (70..=330).contains(&x) && (38..=262).contains(&y) { 1.0 } else { 0.0 };
                [v, v, v, 0.7]
            })
            .collect();
        let p: CameraRaw = serde_json::from_value(serde_json::json!({"filmColorShift":100})).unwrap();
        assert!(p.has_optical_resampling());
        assert_eq!(preview_halo(&p), None);
        let mut positive = pixels.clone();
        let mut negative = pixels.clone();
        develop(&mut positive, w, h, &p, true);
        develop(&mut negative, w, h, &CameraRaw { film_color_shift: -100.0, ..p }, true);
        for (pos, (neg, src)) in positive.iter().zip(negative.iter().zip(pixels)) {
            assert_eq!(pos[0], neg[2]);
            assert_eq!(pos[2], neg[0]);
            assert_eq!([pos[1], pos[3]], [src[1], src[3]]);
            assert_eq!([neg[1], neg[3]], [src[1], src[3]]);
        }
        for outside in [150 * w + 68, 150 * w + 332, 37 * w + 200, 263 * w + 200] {
            assert_eq!(positive[outside], [1.0, 0.0, 0.0, 0.7]);
        }
        for inside in [150 * w + 70, 150 * w + 330, 38 * w + 200, 262 * w + 200] {
            assert_eq!(positive[inside], [1.0, 1.0, 0.0, 0.7]);
        }
        assert_eq!(positive[150 * w + 200], [1.0, 1.0, 1.0, 0.7]);
    }

    #[test]
    fn chromatic_aberration_preserves_uniform_hdr_color_and_ignores_hidden_rgb() {
        let alpha = |i: usize| (i % 13) as f32 / 12.0;
        let mut flat: Vec<_> = (0..121 * 79).map(|i| [0.125, 0.375, 2.25, alpha(i)]).collect();
        let p = CameraRaw { film_color_shift: 100.0, ..Default::default() };
        let source = flat.clone();
        develop(&mut flat, 121, 79, &p, true);
        assert_eq!(flat, source);
        for q in &mut flat {
            if q[3] == 0.0 {
                *q = [5.0, 10.0, 15.0, 0.0];
            }
        }
        let source = flat.clone();
        develop(&mut flat, 121, 79, &p, true);
        assert_eq!(flat, source);
    }

    #[test]
    fn manual_focus_preserves_sharp_region_and_rebalances_highlights_in_aperture() {
        let (w, h) = (321, 319);
        let origin = [0.04, 0.04, 0.04, 0.8];
        let highlight = [0.98, 0.98, 0.98, 0.8];
        let focus = 159 * w + 160;
        let outside = 159 * w + 35;
        let mut input = vec![origin; w * h];
        input[focus] = highlight;
        input[outside] = highlight;
        let p = CameraRaw { lens_blur_enabled: true, lens_blur_amount: 100.0, ..Default::default() };
        assert_eq!(preview_halo(&p), None);
        let mut circle = input.clone();
        develop(&mut circle, w, h, &p, true);
        assert_eq!(&circle[focus - 1..=focus + 1], &input[focus - 1..=focus + 1]);
        assert!(circle[outside][0] < 0.2 && circle[outside + 3][0] > origin[0]);
        let mut hexagon = input.clone();
        develop(&mut hexagon, w, h, &CameraRaw { lens_blur_bokeh: LensBokeh::Hexagon, ..p.clone() }, true);
        assert_ne!(hexagon, circle);
        develop(&mut input, w, h, &CameraRaw { lens_blur_highlights: 100.0, ..p }, true);
        assert!(input[outside + 3][0] > circle[outside + 3][0]);
        assert!(circle.iter().chain(&hexagon).chain(&input).all(|q| q[3] == 0.8));
    }
}
