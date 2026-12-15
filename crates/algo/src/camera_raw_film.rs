//! Pointwise film-colour tables sampled from the Fotufilm CPU engine.
use crate::camera_raw::CameraRaw;
use crate::camera_raw_color::validate_float_profile;
use crate::camera_raw_lut::sample;
use crate::photo_util::par_rows;
use photocraft_cms::{Builtin, Transform, cached};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

const SIDE: usize = 33;
const TABLE_BYTES: usize = SIDE.pow(3) * 3 * 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilmCategory {
    ColorNegative,
    ColorReversal,
    Monochrome,
    MotionPicture,
    Instant,
    Infrared,
}

macro_rules! define_film_catalog {
    ($($stock:ident: $id:literal, $asset:literal, $label:literal, $category:ident;)*) => {
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub enum FilmSimulation {
            #[default]
            #[serde(rename = "none")]
            None,
            $(#[serde(rename = $id)] $stock,)*
        }

        impl FilmSimulation {
            pub const STOCKS: &'static [Self] = &[$(Self::$stock,)*];

            pub const fn id(self) -> &'static str {
                match self {
                    Self::None => "none",
                    $(Self::$stock => $id,)*
                }
            }

            pub const fn label(self) -> &'static str {
                match self {
                    Self::None => "None",
                    $(Self::$stock => $label,)*
                }
            }

            pub const fn category(self) -> Option<FilmCategory> {
                match self {
                    Self::None => None,
                    $(Self::$stock => Some(FilmCategory::$category),)*
                }
            }

            fn table(self) -> Option<&'static [f32]> {
                match self {
                    Self::None => None,
                    $(Self::$stock => {
                        static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
                        let bytes: &[u8; TABLE_BYTES] = include_bytes!(concat!("../assets/fotufilm/", $asset, ".rgb16le"));
                        Some(TABLE.get_or_init(|| bytes.as_chunks::<2>().0.iter().map(|&word| f32::from(u16::from_le_bytes(word)) / 65535.0).collect()))
                    },)*
                }
            }
        }
    };
}

include!("camera_raw_film_catalog.rs");

pub(super) fn validate(params: &CameraRaw) -> Result<(), String> {
    for (key, value, min) in [
        ("filmSimulationAmount", params.film_simulation_amount, 0.0),
        ("filmToneAmount", params.film_tone_amount, 0.0),
        ("filmColorAmount", params.film_color_amount, 0.0),
        ("filmFade", params.film_fade, 0.0),
        ("filmWarmth", params.film_warmth, -100.0),
        ("filmHighlightSoftness", params.film_highlight_softness, 0.0),
    ] {
        if !(min..=100.0).contains(&value) {
            return Err(format!("{key} must be between {min} and 100"));
        }
    }
    Ok(())
}

/// Independent strengths for the luma and chroma changes made by the stock,
/// plus optional finishing in the stock's encoded sRGB domain.
struct Finish {
    tone: f32,
    color: f32,
    fade: f32,
    warmth: f32,
    shoulder: f32,
}

impl Finish {
    fn new(p: &CameraRaw) -> Option<Self> {
        if p.film_tone_amount == 100.0 && p.film_color_amount == 100.0 && p.film_fade == 0.0 && p.film_warmth == 0.0 && p.film_highlight_softness == 0.0 {
            return None;
        }
        Some(Self {
            tone: p.film_tone_amount * 0.01,
            color: p.film_color_amount * 0.01,
            fade: p.film_fade * 0.0016,
            warmth: p.film_warmth * 0.0009,
            shoulder: p.film_highlight_softness * 0.008,
        })
    }

    fn apply(&self, base: [f32; 3], developed: [f32; 3]) -> [f32; 3] {
        let luma = |rgb: [f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let tone_delta = (luma(developed) - luma(base)) * (self.tone - self.color);
        let mut rgb = std::array::from_fn(|i| base[i] + (developed[i] - base[i]) * self.color + tone_delta);
        // Smooth shoulder beginning at 60% luma. A common scale preserves hue.
        let y = luma(rgb);
        let excess = (y - 0.6).max(0.0);
        let gain = if self.shoulder > 0.0 && excess > 0.0 { (0.6 + excess / (1.0 + self.shoulder * excess)) / y } else { 1.0 };
        let mid = y.clamp(0.0, 1.0);
        let warm = self.warmth * 4.0 * mid * (1.0 - mid);
        for (channel, shift) in rgb.iter_mut().zip([warm, 0.0, -warm]) {
            let value = *channel * gain + shift;
            *channel = (value + self.fade * (1.0 - value)).clamp(0.0, 1.0);
        }
        rgb
    }
}

pub(super) struct FilmTransform {
    finish: Option<Finish>,
    table: &'static [f32],
    amount: f32,
    conversion: Option<(Arc<Transform>, Arc<Transform>)>,
}

impl FilmTransform {
    pub(super) fn new(params: &CameraRaw, float: bool) -> Result<Option<Self>, String> {
        if !params.film_simulation_active() {
            return Ok(None);
        }
        let Some(table) = params.film_simulation.table() else { return Ok(None) };
        Self::for_space(table, params, float).map(Some)
    }

