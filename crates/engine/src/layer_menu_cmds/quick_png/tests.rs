use super::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const COMMAND: &str = "layer.quickExportAsPng";
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct OutputDir(PathBuf);

impl OutputDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("pc-quick-png-v136-{}-{}", std::process::id(), NEXT_DIR.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for OutputDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":40,"height":30,"depth":16,"background":"transparent"})).unwrap();
    s
}

fn filled(name: &str, fmt: PixelFormat, rect: Rect, rgba: [f32; 4]) -> Layer {
    let mut layer = Layer::raster(name, fmt);
    layer.surface_mut().unwrap().fill_rect(rect, &rgba);
    layer
}

#[test]
fn batch_writes_one_independently_trimmed_png_per_requested_layer() {
    let mut s = session();
    let (red, green, blue, group) = s
        .edit("setup", |doc, active| {
            let fmt = doc.pixel_format();
            let mut red = filled("Hero", fmt, Rect::new(5, 4, 9, 10), [1., 0., 0., 1.]);
            red.surface_mut().unwrap().fill_rect(Rect::new(6, 5, 7, 6), &[0.; 4]);
            let green = filled("hero", fmt, Rect::new(12, 6, 17, 10), [0., 1., 0., 1.]);
            let mut blue = filled("..\\bad/leaf:<>", fmt, Rect::new(22, 8, 25, 14), [0., 0., 1., 1.]);
            blue.visible = false;
            let (red_id, green_id, blue_id) = (red.id, green.id, blue.id);
            let mut group = Layer::group("COM¹.route", vec![green, blue]);
            group.visible = false;
            let group_id = group.id;
            let excluded = filled("Excluded", fmt, doc.bounds(), [1., 0., 1., 1.]);
            doc.layers = vec![red, group, excluded];
            *active = Some(red_id);
            Ok((red_id, green_id, blue_id, group_id))
        })
        .unwrap();
    for layer in [green, blue, group] {
        s.execute("layer.select", json!({"layer":layer.0,"mode":"add"})).unwrap();
    }
    let before = s.active().unwrap().clone();
    assert_eq!(before.selected_layers(), vec![red, group, green, blue]);
    let dir = OutputDir::new();
    fs::write(dir.0.join("hErO.PnG"), b"existing image").unwrap();
    fs::create_dir(dir.0.join("HERO-2.PNG")).unwrap();
    let out = s.execute(COMMAND, json!({"layers":[red.0,green.0,blue.0,group.0],"directory":dir.0})).unwrap();
    assert_eq!(out["requested"], 4);
    assert_eq!(out["exported"], 4);
    assert_eq!(out["failures"], json!([]));
    assert_eq!(fs::read(dir.0.join("hErO.PnG")).unwrap(), b"existing image");
    assert!(dir.0.join("HERO-2.PNG").is_dir());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 6);
    let other = OutputDir::new();
    for (item, (layer, name, (w, h), rgba)) in out["files"].as_array().unwrap().iter().zip([
        (red, "Hero-3.png", (4, 6), [1., 0., 0., 1.]),
        (green, "hero-4.png", (5, 4), [0., 1., 0., 1.]),
        (blue, "_bad_leaf___.png", (3, 6), [0., 0., 1., 1.]),
        (group, "_COM¹.route.png", (5, 4), [0., 1., 0., 1.]),
    ]) {
        assert_eq!(item["layer"], layer.0);
        assert_eq!(item["width"], w);
        assert_eq!(item["height"], h);
        let path = Path::new(item["path"].as_str().unwrap());
        assert_eq!(path.parent(), Some(dir.0.as_path()));
        assert_eq!(path.file_name().unwrap().to_str(), Some(name));
        let bytes = fs::read(path).unwrap();
        assert_eq!(item["bytes"], bytes.len());
        let png = photocraft_codecs::decode(&bytes).unwrap();
        assert_eq!(png.dimensions(), (w, h));
        let pixels = png.to_rgba_f32();
        assert_eq!(&pixels[..4], &rgba);
        if layer == red {
            let hole = (w as usize + 1) * 4;
            assert_eq!(&pixels[hole..hole + 4], &[0.; 4]);
        }
        let old_path = other.0.join(name);
        s.execute(COMMAND, json!({"layer":layer.0, "path":old_path})).unwrap();
        assert_eq!(fs::read(old_path).unwrap(), bytes);
    }
    let after = s.active().unwrap();
    assert!(Arc::ptr_eq(&before.doc, &after.doc));
    assert_eq!(before.revision, after.revision);
    assert_eq!(before.active_layer, after.active_layer);
    assert_eq!(before.selected_layers, after.selected_layers);
    assert_eq!(before.layer_anchor, after.layer_anchor);
}

