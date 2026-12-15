//! Image stack statistics (Layer › Smart Objects › Stack Mode): a per-pixel, per-channel
//! statistic across N aligned images, e.g. median to remove passers-by or mean to reduce noise.
//!
//! Inputs are straight RGBA buffers of equal size. Only samples with alpha > 0 contribute; the
//! output alpha is the largest input alpha. Moments use the population definitions; skewness and
//! kurtosis are standardised (kurtosis is excess-free, a normal sample gives ≈ 3), scaled into
//! 0..=1 for display; entropy is the Shannon entropy (bits) of the 8-bit values over log2(N).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stat {
    Entropy,
    Kurtosis,
    Maximum,
    Mean,
    Median,
    Minimum,
    Range,
    Skewness,
    StandardDeviation,
    Summation,
    Variance,
}

// Reuse the bins across channels and pixels. Visit only occupied bins in
// first-sample order so the sum is reproducible across runs.
struct EntropyBins {
    counts: [usize; 256],
    used: [u8; 256],
}

impl EntropyBins {
    fn measure(&mut self, values: &[f32]) -> f32 {
        if values.len() < 2 {
            return 0.0;
        }
        let mut len = 0;
        for x in values {
            let bin = (x.clamp(0.0, 1.0) * 255.0).round() as u8;
            let count = &mut self.counts[bin as usize];
            if *count == 0 {
                self.used[len] = bin;
                len += 1;
            }
            *count += 1;
        }
        let n = values.len() as f32;
        let mut h = 0.0;
        for &bin in &self.used[..len] {
            let p = std::mem::take(&mut self.counts[bin as usize]) as f32 / n;
            h -= p * p.log2();
        }
        h / n.log2()
    }
}

fn stat(v: &mut [f32], s: Stat, bins: &mut EntropyBins) -> f32 {
    let n = v.len() as f32;
    if v.is_empty() {
        return 0.0;
    }
    match s {
        Stat::Entropy => return bins.measure(v),
        Stat::Summation => return v.iter().sum::<f32>(),
        Stat::Minimum => return v.iter().copied().fold(f32::MAX, f32::min),
        Stat::Maximum => return v.iter().copied().fold(f32::MIN, f32::max),
        Stat::Range => return v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min),
        Stat::Median => {
            let k = v.len();
            let (lower, middle, _) = v.select_nth_unstable_by(k / 2, f32::total_cmp);
            return if k % 2 == 1 { *middle } else { (lower.iter().copied().max_by(f32::total_cmp).unwrap_or(*middle) + *middle) / 2.0 };
        }
        Stat::Mean | Stat::Variance | Stat::StandardDeviation | Stat::Skewness | Stat::Kurtosis => {}
    }
    let mean = v.iter().sum::<f32>() / n;
    let m = |k: i32| v.iter().map(|x| (x - mean).powi(k)).sum::<f32>() / n;
    match s {
        Stat::Variance => m(2),
        Stat::StandardDeviation => m(2).sqrt(),
        Stat::Skewness => {
            let sd = m(2).sqrt();
            // Map −2..2 to 0..1 (0.5 = symmetric).
            if sd < 1e-6 { 0.5 } else { (m(3) / sd.powi(3) / 4.0 + 0.5).clamp(0.0, 1.0) }
        }
        Stat::Kurtosis => {
            let var = m(2);
            // 0..10 → 0..1.
            if var < 1e-12 { 0.0 } else { (m(4) / (var * var) / 10.0).clamp(0.0, 1.0) }
        }
        _ => mean,
    }
}

