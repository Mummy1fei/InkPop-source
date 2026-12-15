//! Stock comparisons use one small, immutable source per dialog. Keep the stock
//! at its standard strength, independent of slider edits and the selected film.
use std::sync::{Arc, Weak};

use egui::{Rect, TextureHandle, Ui};
use photocraft_algo::camera_raw::{CameraRaw, FilmSimulation, develop};
use photocraft_cms::Transform;

type Pixel = [f32; 4];
const SIDE: usize = 128;
const PER_FRAME: usize = 2;

#[derive(Default)]
pub(super) struct Cache {
    source: Option<Weak<[Pixel]>>,
    size: [usize; 2],
    reduced: Option<Sample>,
    textures: Vec<(FilmSimulation, TextureHandle)>,
}

pub(super) struct Frame<'a> {
    cache: &'a mut Cache,
    pixels: &'a [Pixel],
    to_srgb: Option<&'a Transform>,
    remaining: usize,
}

impl Cache {
    pub(super) fn frame<'a>(&'a mut self, source: &'a Arc<[Pixel]>, width: usize, height: usize, to_srgb: Option<&'a Transform>) -> Frame<'a> {
        let key = Arc::downgrade(source);
        // The source profile transform is fixed for the lifetime of this dialog.
        if self.size != [width, height] || self.source.as_ref().is_none_or(|old| !old.ptr_eq(&key)) {
            *self = Self { source: Some(key), size: [width, height], ..Self::default() };
        }
        Frame { cache: self, pixels: source, to_srgb, remaining: PER_FRAME }
    }
}

impl Frame<'_> {
    pub(super) fn paint(&mut self, ui: &Ui, rect: Rect, stock: FilmSimulation) {
        let [w, h] = self.cache.size;
        if !rect.is_positive() || !ui.is_rect_visible(rect) || self.pixels.is_empty() || w.checked_mul(h) != Some(self.pixels.len()) {
            return;
        }
        let textures = &mut self.cache.textures;
        let id = if let Some((_, t)) = textures.iter().find(|(key, _)| *key == stock) {
            t.id()
        } else {
            if self.remaining == 0 {
                ui.ctx().request_repaint();
                return;
            }
            self.remaining -= 1;
            let sample = self.cache.reduced.get_or_insert_with(|| Sample::new(self.pixels, w, h, self.to_srgb));
            let texture = ui.ctx().load_texture(stock.id(), sample.render(stock), egui::TextureOptions::LINEAR);
            let id = texture.id();
            textures.push((stock, texture));
            id
        };
        let size = egui::vec2(w as f32, h as f32);
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        let dst = Rect::from_center_size(rect.center(), size * scale);
        ui.painter().image(id, dst, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
    }
}

struct Sample {
    pixels: Vec<Pixel>,
    width: usize,
    height: usize,
}

impl Sample {
    fn new(pixels: &[Pixel], w: usize, h: usize, to_srgb: Option<&Transform>) -> Self {
        let scale = (SIDE as f64 / w.max(h) as f64).min(1.);
        let dim = |n: usize| ((n as f64 * scale).round() as usize).max(1);
        let (width, height) = (dim(w), dim(h));
        // Bound even the first paint of a large source. Use up to 4 x 4 evenly
        // spaced samples per cell, weighted by alpha to avoid transparent fringes.
        let nx = w.div_ceil(width).min(4);
        let ny = h.div_ceil(height).min(4);
        let axis = |size: usize, count: usize| (0..count).map(|i| ((2 * i + 1) as u64 * size as u64 / (2 * count) as u64) as usize).collect::<Vec<_>>();
        let xs = axis(w, width * nx);
        let ys = axis(h, height * ny);
        let mut reduced = Vec::with_capacity(width * height);
        for rows in ys.chunks_exact(ny) {
            for cols in xs.chunks_exact(nx) {
                let mut c = [0.0f64; 4];
                for &y in rows {
                    for &x in cols {
                        let p = pixels[y * w + x];
                        let a = f64::from(p[3].clamp(0., 1.));
                        if a > 0. {
                            for i in 0..3 {
                                c[i] += f64::from(p[i]) * a;
                            }
                            c[3] += a;
                        }
                    }
                }
                if c[3] > 0. {
                    let a = c[3];
                    for v in &mut c[..3] {
                        *v /= a;
                    }
                    c[3] /= (nx * ny) as f64;
                }
                let mut c = c.map(|v| v as f32);
                if c[3] > 0.
                    && let Some(transform) = to_srgb
                {
                    let input = c;
                    transform.eval(&input[..3], &mut c[..3]);
                }
                reduced.push(c);
            }
        }
        Self { pixels: reduced, width, height }
    }

    fn render(&self, stock: FilmSimulation) -> egui::ColorImage {
        let mut pixels = self.pixels.clone();
        let params = CameraRaw { film_simulation: stock, ..Default::default() };
        develop(&mut pixels, self.width, self.height, &params, false);
        super::frame::image(&pixels, self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_thumbnails_preserve_aspect_alpha_and_use_real_stock_colors() {
        let mut src = vec![[0.2, 0.5, 0.7, 1.]; 512 * 256];
        for p in src.iter_mut().step_by(2) {
            *p = [1., 0., 0., 0.];
        }
        let sample = Sample::new(&src, 512, 256, None);
        assert_eq!([sample.width, sample.height], [128, 64]);
        let plain = sample.render(FilmSimulation::None);
        assert_eq!(plain.pixels[0], egui::Color32::from_rgba_unmultiplied(51, 128, 179, 128));
        let stock = FilmSimulation::STOCKS[0];
        let result = sample.render(stock);
        let mut expected = [[0.2, 0.5, 0.7, 0.5]];
        develop(&mut expected, 1, 1, &CameraRaw { film_simulation: stock, ..Default::default() }, false);
        assert_eq!(result.pixels[0], super::super::frame::image(&expected, 1, 1).pixels[0]);
        assert_ne!(result.pixels[0], plain.pixels[0]);
    }

    #[test]
    fn film_thumbnails_bound_visible_work_reuse_textures_and_reset_for_new_sources() {
        let src: Arc<[Pixel]> = vec![[0.5, 0.3, 0.4, 1.]; 32].into();
        let mut cache = Cache::default();
        egui::Context::default()
            .run_ui(Default::default(), |ui| {
                let area = Rect::from_min_size(ui.min_rect().min, egui::vec2(60., 48.));
                let stock = FilmSimulation::STOCKS[0];
                cache.frame(&src, 0, 0, None).paint(ui, area, stock);
                let mut frame = cache.frame(&src, 4, 8, None);
                frame.paint(ui, area.translate(egui::vec2(-9999., -9999.)), stock);
                assert!(frame.cache.reduced.is_none());
                for &s in &FilmSimulation::STOCKS[..5] {
                    frame.paint(ui, area, s);
                }
                assert_eq!(cache.textures.len(), PER_FRAME);
                let id = cache.textures[0].1.id();
                cache.frame(&src, 4, 8, None).paint(ui, area, stock);
                assert_eq!(cache.textures[0].1.id(), id);
                let other: Arc<[Pixel]> = vec![[1.; 4]; 32].into();
                cache.frame(&other, 4, 8, None).paint(ui, area, stock);
                assert_eq!(cache.textures.len(), 1);
                assert_ne!(cache.textures[0].1.id(), id);
                assert_eq!(cache.reduced.as_ref().unwrap().pixels[0], [1.; 4]);
            })
            .textures_delta
            .clear();
    }
}