    fn for_space(table: &'static [f32], params: &CameraRaw, float: bool) -> Result<Self, String> {
        let spaces = &params.color_spaces;
        let srgb = Builtin::Srgb.profile();
        let source = (spaces.working.profile().is_none() && !spaces.source_profile.is_empty()).then(|| spaces.source()).transpose()?;
        let working = spaces.working.profile().or(source.as_deref()).unwrap_or(srgb);
        let conversion = if srgb.content_hash() == working.content_hash() {
            None
        } else {
            if float {
                validate_float_profile(working)?;
            }
            let into_srgb = cached(working, srgb, Default::default()).map_err(|error| error.to_string())?;
            let out_of_srgb = cached(srgb, working, Default::default()).map_err(|error| error.to_string())?;
            if !matches!(into_srgb.inputs(), 1 | 3) || into_srgb.outputs() != 3 || out_of_srgb.inputs() != 3 || !matches!(out_of_srgb.outputs(), 1 | 3) {
                return Err("Invalid Fotufilm profile transform channels".into());
            }
            Some((into_srgb, out_of_srgb))
        };
        Ok(Self { table, amount: params.film_simulation_amount * 0.01, finish: Finish::new(params), conversion })
    }

    fn sample_sdr(&self, srgb: [f32; 3]) -> [f32; 3] {
        let mut developed = sample(self.table, SIDE, srgb, true);
        if let Some(finish) = &self.finish {
            developed = finish.apply(srgb.map(|v| v.clamp(0.0, 1.0)), developed);
        }
        // Preserve the out-of-range component when a float image exceeds the SDR table.
        std::array::from_fn(|c| srgb[c] + (developed[c] - srgb[c].clamp(0.0, 1.0)) * self.amount)
    }

    fn rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        let Some((into_srgb, out_of_srgb)) = &self.conversion else {
            return self.sample_sdr(rgb);
        };
        let mut encoded = [0.0; 3];
        into_srgb.eval(&rgb[..into_srgb.inputs()], &mut encoded);
        let developed = self.sample_sdr(encoded);
        let mut output = [0.0; 3];
        out_of_srgb.eval(&developed, &mut output);
        if out_of_srgb.outputs() == 1 { [output[0]; 3] } else { output }
    }