/// Combines `layers` (each `len` pixels) with statistic `s`.
pub fn combine(layers: &[Vec<[f32; 4]>], s: Stat) -> Vec<[f32; 4]> {
    let len = layers.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = vec![[0.0f32; 4]; len];
    let mut bins = EntropyBins { counts: [0; 256], used: [0; 256] };
    let mut samples: [Vec<f32>; 3] = Default::default();
    for (i, o) in out.iter_mut().enumerate() {
        for v in samples.iter_mut() {
            v.clear();
        }
        let mut alpha = 0.0f32;
        for l in layers {
            if let Some(p) = l.get(i)
                && p[3] > 0.0
            {
                for c in 0..3 {
                    samples[c].push(p[c]);
                }
                alpha = alpha.max(p[3]);
            }
        }
        if alpha <= 0.0 {
            continue;
        }
        for c in 0..3 {
            o[c] = stat(&mut samples[c], s, &mut bins).clamp(0.0, 1.0);
        }
        o[3] = alpha;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_bins_reset_and_preserve_quantization() {
        let mut bins = EntropyBins { counts: [0; 256], used: [0; 256] };
        let all: Vec<f32> = (0..256).map(|x| x as f32 / 255.0).collect();
        assert_eq!(bins.measure(&all), 1.0);
        assert_eq!(bins.measure(&[0.0]), 0.0);
        let values = [-1.0, 0.001, 0.0, 0.5, 1.3, 1.0];
        let expected = [3.0_f64, 1.0, 2.0].iter().map(|x| -(x / 6.0) * (x / 6.0).log2()).sum::<f64>() / 6_f64.log2();
        let actual = bins.measure(&values);
        assert!((actual as f64 - expected).abs() < 1e-6);
        assert_eq!(bins.measure(&[0.5, 0.5]), 0.0);
        assert_eq!(bins.measure(&values).to_bits(), actual.to_bits());
    }

    #[test]
    fn median_matches_sorted_stack() {
        let mut bins = EntropyBins { counts: [0; 256], used: [0; 256] };
        for k in 1..=257 {
            let mut v: Vec<_> = (0..k).map(|i| ((i * 79) % 31) as f32 / 31.0).collect();
            let actual = stat(&mut v, Stat::Median, &mut bins);
            v.sort_by(f32::total_cmp);
            let expected = if k % 2 == 1 { v[k / 2] } else { (v[k / 2 - 1] + v[k / 2]) / 2.0 };
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }

    fn px(v: f32) -> Vec<[f32; 4]> {
        vec![[v, v, v, 1.0]]
    }

    #[test]
    fn basic_statistics() {
        let layers = vec![px(0.1), px(0.9), px(0.2), px(0.3), px(0.1)];
        let at = |s| combine(&layers, s)[0][0];
        assert!((at(Stat::Mean) - 0.32).abs() < 1e-6);
        assert!((at(Stat::Median) - 0.2).abs() < 1e-6);
        assert_eq!(at(Stat::Minimum), 0.1);
        assert_eq!(at(Stat::Maximum), 0.9);
        assert!((at(Stat::Range) - 0.8).abs() < 1e-6);
        assert_eq!(at(Stat::Summation), 1.0); // clamped
        let var = at(Stat::Variance);
        assert!((at(Stat::StandardDeviation) - var.sqrt()).abs() < 1e-6);
        assert!(at(Stat::Skewness) > 0.5, "right-skewed");
        assert!(at(Stat::Entropy) > 0.0 && at(Stat::Entropy) <= 1.0);
        assert!(at(Stat::Kurtosis) > 0.0);
    }

    #[test]
    fn transparent_samples_are_ignored() {
        let layers = vec![vec![[0.5, 0.5, 0.5, 1.0]], vec![[1.0, 1.0, 1.0, 0.0]]];
        assert_eq!(combine(&layers, Stat::Mean)[0], [0.5, 0.5, 0.5, 1.0]);
        let empty = vec![vec![[1.0, 1.0, 1.0, 0.0]]];
        assert_eq!(combine(&empty, Stat::Mean)[0][3], 0.0);
    }

    #[test]
    fn median_removes_outlier() {
        let layers = vec![px(0.5), px(0.5), px(1.0)];
        assert_eq!(combine(&layers, Stat::Median)[0][0], 0.5);
    }
}
