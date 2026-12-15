//! Dab rasterisation and stroke compositing.
//!
//! A stroke paints into a sparse, tiled *stroke buffer* (coverage plus, with Color Dynamics, a
//! premultiplied colour), exactly like a private stroke layer: dabs build up with flow up to their
//! opacity ceiling, stroke-level masks (Dual Brush, Texture) apply when the buffer is composited,
//! and the whole buffer composites onto the pre-stroke pixels at the stroke opacity. Because the
//! buffer is sparse and compositing always starts from the pre-stroke pixels, strokes can be fed in
//! chunks and re-composited incrementally for interactive painting (see [`StrokeRenderer`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use photocraft_color::{BlendMode, PixelFormat};
use photocraft_geom::{Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{Surface, Tile, from_rgba_into, to_rgba};

use crate::brush::{BrushSettings, MaskMode, Pattern, TipShape};
use crate::dynamics::DabGenerator;
use crate::retouch::{Footprint, alpha_index, over_native};
use crate::rng::hash2;
use crate::tile::{Mips, PatternImage};
use crate::{Dab, StrokePoint, dab_coverage};

/// Edge of a stroke-buffer tile.
pub const COV_TILE: i32 = 64;
const NOISE_SALT: u64 = 0x006E_6F69_7365;

#[inline]
/// Where an aliased (Pencil) dab of `diameter` pixels centred near (`x`, `y`) lands on the pixel
/// grid: the centre of the pixel holding the point for odd diameters, the nearest pixel corner
/// for even ones. Its footprint is then a whole-pixel block around that point, the same square
/// the Pencil cursor shows ([`grid_square`]).
pub fn grid_center(x: f64, y: f64, diameter: f32) -> (f32, f32) {
    let n = if diameter.is_finite() { diameter.round().max(1.0) as i64 } else { 1 };
    let snap = |v: f64| if n % 2 == 1 { v.floor() + 0.5 } else { v.round() };
    (snap(x) as f32, snap(y) as f32)
}

/// The whole-pixel square `[x0, y0, x1, y1]` an aliased dab of `diameter` pixels at (`x`, `y`)
/// can touch (see [`grid_center`]): the Pencil's cursor.
pub fn grid_square(x: f64, y: f64, diameter: f32) -> [f64; 4] {
    let n = if diameter.is_finite() { f64::from(diameter.round().clamp(1.0, 100_000.0)) } else { 1.0 };
    let (cx, cy) = grid_center(x, y, n as f32);
    let h = n / 2.0;
    [f64::from(cx) - h, f64::from(cy) - h, f64::from(cx) + h, f64::from(cy) + h]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Combine brush coverage `v` with a mask value `t` (texture/dual tip) at `depth`.
/// Every mode maps `v = 0` to 0 (a mask never adds paint where the brush has none).
pub fn mask_combine(mode: MaskMode, v: f32, t: f32, d: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let lerp = |a: f32, b: f32| a + (b - a) * d;
    let r = match mode {
        MaskMode::Multiply => v * (1.0 - d + d * t),
        MaskMode::Subtract => (v - d * (1.0 - t)).max(0.0),
        MaskMode::Darken => v.min(1.0 - d + d * t),
        MaskMode::Overlay => {
            let o = if v < 0.5 { 2.0 * v * t } else { 1.0 - 2.0 * (1.0 - v) * (1.0 - t) };
            lerp(v, o)
        }
        MaskMode::ColorDodge => lerp(v, (v / (1.0 - t).max(1e-3)).min(1.0)),
        MaskMode::ColorBurn => lerp(v, 1.0 - ((1.0 - v) / t.max(1e-3)).min(1.0)),
        MaskMode::LinearBurn => lerp(v, (v + t - 1.0).max(0.0)),
        MaskMode::HardMix => lerp(v, if v + t > 1.0 { 1.0 } else { 0.0 }),
        // Height represents brush penetration minus paper relief, not a binary
        // threshold. Use a tenfold depth range: at 10% it matches subtraction;
        // deeper paint can cover the texture. Linear Height retains tip softness.
        // Behavioural reference: Krita manual, Height (Photoshop) / Linear Height.
        MaskMode::Height => (10.0 * d * v - (1.0 - t)).clamp(0.0, 1.0),
        MaskMode::LinearHeight => v * (10.0 * d * v - (1.0 - t)).clamp(0.0, 1.0),
    };
    r.clamp(0.0, 1.0)
}

/// Dual Brush Color Burn uses a finite black-mask transition, unlike layer
/// Color Burn. Independent Photoshop 8/16-bit single-dab exports bound its
/// width near .02746; the 8-bit case maps 248..255 to zero..full coverage.
/// Retain float precision for soft tips and higher-depth documents. This is a
/// measured brush-mask approximation, not a claim about Adobe's implementation.
fn dual_mask_combine(mode: MaskMode, primary: f32, secondary: f32) -> f32 {
    if mode == MaskMode::ColorBurn { (1.0 - (1.0 - primary) / secondary.max(7.0 / 255.0)).clamp(0.0, 1.0) } else { mask_combine(mode, primary, secondary, 1.0) }
}

/// A stroke-ready brush: the settings plus prepared tip mips and texture.
#[derive(Clone, Debug)]
pub struct BrushContext {
    pub brush: BrushSettings,
    // Coverage painting can discard guaranteed-zero sampled-tip margins. Sequential
    // retouch/mixer tools keep the historical footprint used for pickup/transport.
    tight_sampled_bounds: bool,
    tip: Option<Arc<Mips>>,
    dual_tip: Option<Arc<Mips>>,
    texture: Option<Arc<PatternImage>>,
    texture_tone: TextureTone,
    /// Resolve the 8-bit stroke mask before nonlinear dual Burn. Higher-depth
    /// and standalone contexts retain continuous coverage.
    quantize_dual_burn: bool,
}

/// Brightness/contrast of paper luminance, evaluated after texture resampling.
/// Model units stay compatible with imported and saved brush settings.
#[derive(Clone, Copy, Debug)]
pub struct TextureTone {
    brightness: f32,
    contrast: f32,
    invert: bool,
}

impl TextureTone {
    pub fn new(texture: &crate::Texture) -> Self {
        let finite = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        let contrast = finite(texture.contrast);
        Self {
            brightness: finite(texture.brightness) * (150.0 / 255.0),
            // Imported negative contrast uses the -50..0 half of the UI range.
            contrast: if contrast >= 0.0 { 1.0 / (1.0 - contrast).max(1.0 / 255.0) } else { 1.0 + contrast * 0.5 },
            invert: texture.invert,
        }
    }

    #[inline]
    pub fn apply(self, luminance: f32) -> f32 {
        let value = ((luminance + self.brightness - 0.5) * self.contrast + 0.5).clamp(0.0, 1.0);
        if self.invert { 1.0 - value } else { value }
    }
}

/// Texture Height is paper relief subtracted from tip penetration. Its depth
/// control resolves to a byte even on 16-bit documents (measured single dabs).
/// Other texture modes and Dual Brush have independent coverage semantics.
fn texture_mask_combine(mode: MaskMode, coverage: f32, paper: f32, depth: f32) -> f32 {
    if mode == MaskMode::Height {
        if coverage <= 0.0 {
            return 0.0;
        }
        let depth = (depth.clamp(0.0, 1.0) * 255.0).round() / 255.0;
        (12.0 * depth * coverage - paper).clamp(0.0, 1.0)
    } else {
        mask_combine(mode, coverage, paper, depth)
    }
}

fn prepare_pattern(b: &BrushSettings) -> Option<Arc<PatternImage>> {
    let t = &b.texture;
    if !t.enabled {
        return None;
    }
    let img = match &t.pattern {
        Pattern::Procedural { style, size, seed } => crate::procedural::pattern(*style, *size, *seed),
        Pattern::Tile(g) if g.is_valid() => PatternImage { width: g.width as usize, height: g.height as usize, data: g.to_f32() },
        Pattern::Tile(_) => return None,
    };
    Some(Arc::new(img))
}

impl BrushContext {
    pub fn new(brush: &BrushSettings) -> Self {
        let brush = brush.bounded_for_render();
        let mips = |t: &TipShape| match t {
            TipShape::Sampled(g) if g.is_valid() => Some(Arc::new(Mips::new(g))),
            _ => None,
        };
        Self {
            tight_sampled_bounds: false,
            tip: mips(&brush.tip),
            dual_tip: if brush.dual_brush.enabled { mips(&brush.dual_brush.tip) } else { None },
            texture: prepare_pattern(&brush),
            texture_tone: TextureTone::new(&brush.texture),
            quantize_dual_burn: false,
            brush,
        }
    }

    /// Texture value at a document pixel (bilinear, tiled).
    #[inline]
    pub fn texture_at(&self, x: i32, y: i32) -> f32 {
        let Some(p) = &self.texture else { return 1.0 };
        let s = self.brush.texture.scale.max(0.01);
        let safe = |v: f32| if v.is_finite() { v.clamp(0.01, 10000.0) } else { 1.0 };
        let sx = s * safe(self.brush.texture.tile_scale[0]);
        let sy = s * safe(self.brush.texture.tile_scale[1]);
        if sx == 1.0 && sy == 1.0 {
            // Pixel centres land exactly on texels at 100 %.
            return self.texture_tone.apply(p.data[y.rem_euclid(p.height as i32) as usize * p.width + x.rem_euclid(p.width as i32) as usize]);
        }
        let (fx, fy) = ((x as f32 + 0.5) / sx - 0.5, (y as f32 + 0.5) / sy - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let a = p.sample_wrap(x0, y0) + (p.sample_wrap(x0 + 1.0, y0) - p.sample_wrap(x0, y0)) * tx;
        let b = p.sample_wrap(x0, y0 + 1.0) + (p.sample_wrap(x0 + 1.0, y0 + 1.0) - p.sample_wrap(x0, y0 + 1.0)) * tx;
        self.texture_tone.apply(a + (b - a) * ty)
    }

    /// Bounding rectangle of a dab (rotated sampled tips need the corner reach).
    pub fn dab_rect(&self, d: &Dab, dual: bool) -> Rect {
        let mips = if dual { self.dual_tip.as_deref() } else { self.tip.as_deref() };
        let sampled = mips.is_some();
        let reach = if sampled { d.radius * std::f32::consts::SQRT_2 } else { d.radius };
        let rr = (reach.ceil() as i32).saturating_add(1);
        let (cx, cy) = (d.center.x.floor() as i32, d.center.y.floor() as i32);
        let original =
            Rect::new(cx.saturating_sub(rr), cy.saturating_sub(rr), cx.saturating_add(rr).saturating_add(1), cy.saturating_add(rr).saturating_add(1));
        if self.tight_sampled_bounds
            && let Some(mips) = mips
            && let Some(tight) = sampled_dab_rect(d, mips, self.brush.aliased && !dual, !dual)
        {
            return tight.intersect(&original);
        }
        original
    }

    /// Rasterise a dab over `rect` into `out` (tip shape × noise × per-tip texture × wet edges × flow).
    pub fn rasterize(&self, d: &Dab, dual: bool, rect: Rect, out: &mut Vec<f32>) {
        let (w, h) = (rect.width() as usize, rect.height() as usize);
        out.clear();
        out.resize(w * h, 0.0);
        let b = &self.brush;
        let (hardness, mips) = if dual { (b.dual_brush.hardness, self.dual_tip.as_deref()) } else { (b.hardness, self.tip.as_deref()) };
        let aliased = b.aliased && !dual;
        let wet = b.wet_edges && !dual;
        let noise = b.noise && !dual;
        let tex_tip = !dual && b.texture.enabled && b.texture.each_tip && self.texture.is_some();
        let (cx, cy) = if aliased { grid_center(d.center.x, d.center.y, 2.0 * d.radius) } else { (d.center.x as f32, d.center.y as f32) };
        let (sn, cs) = d.angle.sin_cos();
        let (fx, fy) = (if d.flip_x { -1.0 } else { 1.0 }, if d.flip_y { -1.0 } else { 1.0 });
        // Brush Projection: stretch the sampling coordinates along the tilt direction, which
        // foreshortens the tip there by `proj_scale`.
        let proj = (!dual && d.proj_scale < 0.999).then(|| {
            let (ps, pc) = d.proj_angle.sin_cos();
            (pc, ps, 1.0 / d.proj_scale.max(0.05) - 1.0)
        });
        let r = d.radius;
        let ro = d.roundness.max(0.5 / r).min(1.0);
        let rm = (r * ro).max(0.5);
        let reach2 = (rm + 0.5) * (rm + 0.5);
        // Sampled-tip mapping.
        let (level, inv_scale, tw, th) = match mips {
            Some(m) => {
                let (w0, h0, _) = &m.levels[0];
                let big = *w0.max(h0) as f32;
                (m.level_for(2.0 * r * ro.max(0.25)), big / (2.0 * r), *w0 as f32, *h0 as f32)
            }
            None => (0, 1.0, 1.0, 1.0),
        };
        let raster_row = |(yy, row): (usize, &mut [f32])| {
            let y = rect.y0 + yy as i32;
            let dy = y as f32 + 0.5 - cy;
            for (xx, sample) in row.iter_mut().enumerate() {
                let x = rect.x0 + xx as i32;
                let dx = x as f32 + 0.5 - cx;
                // To y-up, project, rotate by -angle, flip.
                let (mut ux, mut uy) = (dx, -dy);
                if let Some((ax, ay, k)) = proj {
                    let t = (ux * ax + uy * ay) * k;
                    ux += t * ax;
                    uy += t * ay;
                }
                let u = (ux * cs + uy * sn) * fx;
                let v = (-ux * sn + uy * cs) * fy;
                let (mut val, rn) = match mips {
                    None => {
                        let d2 = (u * ro).powi(2) + v * v;
                        if d2 >= reach2 {
                            continue;
                        }
                        let dd = d2.sqrt();
                        let val = if aliased { if dd <= rm { 1.0 } else { 0.0 } } else { dab_coverage(dd, rm, hardness) };
                        (val, dd / rm)
                    }
                    Some(m) => {
                        let (px, py) = (u * inv_scale + tw / 2.0, -(v / ro) * inv_scale + th / 2.0);
                        if px < -1.0 || py < -1.0 || px > tw + 1.0 || py > th + 1.0 {
                            continue;
                        }
                        let s = m.sample_clamped(level, px / tw, py / th);
                        let val = if aliased { if s >= 0.5 { 1.0 } else { 0.0 } } else { s };
                        (val, 1.0 - s)
                    }
                };
                if val <= 0.0 {
                    continue;
                }
                if noise && val < 1.0 {
                    let n = hash2(x, y, NOISE_SALT);
                    let hard = if n < val { 1.0 } else { 0.0 };
                    val += (hard - val) * 0.7;
                }
                if tex_tip {
                    val = texture_mask_combine(b.texture.mode, val, self.texture_at(x, y), d.depth);
                }
                if wet {
                    val *= 0.5 + 0.5 * smoothstep(0.5, 1.0, rn);
                }
                *sample = val * d.alpha;
            }
        };
        if w == 0 {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if out.len() >= 128 * 1024 {
            use rayon::prelude::*;
            // Use contiguous row batches to amortise worker scheduling and keep dab order.
            out.par_chunks_exact_mut(w).enumerate().with_min_len((32 * 1024 / w).max(1)).for_each(raster_row);
            return;
        }
        out.chunks_exact_mut(w).enumerate().for_each(raster_row);
    }

    /// One dab's dense footprint (for the sequential retouch tools).
    pub fn footprint(&self, d: &Dab, index: usize) -> Footprint {
        let rect = self.dab_rect(d, false);
        let mut cov = Vec::new();
        self.rasterize(d, false, rect, &mut cov);
        Footprint { dab: *d, index, rect, cov }
    }

    /// Stroke-level masks applied to accumulated coverage `c` at a pixel.
    #[inline]
    pub fn stroke_mask(&self, c: f32, dual: Option<f32>, x: i32, y: i32) -> f32 {
        let b = &self.brush;
        let mut m = c;
        if let Some(dv) = dual {
            if self.quantize_dual_burn && b.dual_brush.mode == MaskMode::ColorBurn {
                m = (m.clamp(0.0, 1.0) * 255.0).round() / 255.0;
            }
            m = dual_mask_combine(b.dual_brush.mode, m, dv);
        }
        if self.texture.is_some() && !b.texture.each_tip {
            m = texture_mask_combine(b.texture.mode, m, self.texture_at(x, y), b.texture.depth.clamp(0.0, 1.0));
        }
        m
    }
}

/// Invert the exact sampling transform over the rasterizer's source acceptance box.
/// The source box includes its one-source-pixel bilinear halo regardless of mip level;
/// no alpha threshold, texture mask, flow, spacing or dab placement participates here.
fn sampled_dab_rect(d: &Dab, mips: &Mips, aliased: bool, projected: bool) -> Option<Rect> {
    let (width, height, _) = mips.levels.first()?;
    if *width == 0 || *height == 0 || !d.radius.is_finite() || d.radius <= 0.0 || !d.roundness.is_finite() || !d.angle.is_finite() {
        return None;
    }
    let (cx, cy) = if aliased { grid_center(d.center.x, d.center.y, 2.0 * d.radius) } else { (d.center.x as f32, d.center.y as f32) };
    // At extreme global coordinates f32 pixel quantization can exceed a small halo.
    // Preserve the original rectangle there rather than guessing a tighter footprint.
    if !cx.is_finite() || !cy.is_finite() || cx.abs() > 1_048_576.0 || cy.abs() > 1_048_576.0 || d.radius > crate::MAX_BRUSH_SIZE {
        return None;
    }
    let ro = d.roundness.max(0.5 / d.radius).min(1.0);
    let inv_scale = *width.max(height) as f32 / (2.0 * d.radius);
    if !inv_scale.is_finite() || inv_scale <= 0.0 || ro <= 0.0 {
        return None;
    }
    let u = (f64::from(*width as f32) / 2.0 + 1.0) / f64::from(inv_scale);
    let v = (f64::from(*height as f32) / 2.0 + 1.0) * f64::from(ro) / f64::from(inv_scale);
    let (sn, cs) = d.angle.sin_cos();
    let (sn, cs) = (f64::from(sn), f64::from(cs));
    let norm = sn * sn + cs * cs;
    if !norm.is_finite() || norm <= 0.0 {
        return None;
    }
    // Inverse rotation columns; flips only negate columns of a symmetric source box.
    let mut a = [cs / norm, sn / norm];
    let mut b = [-sn / norm, cs / norm];
    if projected && d.proj_scale < 0.999 {
        if !d.proj_scale.is_finite() || !d.proj_angle.is_finite() {
            return None;
        }
        let (ps, pc) = d.proj_angle.sin_cos();
        let (px, py) = (f64::from(pc), f64::from(ps));
        let k = f64::from(1.0 / d.proj_scale.max(0.05) - 1.0);
        // Sherman-Morrison inverse of I + k * projection_axis * axis^T.
        let inverse = k / (1.0 + k * (px * px + py * py));
        for column in [&mut a, &mut b] {
            let dot = column[0] * px + column[1] * py;
            column[0] -= inverse * px * dot;
            column[1] -= inverse * py * dot;
        }
    }
    let hx = a[0].abs() * u + b[0].abs() * v;
    let hy = a[1].abs() * u + b[1].abs() * v;
    if !hx.is_finite() || !hy.is_finite() {
        return None;
    }
    // Cover pixel centers, outward rounding and f32 arithmetic/cancellation in
    // rasterize. The old rectangle intersection also preserves historical clipping.
    let pad = 3.0 + f64::from((cx.abs().max(cy.abs()) + d.radius) * f32::EPSILON * 16.0);
    Some(Rect::new(
        (f64::from(cx) - hx - pad).floor() as i32,
        (f64::from(cy) - hy - pad).floor() as i32,
        (f64::from(cx) + hx + pad).ceil() as i32 + 1,
        (f64::from(cy) + hy + pad).ceil() as i32 + 1,
    ))
}

// ---------------------------------------------------------------------------
// Sparse stroke buffer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct CovTile {
    cov: Vec<f32>,
    /// Premultiplied native colour channels (`nc` per pixel), empty without per-dab colour.
    col: Vec<f32>,
}

/// A sparse tiled coverage (+ optional colour) buffer.
#[derive(Clone, Debug, Default)]
pub struct CoverageMap {
    tiles: HashMap<(i32, i32), CovTile>,
    nc: usize,
    bounds: Rect,
    dirty: HashSet<(i32, i32)>,
}

impl CoverageMap {
    pub fn new(color_channels: usize) -> Self {
        Self { nc: color_channels, ..Default::default() }
    }
    pub fn bounds(&self) -> Rect {
        self.bounds
    }
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> f32 {
        let (tx, ty) = (x.div_euclid(COV_TILE), y.div_euclid(COV_TILE));
        self.tiles.get(&(tx, ty)).map_or(0.0, |t| t.cov[((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize])
    }

    /// Accumulate dab values over `rect`: flow builds up towards the dab's opacity ceiling
    /// (`c ← c + v·(ceil − c)`), or with `max` (wet edges). `color` = native colour for per-dab colour.
    pub fn accumulate(&mut self, rect: Rect, vals: &[f32], ceil: f32, use_max: bool, color: Option<&[f32]>) {
        if rect.is_empty() {
            return;
        }
        self.bounds = self.bounds.union(&rect);
        let w = rect.width() as usize;
        let nc = self.nc;
        let (t0x, t0y) = (rect.x0.div_euclid(COV_TILE), rect.y0.div_euclid(COV_TILE));
        let (t1x, t1y) = ((rect.x1 - 1).div_euclid(COV_TILE), (rect.y1 - 1).div_euclid(COV_TILE));
        let want_col = color.is_some() && nc > 0;
        for ty in t0y..=t1y {
            for tx in t0x..=t1x {
                let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&rect);
                if tr.is_empty() {
                    continue;
                }
                // Skip tiles this dab doesn't touch.
                let any = (tr.y0..tr.y1).any(|y| {
                    let row = (y - rect.y0) as usize * w;
                    vals[row + (tr.x0 - rect.x0) as usize..row + (tr.x1 - rect.x0) as usize].iter().any(|&v| v > 0.0)
                });
                if !any {
                    continue;
                }
                let tile = self.tiles.entry((tx, ty)).or_insert_with(|| CovTile {
                    cov: vec![0.0; (COV_TILE * COV_TILE) as usize],
                    col: if want_col { vec![0.0; (COV_TILE * COV_TILE) as usize * nc] } else { Vec::new() },
                });
                if want_col && tile.col.is_empty() {
                    tile.col = vec![0.0; (COV_TILE * COV_TILE) as usize * nc];
                }
                self.dirty.insert((tx, ty));
                for y in tr.y0..tr.y1 {
                    let row = (y - rect.y0) as usize * w;
                    let trow = ((y - ty * COV_TILE) * COV_TILE) as usize;
                    for x in tr.x0..tr.x1 {
                        let v = vals[row + (x - rect.x0) as usize];
                        if v <= 0.0 {
                            continue;
                        }
                        let ti = trow + (x - tx * COV_TILE) as usize;
                        let c = tile.cov[ti];
                        let nv = if use_max {
                            c.max(v * ceil)
                        } else if ceil > c {
                            c + v * (ceil - c)
                        } else {
                            c
                        };
                        if nv <= c {
                            continue;
                        }
                        if let (true, Some(col)) = (want_col, color) {
                            let k = if c < 1.0 { (nv - c) / (1.0 - c) } else { 0.0 };
                            let p = &mut tile.col[ti * nc..(ti + 1) * nc];
                            for i in 0..nc {
                                p[i] = col[i] * k + p[i] * (1.0 - k);
                            }
                        }
                        tile.cov[ti] = nv;
                    }
                }
            }
        }
    }

    fn take_dirty(&mut self) -> Vec<(i32, i32)> {
        let mut v: Vec<_> = self.dirty.drain().collect();
        v.sort_unstable();
        v
    }

    /// Union two passes of the same brush stroke without applying opacity twice where they
    /// overlap. The stronger coverage wins, including its per-dab colour when present.
    fn union_max(&mut self, other: &Self) {
        self.bounds = self.bounds.union(&other.bounds);
        for (&key, source) in &other.tiles {
            let Some(target) = self.tiles.get_mut(&key) else {
                self.tiles.insert(key, source.clone());
                self.dirty.insert(key);
                continue;
            };
            for (index, (dst, src)) in target.cov.iter_mut().zip(&source.cov).enumerate() {
                if *src > *dst {
                    *dst = *src;
                    let start = index.saturating_mul(self.nc);
                    let end = start.saturating_add(self.nc);
                    if let (Some(dst_color), Some(src_color)) = (target.col.get_mut(start..end), source.col.get(start..end)) {
                        dst_color.copy_from_slice(src_color);
                    }
                }
            }
            self.dirty.insert(key);
        }
    }
}

// ---------------------------------------------------------------------------
// Stroke renderer
// ---------------------------------------------------------------------------

/// Incremental stroke rendering: feed points, composite dirty tiles from the pre-stroke pixels.
#[derive(Clone, Debug)]
pub struct StrokeRenderer {
    pub ctx: BrushContext,
    generator: DabGenerator,
    cov: CoverageMap,
    dual: Option<CoverageMap>,
    fmt: Option<PixelFormat>,
    per_dab_color: bool,
    dabs_done: usize,
    scratch: Vec<f32>,
    dab_buf: Vec<Dab>,
    dual_buf: Vec<Dab>,
    all_dabs: Option<Vec<Dab>>,
}

impl StrokeRenderer {
    /// Composite the union of this stroke and a mirrored pass as one stroke. This keeps
    /// overlapping dabs on a symmetry axis under one opacity ceiling at every bit depth.
    pub fn composite_union(&self, other: &Self, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool) -> Rect {
        let mut merged = self.clone();
        merged.cov.union_max(&other.cov);
        if let (Some(to), Some(from)) = (&mut merged.dual, &other.dual) {
            to.union_max(from);
        }
        merged.composite(pre, target, selection, lock_transparency, true)
    }
    /// `fmt` = target pixel format (per-dab colour and mask precision); `zoom` for smoothing.
    pub fn new(brush: &BrushSettings, fmt: Option<PixelFormat>, zoom: f32) -> Self {
        let per_dab_color = brush.color_dynamics.enabled && !brush.erase && fmt.is_some();
        let nc = if per_dab_color { fmt.map_or(0, |f| f.mode.color_channels()) } else { 0 };
        let mut ctx = BrushContext::new(brush);
        ctx.tight_sampled_bounds = true;
        ctx.quantize_dual_burn = fmt.is_some_and(|f| f.sample == photocraft_color::SampleType::U8);
        Self {
            ctx,
            generator: DabGenerator::new(brush, zoom),
            cov: CoverageMap::new(nc),
            dual: brush.dual_brush.enabled.then(|| CoverageMap::new(0)),
            fmt,
            per_dab_color,
            dabs_done: 0,
            scratch: Vec::new(),
            dab_buf: Vec::new(),
            dual_buf: Vec::new(),
            all_dabs: None,
        }
    }

    /// Keep a copy of every primary dab (for tests and sequential tools).
    pub fn record_dabs(mut self) -> Self {
        self.all_dabs = Some(Vec::new());
        self
    }
    pub fn dabs(&self) -> &[Dab] {
        self.all_dabs.as_deref().unwrap_or(&[])
    }
    pub fn dab_count(&self) -> usize {
        self.dabs_done
    }
    /// Union of the dab rectangles so far.
    pub fn bounds(&self) -> Rect {
        self.cov.bounds
    }

    /// Regions the final compositor writes, including tiles whose coverage is zero. Consumers
    /// reusing live pixels can preserve the exact sparse allocation of a one-shot composite
    /// without scanning pixels or retaining the disposable preview's restoration rectangles.
    pub fn covered_regions(&self) -> impl Iterator<Item = Rect> + '_ {
        let bounds = self.bounds();
        self.cov
            .tiles
            .keys()
            .map(move |&(tx, ty)| {
                Rect::new(
                    tx.saturating_mul(COV_TILE),
                    ty.saturating_mul(COV_TILE),
                    tx.saturating_add(1).saturating_mul(COV_TILE),
                    ty.saturating_add(1).saturating_mul(COV_TILE),
                )
                .intersect(&bounds)
            })
            .filter(|region| !region.is_empty())
    }

    fn raster_pending(&mut self) {
        let mut dabs = std::mem::take(&mut self.dab_buf);
        let mut duals = std::mem::take(&mut self.dual_buf);
        let wet = self.ctx.brush.wet_edges;
        let mut native = [0.0f32; 8];
        for d in &dabs {
            let rect = self.ctx.dab_rect(d, false);
            self.ctx.rasterize(d, false, rect, &mut self.scratch);
            let col = match (self.per_dab_color, self.fmt) {
                (true, Some(f)) => {
                    from_rgba_into(&f, d.color, &mut native);
                    Some(&native[..f.mode.color_channels()])
                }
                _ => None,
            };
            self.cov.accumulate(rect, &self.scratch, d.opacity, wet, col);
            // Bounds track the full dab rectangle (even fully transparent parts), like the damage.
            self.cov.bounds = self.cov.bounds.union(&rect);
        }
        if let Some(dm) = self.dual.as_mut() {
            for d in &duals {
                let rect = self.ctx.dab_rect(d, true);
                self.ctx.rasterize(d, true, rect, &mut self.scratch);
                dm.accumulate(rect, &self.scratch, 1.0, false, None);
            }
        }
        self.dabs_done += dabs.len();
        if let Some(all) = self.all_dabs.as_mut() {
            all.extend_from_slice(&dabs);
        }
        dabs.clear();
        duals.clear();
        self.dab_buf = dabs;
        self.dual_buf = duals;
    }

    /// Feed input points (any chunking gives the same result).
    pub fn push(&mut self, pts: &[StrokePoint]) {
        self.generator.push(pts, &mut self.dab_buf, &mut self.dual_buf);
        self.raster_pending();
    }

    /// End of stroke (smoothing catch-up, a lone first point).
    pub fn finish(&mut self) {
        self.generator.finish(&mut self.dab_buf, &mut self.dual_buf);
        self.raster_pending();
    }

    /// What finishing the stroke now would add (the smoothing catch-up tail to the last point, or
    /// a lone first dab), for live previews: a renderer holding copies of the coverage tiles the
    /// tail touches with the tail rendered in, so its `composite` draws exactly those tiles as
    /// [`finish`](Self::finish) would leave them. `None` when finishing adds nothing.
    pub fn tail_preview(&self) -> Option<StrokeRenderer> {
        let mut generator = self.generator.clone();
        let (mut dabs, mut duals) = (Vec::new(), Vec::new());
        generator.finish(&mut dabs, &mut duals);
        if dabs.is_empty() && duals.is_empty() {
            return None;
        }
        let mut keys = HashSet::new();
        for r in dabs.iter().map(|d| self.ctx.dab_rect(d, false)).chain(duals.iter().map(|d| self.ctx.dab_rect(d, true))) {
            if r.is_empty() {
                continue;
            }
            for ty in r.y0.div_euclid(COV_TILE)..=(r.y1 - 1).div_euclid(COV_TILE) {
                for tx in r.x0.div_euclid(COV_TILE)..=(r.x1 - 1).div_euclid(COV_TILE) {
                    keys.insert((tx, ty));
                }
            }
        }
        let subset = |m: &CoverageMap| CoverageMap {
            tiles: keys.iter().filter_map(|k| m.tiles.get(k).map(|t| (*k, t.clone()))).collect(),
            nc: m.nc,
            bounds: m.bounds,
            dirty: HashSet::new(),
        };
        let mut t = StrokeRenderer {
            ctx: self.ctx.clone(),
            generator,
            cov: subset(&self.cov),
            dual: self.dual.as_ref().map(subset),
            fmt: self.fmt,
            per_dab_color: self.per_dab_color,
            dabs_done: self.dabs_done,
            scratch: Vec::new(),
            dab_buf: dabs,
            dual_buf: duals,
            all_dabs: None,
        };
        t.raster_pending();
        // Tiles whose coverage the tail doesn't change still composite the same: redraw them all.
        t.cov.dirty.extend(t.cov.tiles.keys().copied());
        Some(t)
    }

    /// Mark the coverage tiles over `r` for the next `composite` (e.g. to redraw over a preview).
    pub fn mark_dirty(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        for ty in r.y0.div_euclid(COV_TILE)..=(r.y1 - 1).div_euclid(COV_TILE) {
            for tx in r.x0.div_euclid(COV_TILE)..=(r.x1 - 1).div_euclid(COV_TILE) {
                if self.cov.tiles.contains_key(&(tx, ty)) {
                    self.cov.dirty.insert((tx, ty));
                }
            }
        }
    }

    /// Final stroke coverage at a pixel (stroke-level masks applied, before opacity/selection).
    pub fn coverage_at(&self, x: i32, y: i32) -> f32 {
        let c = self.cov.get(x, y);
        if c <= 0.0 {
            return 0.0;
        }
        self.ctx.stroke_mask(c, self.dual.as_ref().map(|d| d.get(x, y)), x, y)
    }

    /// Dense final coverage over the stroke bounds.
    pub fn dense_coverage(&self) -> (Rect, Vec<f32>) {
        let b = self.bounds();
        let w = b.width() as usize;
        let mut out = vec![0.0f32; w * b.height() as usize];
        for (&(tx, ty), t) in &self.cov.tiles {
            let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&b);
            for y in tr.y0..tr.y1 {
                for x in tr.x0..tr.x1 {
                    let c = t.cov[((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize];
                    if c > 0.0 {
                        out[(y - b.y0) as usize * w + (x - b.x0) as usize] = self.ctx.stroke_mask(c, self.dual.as_ref().map(|d| d.get(x, y)), x, y);
                    }
                }
            }
        }
        (b, out)
    }

    /// Composite the stroke buffer onto `target`, reading original pixels from `pre` (the
    /// pre-stroke surface; pass a clone of the target taken before the first `push`). With
    /// `all = false` only tiles touched since the last composite are processed (interactive use).
    /// Returns the damaged rectangle.
    pub fn composite(&mut self, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool, all: bool) -> Rect {
        let mut keys: Vec<(i32, i32)> = if all {
            self.cov.dirty.clear();
            let mut k: Vec<_> = self.cov.tiles.keys().copied().collect();
            k.sort_unstable();
            k
        } else {
            self.cov.take_dirty()
        };
        if let Some(d) = self.dual.as_mut() {
            // A secondary tip can advance while primary spacing emits no new dab.
            // Its mask still changes already-painted primary tiles.
            if !all {
                keys.extend(d.take_dirty().into_iter().filter(|key| self.cov.tiles.contains_key(key)));
                keys.sort_unstable();
                keys.dedup();
            } else {
                d.dirty.clear();
            }
        }
        let bounds = self.bounds();
        let fmt = target.format();
        let n = fmt.channels();
        let a_idx = alpha_index(&fmt);
        let nc = fmt.mode.color_channels();
        let b = &self.ctx.brush;
        let opacity = b.opacity.clamp(0.0, 1.0);
        let mut src = [0.0f32; 8];
        from_rgba_into(&fmt, b.color, &mut src);
        if let Some(a) = a_idx {
            src[a] = b.color[3];
        }
        if fmt == PixelFormat::RGBA8
            && pre.format() == fmt
            && b.mode == BlendMode::Normal
            && !b.erase
            && !lock_transparency
            && selection.is_none()
            && !self.per_dab_color
            && self.dual.is_none()
        {
            let damage = self.composite_rgba8(pre, target, &keys, bounds, opacity, [src[0], src[1], src[2], src[3]]);
            return if all { bounds } else { damage };
        }
        let mut dmg = Rect::EMPTY;
        let mut region = Vec::new();
        for (tx, ty) in keys {
            let Some(tile) = self.cov.tiles.get(&(tx, ty)) else { continue };
            let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&bounds);
            if tr.is_empty() {
                continue;
            }
            pre.read_region_into(tr, &mut region);
            let sel = selection.map(|s| (s.channels(), s.read_region(tr)));
            let w = tr.width() as usize;
            for y in tr.y0..tr.y1 {
                for x in tr.x0..tr.x1 {
                    let ti = ((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize;
                    let c = tile.cov[ti];
                    if c <= 0.0 {
                        continue;
                    }
                    let i = (y - tr.y0) as usize * w + (x - tr.x0) as usize;
                    let m = self.ctx.stroke_mask(c, self.dual.as_ref().map(|d| d.get(x, y)), x, y);
                    let s = sel.as_ref().map_or(1.0, |(sc, v)| v[i * sc]);
                    let mut k = (m * opacity * s).min(1.0);
                    if k <= 0.0 {
                        continue;
                    }
                    if b.mode == BlendMode::Dissolve {
                        k = if hash2(x, y, b.seed) < k { 1.0 } else { 0.0 };
                        if k == 0.0 {
                            continue;
                        }
                    }
                    let px = &mut region[i * n..(i + 1) * n];
                    if b.erase {
                        if let (Some(a), false) = (a_idx, lock_transparency) {
                            px[a] *= 1.0 - k;
                        }
                        continue;
                    }
                    if lock_transparency && a_idx.is_some_and(|a| px[a] <= 0.0) {
                        continue;
                    }
                    if self.per_dab_color && !tile.col.is_empty() {
                        let p = &tile.col[ti * nc..(ti + 1) * nc];
                        for ch in 0..nc {
                            src[ch] = p[ch] / c;
                        }
                    }
                    if matches!(b.mode, BlendMode::Normal | BlendMode::Dissolve) {
                        over_native(&fmt, px, &src[..n], k, lock_transparency);
                    } else {
                        let d = to_rgba(&fmt, px);
                        let sr = to_rgba(&fmt, &src[..n]);
                        let mut o = photocraft_color::blend::composite(b.mode, d, sr, k);
                        if lock_transparency {
                            o[3] = d[3];
                        }
                        let mut enc = [0.0f32; 8];
                        from_rgba_into(&fmt, o, &mut enc);
                        px.copy_from_slice(&enc[..n]);
                    }
                }
            }
            target.write_region(tr, &region);
            dmg = dmg.union(&tr);
        }
        if all { bounds } else { dmg }
    }

    /// The RGB8 Normal stroke needs no colour transform or dense float copy of the region.
    fn composite_rgba8(&self, pre: &Surface, target: &mut Surface, keys: &[(i32, i32)], bounds: Rect, opacity: f32, src: [f32; 4]) -> Rect {
        let mut damage = Rect::EMPTY;
        let blend = RgbaStroke {
            default: [pre.default_bytes()[0], pre.default_bytes()[1], pre.default_bytes()[2], pre.default_bytes()[3]],
            src,
            opacity,
            opaque: (src[3] == 1.0).then(|| src.map(encode_byte)),
            texture: (self.ctx.texture.is_some() && !self.ctx.brush.texture.each_tip).then_some(&self.ctx),
        };
        let mut regions: BTreeMap<TileCoord, Vec<RgbaCoverage<'_>>> = BTreeMap::new();
        #[cfg(not(target_arch = "wasm32"))]
        let parallel = keys.len() >= 40;
        #[cfg(target_arch = "wasm32")]
        let parallel = false;
        for &(tx, ty) in keys {
            let Some(tile) = self.cov.tiles.get(&(tx, ty)) else { continue };
            let cov_rect = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE);
            let tr = cov_rect.intersect(&bounds);
            if tr.is_empty() {
                continue;
            }
            // Coverage tiles divide the raster tile grid, including for negative coordinates.
            let coord = TileCoord::containing(tr.x0, tr.y0);
            let region = RgbaCoverage { rect: tr, row_offset: (tr.y0 - cov_rect.y0) as usize, col_offset: (tr.x0 - cov_rect.x0) as usize, values: &tile.cov };
            if parallel {
                regions.entry(coord).or_default().push(region);
            } else {
                blend.tile(target.tile_mut(coord), pre.tile(coord), &[region]);
            }
            damage = damage.union(&tr);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if parallel {
            use rayon::prelude::*;
            // Export just the dirty raster tiles. Each worker writes a disjoint tile even when
            // separate coverage tiles land in that raster tile.
            let tiles: Vec<_> = target
                .take_tiles_at(regions.keys().copied())
                .into_par_iter()
                .zip(regions.into_values().collect::<Vec<_>>())
                .map(|((coord, mut tile), areas)| {
                    blend.tile(Arc::make_mut(&mut tile), pre.tile(coord), &areas);
                    (coord, tile)
                })
                .collect();
            target.put_tiles(tiles);
        }
        damage
    }
}

struct RgbaCoverage<'a> {
    rect: Rect,
    row_offset: usize,
    col_offset: usize,
    values: &'a [f32],
}

struct RgbaStroke<'a> {
    default: [u8; 4],
    src: [f32; 4],
    opacity: f32,
    opaque: Option<[u8; 4]>,
    texture: Option<&'a BrushContext>,
}

fn encode_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl RgbaStroke<'_> {
    fn tile(&self, target: &mut Tile, original: Option<&Arc<Tile>>, regions: &[RgbaCoverage<'_>]) {
        let original = original.map(|tile| tile.bytes().as_chunks::<4>().0);
        let target = target.bytes_mut().as_chunks_mut::<4>().0;
        for region in regions {
            let tr = region.rect;
            let tile_x = tr.x0.rem_euclid(TILE_SIZE) as usize;
            let tile_y = tr.y0.rem_euclid(TILE_SIZE) as usize;
            let width = tr.width() as usize;
            for (row, y) in (tile_y..).take(tr.height() as usize).enumerate() {
                let start = y * TILE_SIZE as usize + tile_x;
                let cov_start = (region.row_offset + row) * COV_TILE as usize + region.col_offset;
                let cov_row = &region.values[cov_start..cov_start + width];
                for (column, (dst, &coverage)) in target[start..start + width].iter_mut().zip(cov_row).enumerate() {
                    let mut k = 0.;
                    if coverage > 0.0 || coverage.is_nan() {
                        let mask = self.texture.map_or(coverage, |ctx| ctx.stroke_mask(coverage, None, tr.x0 + column as i32, tr.y0 + row as i32));
                        k = (mask * self.opacity).min(1.0);
                        if let (true, Some(full)) = (k == 1.0, self.opaque) {
                            *dst = full;
                            continue;
                        }
                    }
                    let old = original.map_or(self.default, |pixels| pixels[start + column]);
                    if k <= 0.0 {
                        *dst = old;
                        continue;
                    }
                    let mut rgba = old.map(|byte| f32::from(byte) / 255.0);
                    over_native(&PixelFormat::RGBA8, &mut rgba, &self.src, k, false);
                    *dst = rgba.map(encode_byte);
                }
            }
        }
    }
}

/// Render a whole stroke onto `target` (one-shot). Returns the damaged rectangle.
pub fn render_stroke(
    target: &mut Surface,
    brush: &BrushSettings,
    points: &[StrokePoint],
    selection: Option<&Surface>,
    lock_transparency: bool,
    zoom: f32,
) -> Rect {
    if points.is_empty() {
        return Rect::EMPTY;
    }
    let pre = target.clone();
    let mut r = StrokeRenderer::new(brush, Some(target.format()), zoom);
    r.push(points);
    r.finish();
    r.composite(&pre, target, selection, lock_transparency, true)
}

#[cfg(test)]
#[path = "grain_tests.rs"]
mod grain_tests;

#[cfg(test)]
#[path = "texture_tests_v56.rs"]
mod texture_tests_v56;

#[cfg(test)]
#[path = "sampled_dab_bounds_tests_v76.rs"]
mod sampled_dab_bounds_tests_v76;

#[cfg(test)]
#[path = "large_brush_tests.rs"]
mod large_brush_tests;

#[cfg(test)]
mod covered_regions_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn covered_regions_match_actual_sparse_composite_allocation_including_zero_opacity() {
        for opacity in [0.0, 0.7] {
            let brush = BrushSettings { size: 31., opacity, ..Default::default() };
            let mut renderer = StrokeRenderer::new(&brush, Some(PixelFormat::RGBA8), 1.);
            renderer.push(&[StrokePoint::new(-280., 40., 0.7), StrokePoint::new(600., 350., 0.8)]);
            renderer.finish();
            let coordinates: BTreeSet<_> = renderer.covered_regions().flat_map(|region| region.tiles()).collect();
            assert!(!coordinates.is_empty());
            let mut target = Surface::new(PixelFormat::RGBA8);
            let pre = target.clone();
            renderer.composite(&pre, &mut target, None, false, true);
            let actual: BTreeSet<_> = target.tiles().map(|(coord, _)| *coord).collect();
            assert_eq!(coordinates, actual, "opacity={opacity}");
        }
    }
}