    pub(super) fn apply(&self, pixels: &mut [[f32; 4]], width: usize) {
        par_rows(pixels, width, 1, |_, row| {
            for pixel in row {
                if pixel[3] > 0.0 {
                    let rgb = self.rgb([pixel[0], pixel[1], pixel[2]]);
                    pixel[..3].copy_from_slice(&rgb);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_raw::{develop, preview_halo};
    use crate::camera_raw_color::RgbSpace;
    use crate::camera_raw_lut::ColorLookup;
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn every_fotufilm_stock_round_trips_and_renders_a_distinct_color_transform() {
        let source = [[0.1, 0.3, 0.5, 0.2], [0.7, 0.5, 0.2, 1.0], [0.2, 0.7, 0.4, 0.7], [0.5, 0.2, 0.7, 1.0], [0.5, 0.5, 0.5, 1.0], [0.0, 1.0, 0.5, 0.0]];
        let mut transforms = HashSet::new();
        assert_eq!(FilmSimulation::STOCKS.len(), 47);
        for &stock in FilmSimulation::STOCKS {
            let params: CameraRaw = serde_json::from_value(json!({ "filmSimulation": stock.id() })).unwrap();
            assert_eq!(params.film_simulation, stock);
            assert_eq!(serde_json::to_value(&params).unwrap()["filmSimulation"], stock.id());
            assert!(stock.category().is_some());
            let mut rendered = source;
            develop(&mut rendered, 3, 2, &params, true);
            assert_eq!(rendered.map(|pixel| pixel[3]), source.map(|pixel| pixel[3]));
            assert_eq!(rendered[5], source[5]);
            assert_ne!(rendered, source, "{}", stock.id());
            assert!(transforms.insert(rendered.map(|pixel| pixel.map(f32::to_bits))), "{}", stock.id());
            if stock.category() == Some(FilmCategory::Monochrome) {
                for pixel in &rendered[..5] {
                    assert!((pixel[0] - pixel[1]).abs().max((pixel[1] - pixel[2]).abs()) <= 1.0 / 65535.0, "{}: {pixel:?}", stock.id());
                }
            }
        }
    }

    #[test]
    fn stock_matches_upstream_grid_and_strength_preserves_alpha_and_hdr() {
        for (name, expected) in [("velvia50", [27516, 27833, 27508]), ("provia100F", [28113, 27809, 27762])] {
            let mut p: CameraRaw = serde_json::from_value(json!({"filmSimulation":name})).unwrap();
            assert_eq!(serde_json::to_value(&p).unwrap()["filmSimulation"], name);
            assert_eq!(preview_halo(&p), Some(0));
            let src = [[0.5, 0.5, 0.5, 0.4], [0.2, 0.3, 0.4, 0.0], [1.0, 0.5, 0.5, 1.0], [2.2, 0.5, 0.5, 0.8]];
            let mut full = src;
            develop(&mut full, 4, 1, &p, true);
            for (actual, expected) in full[0][..3].iter().zip(expected) {
                assert_eq!((*actual * 65535.0).round() as u32, expected);
            }
            assert_eq!(full[1], src[1]);
            assert_eq!(full.map(|pixel| pixel[3]), src.map(|pixel| pixel[3]));
            assert!((full[3][0] - full[2][0] - 1.2).abs() < 1e-5);
            p.film_simulation_amount = 50.0;
            let mut half = src;
            develop(&mut half, 4, 1, &p, true);
            for ((a, b), c) in half[0].into_iter().zip(src[0]).zip(full[0]) {
                assert!((a - 0.5 * (b + c)).abs() < 1e-6);
            }
            p.film_simulation_amount = 0.0;
            assert!(p.is_identity());
            develop(&mut half, 4, 1, &p, true);
            assert_ne!(half, src);
            let mut zero = src;
            develop(&mut zero, 4, 1, &p, true);
            assert_eq!(zero, src);
        }
    }

    #[test]
    fn film_tuning_is_neutral_by_default_and_respects_master_and_alpha() {
        let source = [[0.44, 0.54, 0.37, 0.6], [0.94, 0.92, 0.91, 1.0], [0.4, 0.7, 0.2, 0.0]];
        let render = |p: &CameraRaw| {
            let mut pixels = source;
            develop(&mut pixels, 3, 1, p, true);
            pixels
        };
        let old: CameraRaw = serde_json::from_value(json!({"filmSimulation":"acros100"})).unwrap();
        let mono = render(&old);
        assert!((mono[0][0] - mono[0][1]).abs() < 0.0001);
        let mut p = CameraRaw { film_color_amount: 0.0, ..old.clone() };
        let restored = render(&p);
        assert!(((restored[0][0] - restored[0][1]) - (source[0][0] - source[0][1])).abs() < 1e-5);
        p.film_tone_amount = 0.0;
        p.color_spaces.source_profile = Builtin::DisplayP3.id().into();
        assert!(p.is_identity());
        assert_eq!(render(&p), source);
        p.color_spaces.source_profile.clear();
        p.film_fade = 55.0;
        p.film_warmth = -30.0;
        p.film_highlight_softness = 80.0;
        let tuned = render(&p);
        assert!(tuned[0][0] > source[0][0]);
        assert!(tuned[1][1] < source[1][1]);
        assert_eq!(tuned[2], source[2]);
        assert_eq!(tuned[0][3], source[0][3]);
        p.film_simulation_amount = 50.0;
        let half = render(&p);
        for c in 0..3 {
            assert!((half[0][c] - (source[0][c] + tuned[0][c]) * 0.5).abs() < 1e-6);
        }
        p.film_simulation_amount = 0.0;
        assert_eq!(render(&p), source);
        p.film_simulation_amount = 100.0;
        p.film_simulation = FilmSimulation::None;
        assert_eq!(render(&p), source);
        p.film_warmth = f32::NAN;
        assert!(p.validate().is_err());
    }

    #[test]
    fn film_stage_respects_profile_context_and_independent_user_lut() {
        let p = CameraRaw { film_simulation: FilmSimulation::Velvia50, ..Default::default() };
        let source = [0.27, 0.5, 0.65, 0.75];
        let srgb = Builtin::Srgb.profile();
        let p3 = Builtin::DisplayP3.profile();
        let to_p3 = cached(srgb, p3, Default::default()).unwrap();
        let mut encoded = [0.0, 0.0, 0.0, source[3]];
        to_p3.eval(&source[..3], &mut encoded[..3]);
        let mut srgb_render = [source];
        develop(&mut srgb_render, 1, 1, &p, true);
        let mut expected = [0.0, 0.0, 0.0, source[3]];
        to_p3.eval(&srgb_render[0][..3], &mut expected[..3]);
        let compare = |pixel: [f32; 4]| {
            for (a, b) in pixel.into_iter().zip(expected) {
                assert!((a - b).abs() < 0.0001, "{pixel:?} vs {expected:?}");
            }
        };
        let mut explicit = [encoded];
        let mut params = p.clone();
        params.color_spaces.source_profile = Builtin::DisplayP3.id().into();
        develop(&mut explicit, 1, 1, &params, true);
        compare(explicit[0]);

        params.color_spaces.working = RgbSpace::DisplayP3;
        let mut managed = [encoded];
        develop(&mut managed, 1, 1, &params, true);
        compare(managed[0]);

        let user_lut = ColorLookup {
            enabled: true,
            size: 2,
            values: Arc::new((0..8).flat_map(|i| [i & 1, (i >> 1) & 1, (i >> 2) & 1].map(|v| 1.0 - v as f32)).collect()),
            ..Default::default()
        };
        let mut combined = [source];
        develop(&mut combined, 1, 1, &CameraRaw { color_lookup: user_lut.clone(), ..p }, true);
        for (a, b) in combined[0].into_iter().zip(srgb_render[0][..3].iter()) {
            assert!((a - (1.0 - b)).abs() < 1e-6);
        }
    }
}
