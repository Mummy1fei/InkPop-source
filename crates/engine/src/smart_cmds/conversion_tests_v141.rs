use super::*;
use photocraft_color::{ColorMode, SampleType};
use photocraft_compose::Buffer;

fn reference(buf: &Buffer, fmt: PixelFormat, keep: Rect) -> Surface {
    let data: Vec<f32> = buf.px.iter().flat_map(|p| photocraft_raster::from_rgba(&fmt, *p)).collect();
    let mut s = Surface::new(fmt);
    s.write_region(buf.rect, &data);
    s.prune();
    let mut s = photocraft_algo::resample::crop_surface(&s, keep);
    s.prune();
    s
}

#[test]
fn cropped_composite_preserves_depth_channels_and_hidden_rgb() {
    let rect = Rect::new(-4, 253, 9, 261);
    let mut buf = Buffer::filled(rect, [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(visible_bounds(&buf), Rect::EMPTY);
    buf.px[15] = [-0.4, 0.5, 2.0, 1.0];
    buf.px[59] = [0.4, 0.3, 0.9, 0.0];
    buf.px[88] = [0.4, 0.1, 0.3, 0.0001];
    let bounds = visible_bounds(&buf);
    assert_eq!(bounds, Rect::new(-2, 254, 7, 260));
    for sample in SampleType::ALL {
        for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale] {
            for alpha in [true, false] {
                let fmt = PixelFormat::new(mode, sample, alpha);
                for keep in [bounds, rect, Rect::EMPTY, Rect::new(2, 254, 100, 255)] {
                    assert_eq!(buf.to_surface(fmt, keep), reference(&buf, fmt, keep), "{fmt:?} {keep:?}");
                }
            }
        }
    }
}

#[test]
fn owned_background_reuses_pixels_and_preserves_borrowed_api() {
    let buf = Buffer::filled(Rect::new(-1, 4, 1, 9), [0.25, 1.0, 0.5, 0.5]);
    let ptr = buf.px.as_ptr();
    let bg = [1.0, 0.0, 0.5];
    let borrowed = buf.over_background(bg);
    assert_eq!(buf.px[0][3], 0.5);
    let owned = buf.into_over_background(bg);
    assert_eq!(owned.px.as_ptr(), ptr);
    assert_eq!(owned, borrowed);
    assert_eq!(owned.px[0], [0.625, 0.5, 0.5, 1.0]);
}

#[test]
fn near_opaque_and_hdr_source_still_require_compositing() {
    for (fmt, pixel) in [
        (PixelFormat::RGBA8, [0.0, 0.0, 0.0, 254.0 / 255.0]),
        (PixelFormat::RGBA16, [0.0, 0.0, 0.0, 65534.0 / 65535.0]),
        (PixelFormat::RGBA16, [0.0, 0.0, 0.0, 255.0 / 65535.0]),
        (PixelFormat::RGBA32F, [1.01, 0.0, 0.0, 1.0]),
        (PixelFormat::RGBA32F, [0.0, f32::NAN, 0.0, 1.0]),
    ] {
        let mut doc = Document::new("alpha", Size::new(257, 2), ColorMode::Rgb, fmt.sample);
        let mut s = Surface::new(fmt);
        s.fill_rect(doc.bounds(), &[0.3, 0.4, 0.5, 1.0]);
        s.write_pixel(256, 1, &pixel);
        doc.layers.push(Layer::new("source", LayerContent::Raster(s)));
        assert!(native_source(&doc, fmt).is_none());
    }
}
