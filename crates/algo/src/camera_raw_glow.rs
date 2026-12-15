//! Image-space light diffusion in Camera Raw's current working encoding.
//! Highlights contribute in proportion to coverage. Only the coloured light
//! travels, never the layer's coverage or hidden RGB.

use super::{CameraRaw, luma, par_rows};
use crate::fxutil::{gauss_blur_n, smoothstep};

/// A scalar highlight field. Average *after* gating so a small bright lamp
/// survives a coarse cell. Rectangular cells stretch the streak horizontally.
struct Field {
    light: Vec<f32>,
    width: usize,
    height: usize,
    dx: f32,
    dy: f32,
}

impl Field {
    fn new(source: &Stripe<'_>, sigma: f32, aspect: usize, threshold: f32) -> Self {
        // At least four samples per sigma when downsampling. Power-of-two
        // strides keep the cells aligned across stripe boundaries.
        let width = source.width;
        let sy = ((sigma / 4.0) as usize).max(1).ilog2();
        let sy = 1usize << sy;
        let height = (source.above.len() + source.current.len()) / width;
        // A streak narrower than one proxy pixel still needs its horizontal
        // span to shrink as the preview zooms out.
        let sx = ((sy * aspect) as f32 * (sigma / (sy as f32 * 0.82)).min(1.0)).round().max(1.0) as usize;
        let w = width.div_ceil(sx);
        let h = height.div_ceil(sy);
        // Align each wide horizontal light streak to its source instead of
        // the nearest grid cell. Normalized weights also cover partial cells.
        let dx = w as f32 / width as f32;
        let pos = |x: usize| {
            let u = ((x as f32 + 0.5) * dx - 0.5).clamp(0.0, (w - 1) as f32);
            let left = u as usize;
            (left, (left + 1).min(w - 1), u - left as f32)
        };
        let mut coverage = Vec::new();
        if aspect > 1 && sx > 1 {
            coverage.resize(w, 0.0);
            for x in 0..width {
                let (lo, hi, t) = pos(x);
                coverage[lo] += 1.0 - t;
                coverage[hi] += t;
            }
        }
        let mut light = vec![0.0; w * h];
        par_rows(&mut light, w, 1, |y, row| {
            let first = y * sy;
            let last = (first + sy).min(height);
            for i in first..last {
                let line = source.row(i);
                for (x, &[r, g, b, a]) in line.iter().enumerate() {
                    if a <= 0.0 {
                        continue;
                    }
                    let y = luma([r, g, b]).clamp(0.0, 1.0);
                    if y > threshold {
                        let light = a.min(1.0) * y * smoothstep(threshold, threshold + 0.15, y);
                        if coverage.is_empty() {
                            row[x / sx] += light;
                        } else {
                            let (lo, hi, t) = pos(x);
                            row[lo] += light * (1.0 - t);
                            row[hi] += light * t;
                        }
                    }
                }
            }
            for (x, v) in row.iter_mut().enumerate() {
                let span = coverage.get(x).copied().unwrap_or((width - x * sx).min(sx) as f32);
                *v /= span * (last - first) as f32;
            }
        });
        gauss_blur_n(&mut light, w, h, 1, (sigma / sy as f32).max(0.58));
        Self { light, width: w, height: h, dx: if coverage.is_empty() { 1.0 / sx as f32 } else { dx }, dy: 1.0 / sy as f32 }
    }

    fn sample(&self, x: usize, y: usize) -> f32 {
        let u = ((x as f32 + 0.5) * self.dx - 0.5).clamp(0.0, (self.width - 1) as f32);
        let v = ((y as f32 + 0.5) * self.dy - 0.5).clamp(0.0, (self.height - 1) as f32);
        let (i, j) = (u as usize, v as usize);
        let mix = |row| {
            let base: usize = row * self.width;
            let a = self.light[base + i];
            let b = self.light[base + (i + 1).min(self.width - 1)];
            a + (b - a) * (u - i as f32)
        };
        let top = mix(j);
        top + (mix((j + 1).min(self.height - 1)) - top) * (v - j as f32)
    }
}

struct Stripe<'a> {
    above: &'a [[f32; 4]],
    current: &'a [[f32; 4]],
    width: usize,
}

impl Stripe<'_> {
    fn row(&self, y: usize) -> &[[f32; 4]] {
        let start = y * self.width;
        if start < self.above.len() {
            &self.above[start..start + self.width]
        } else {
            let offset = start - self.above.len();
            &self.current[offset..offset + self.width]
        }
    }
}