#[test]
fn malformed_batch_requests_write_nothing() {
    let mut s = session();
    let valid = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let dir = OutputDir::new();
    let missing = dir.0.join("missing");
    let path = dir.0.join("single.png");
    for params in [
        json!({"layers":[],"directory":dir.0}),
        json!({"layers":[valid,valid],"directory":dir.0}),
        json!({"layers":[valid,u64::MAX],"directory":dir.0}),
        json!({"layers":[valid, null],"directory":dir.0}),
        json!({"layers":"invalid","directory":dir.0}),
        json!({"layers":[valid],"directory":missing}),
        json!({"layers":[valid],"directory":false}),
        json!({"layers":[valid]}),
        json!({"directory":dir.0}),
        json!({"layers":[valid],"directory":dir.0,"layer":valid,"path":path}),
    ] {
        assert!(s.execute(COMMAND, params.clone()).is_err(), "{params}");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }
}

#[test]
fn empty_layer_failure_does_not_discard_the_successful_exports() {
    let mut s = session();
    let (blank, painted) = s
        .edit("setup", |doc, active| {
            let fmt = doc.pixel_format();
            let blank = active.unwrap();
            let l = filled("B", fmt, Rect::new(5, 4, 9, 10), [0.2, 0.4, 0.6, 1.]);
            let painted = l.id;
            doc.layers.push(l);
            Ok((blank, painted))
        })
        .unwrap();
    let dir = OutputDir::new();
    let out = s.execute(COMMAND, json!({"layers":[blank.0,painted.0],"directory":dir.0})).unwrap();
    assert_eq!(out["requested"], 2);
    assert_eq!(out["exported"], 1);
    assert_eq!(out["files"][0]["layer"], painted.0);
    assert_eq!(out["failures"][0]["layer"], blank.0);
    assert!(out["failures"][0]["error"].as_str().unwrap().contains("layer is empty"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    assert!(dir.0.join("B.png").is_file());
}

#[test]
fn exclusive_write_handles_a_filename_created_after_directory_scan() {
    let dir = OutputDir::new();
    let mut destination = Destination::open(&dir.0).unwrap();
    fs::write(dir.0.join("A.png"), b"concurrent writer").unwrap();
    assert_eq!(destination.write("A", b"new image").unwrap(), dir.0.join("A-2.png"));
    assert_eq!(fs::read(dir.0.join("A.png")).unwrap(), b"concurrent writer");
    assert_eq!(fs::read(dir.0.join("A-2.png")).unwrap(), b"new image");
}

#[test]
fn name_sanitizing_handles_device_paths_and_long_multibyte_names() {
    assert_eq!(png_stem(" . . "), "Layer");
    assert_eq!(png_stem("lPt2 .notes"), "_lPt2 .notes");
    assert_eq!(png_stem(" CON   "), "_CON");
    assert_eq!(png_stem("NUL.png"), "_NUL.png");
    assert_eq!(png_stem("cOm²"), "_cOm²");
    assert_eq!(png_stem("插画|雪\n .. "), "插画_雪_");
    let prefix = png_stem(&"雪".repeat(400));
    assert_eq!(prefix.chars().count(), 66);
}