pub(super) fn apply(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw) {
    if px.is_empty() || w.checked_mul(h) != Some(px.len()) || p.validate_optics().is_err() || !p.pixel_scale.is_finite() {
        return;
    }
    let radius = p.glow_radius * p.pixel_scale.clamp(0.01, 1.0);
    if p.glow_threshold == 100.0 {
        return;
    }
    apply_stripes(px, w, h, p, radius, 4_194_304);
}

fn apply_stripes(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw, radius: f32, limit: usize) {
    // Cover all three box passes and the bilinear footprint. Save only
    // the unmodified rows needed at the top of the next stripe.
    let halo = ((radius * 4.0).ceil() as usize).next_multiple_of(16);
    let rows = (limit / w).max(halo).next_multiple_of(16);
    let mut above = Vec::new();
    for start in (0..h).step_by(rows) {
        let end = (start + rows).min(h);
        let source = Stripe { above: &above, current: &px[start * w..(end + halo).min(h) * w], width: w };
        let field = |strength, scale, aspect| (strength > 0.0).then(|| Field::new(&source, radius * scale, aspect, p.glow_threshold * 0.01));
        let halation = field(p.film_halation, 0.42, 1);
        let bloom = field(p.lens_bloom, 1.0, 1);
        let streak = field(p.lens_streak, 0.14, 24);
        let offset = above.len() / w;
        if end < h {
            above.clear();
            above.extend_from_slice(&px[(end - halo) * w..end * w]);
        }
        par_rows(&mut px[start * w..end * w], w, 1, |y, row| {
            let y = y + offset;
            for (x, dst) in row.iter_mut().enumerate() {
                if dst[3] <= 0.0 {
                    continue;
                }
                let sample = |f: &Option<Field>| f.as_ref().map_or(0.0, |f| f.sample(x, y));
                // Protect light sources themselves and let red spill primarily
                // onto the dark side of the edge. Screen avoids clipping HDR.
                let l = luma([dst[0], dst[1], dst[2]]).clamp(0.0, 1.0);
                let threshold = p.glow_threshold * 0.01;
                let dark = 1.0 - smoothstep(threshold, threshold + 0.15, l);
                let red = sample(&halation) * p.film_halation * 0.014 * dark;
                let white = sample(&bloom) * p.lens_bloom * 0.009;
                let blue = sample(&streak) * p.lens_streak * 0.018;
                for (v, spill) in dst[..3].iter_mut().zip([red + blue * 0.26, red * 0.16 + blue * 0.62, red * 0.035 + blue]) {
                    let gain = (spill + white).min(1.0);
                    if gain > 0.0 {
                        *v += gain * (1.0 - v.clamp(0.0, 1.0));
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_raw::{develop, preview_halo};

    fn lamp(n: usize, size: usize) -> Vec<[f32; 4]> {
        let mut px = vec![[0.0, 0.0, 0.0, 1.0]; n * n];
        for row in px.chunks_exact_mut(n).skip((n - size) / 2).take(size) {
            row[(n - size) / 2..(n + size) / 2].fill([1.0; 4]);
        }
        px
    }

    #[test]
    fn legacy_neutral_and_new_settings_roundtrip_and_validate() {
        let old: CameraRaw = serde_json::from_str("{}").unwrap();
        assert!(old.is_identity());
        let p = CameraRaw { glow_radius: 55.0, glow_threshold: 43.0, ..old };
        assert!(p.is_identity());
        let p = CameraRaw { lens_bloom: 20.0, lens_streak: 30.0, film_halation: 40.0, ..p };
        assert_eq!(serde_json::from_value::<CameraRaw>(serde_json::to_value(&p).unwrap()).unwrap(), p);
        assert!(!p.is_identity() && p.has_spatial_optics());
        assert_eq!(preview_halo(&p), None);
        for key in ["filmHalation", "lensBloom", "lensStreak", "glowRadius", "glowThreshold"] {
            for bad in [-1, 101] {
                let invalid: CameraRaw = serde_json::from_value(serde_json::json!({(key):bad})).unwrap();
                assert!(invalid.validate().is_err());
            }
        }
        assert!(CameraRaw { glow_radius: 0.0, ..p.clone() }.validate().is_err());
        assert!(CameraRaw { glow_threshold: f32::NAN, ..p }.validate().is_err());
    }

    #[test]
    fn distinct_effects_and_coverage_in_float_and_bounded_develop() {
        let n = 192;
        let base = lamp(n, 16);
        let test = |p: CameraRaw, float| {
            let mut px = base.clone();
            develop(&mut px, n, n, &p, float);
            assert!(px.iter().all(|q| q[3] == 1.0));
            px
        };
        for float in [false, true] {
            let across = n * 96 + 108;
            let warm = test(CameraRaw { film_halation: 100.0, ..Default::default() }, float)[across];
            assert!(warm[0] > warm[1] && warm[1] > warm[2] && warm[0] > 0.05);
            let soft = test(CameraRaw { lens_bloom: 100.0, ..Default::default() }, float)[across];
            assert!(soft[0] > 0.01 && soft[0] == soft[1] && soft[1] == soft[2]);
            let streak = test(CameraRaw { lens_streak: 100.0, ..Default::default() }, float);
            assert!(streak[n * 96 + 144][2] > streak[n * 96 + 144][0]);
            assert_eq!(streak[n * 144 + 96], base[n * 144 + 96]);
            let p = CameraRaw { film_halation: 100.0, lens_bloom: 100.0, lens_streak: 100.0, ..Default::default() };
            assert_eq!(test(CameraRaw { glow_threshold: 100.0, ..p.clone() }, float), base);
            let mut hidden = base.clone();
            for q in &mut hidden {
                if q[0] > 0.0 {
                    q[3] = 0.0;
                }
            }
            let original = hidden.clone();
            develop(&mut hidden, n, n, &p, float);
            assert_eq!(hidden, original);
            let mut partial = base.clone();
            for q in &mut partial {
                q[3] = 0.5;
            }
            develop(&mut partial, n, n, &p, float);
            assert!(partial.iter().all(|q| q[3] == 0.5));
        }
    }

    #[test]
    fn streak_center_tracks_subcell_source_motion_away_from_edges() {
        for width in [3072, 3137] {
            for radius in [1.0, 24.0, 60.0, 100.0] {
                let p = CameraRaw { glow_radius: radius, lens_streak: 90.0, ..Default::default() };
                for x in [1460, 1486, 1487, 1488, 1489, 1512, 1535, 1536, 1556] {
                    let mut px = vec![[0.0, 0.0, 0.0, 1.0]; width];
                    px[x] = [1.0; 4];
                    apply(&mut px, width, 1, &p);
                    let mut total = 0.0;
                    let mut moment = 0.0;
                    for (i, q) in px.iter().enumerate() {
                        if i != x {
                            total += f64::from(q[2]);
                            moment += (i as f64 - x as f64) * f64::from(q[2]);
                        }
                    }
                    assert!(total > 0.0 && (moment / total).abs() < 0.01, "{width} {radius} {x}");
                }
            }
        }
    }

    #[test]
    fn stripe_seams_and_small_radii_match_single_pass() {
        let n = 135;
        let p = CameraRaw { film_halation: 65.0, lens_bloom: 45.0, lens_streak: 70.0, ..Default::default() };
        let mut empty = [];
        apply(&mut empty, 0, 0, &p);
        for radius in [1.0, 8.0, 16.0, 24.0] {
            let mut full = lamp(n, 45);
            let mut striped = full.clone();
            apply_stripes(&mut full, n, n, &p, radius, n * n);
            apply_stripes(&mut striped, n, n, &p, radius, 1);
            for (a, b) in full.iter().zip(striped) {
                for c in 0..4 {
                    assert!((a[c] - b[c]).abs() < 0.00001);
                }
            }
        }
    }

    #[test]
    fn optical_radius_tracks_proxy_and_does_not_clip_hdr() {
        let mut full = lamp(384, 48);
        let mut proxy = lamp(192, 24);
        let mut p = CameraRaw { film_halation: 60.0, lens_bloom: 70.0, lens_streak: 40.0, ..Default::default() };
        develop(&mut full, 384, 384, &p, true);
        p.pixel_scale = 0.5;
        develop(&mut proxy, 192, 192, &p, true);
        for (i, q) in proxy.iter().enumerate() {
            let base = i / 192 * 768 + i % 192 * 2;
            for c in 0..3 {
                let mean = [0, 1, 384, 385].into_iter().map(|offset| full[base + offset][c]).sum::<f32>() * 0.25;
                assert!((q[c] - mean).abs() < 0.06, "{i} {c} {mean} {}", q[c]);
            }
        }
        for n in [1, 2, 7] {
            let mut hdr = vec![[4.0, 2.0, 1.8, 0.7]; n];
            develop(&mut hdr, n, 1, &p, true);
            assert_eq!(hdr, vec![[4.0, 2.0, 1.8, 0.7]; n]);
        }
    }
}
