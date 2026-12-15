//! Copy a layer mask within the active document, as one undoable edit.
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const COPY: &str = "layer.layerMask.copy";
const LABEL: &str = "Copy Layer Mask";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: COPY,
        label: LABEL,
        menu: &[],
        shortcut: None,
        params: r#"{"source":id,"target":id}"#,
        enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
        run: copy,
        journal: true,
    }]
}

fn copy(s: &mut Session, params: &Value) -> Result<Value> {
    let id = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_u64)
            .map(LayerId)
            .ok_or_else(|| EngineError::BadParams { cmd: COPY.into(), msg: format!("{key} must be a layer id") })
    };
    let (source, target) = (id("source")?, id("target")?);
    if source == target {
        return Err(EngineError::BadParams { cmd: COPY.into(), msg: "choose a different target layer".into() });
    }
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let src = doc.layer(source).ok_or(EngineError::NoLayer(source))?;
    let mask = src.mask.as_ref().ok_or_else(|| EngineError::Other("The source layer has no mask.".into()))?;
    if doc.layer(target).ok_or(EngineError::NoLayer(target))?.mask.is_some() {
        return Err(EngineError::Other("The target layer already has a mask.".into()));
    }
    let locks = doc.effective_locks(target);
    if locks.all || locks.pixels {
        return Err(EngineError::Other("The target layer is locked.".into()));
    }
    // Keep the default value, off-canvas tiles and properties. Surface tiles
    // are copy-on-write, so later painting on either mask remains independent.
    let mask = mask.clone();
    s.edit(LABEL, |doc, active| {
        crate::extra_cmds::background_to_layer_for_mask(doc, target);
        doc.layer_mut(target).ok_or(EngineError::NoLayer(target))?.mask = Some(mask);
        *active = Some(target);
        Ok(())
    })?;
    Ok(json!({"source": source.0, "target": target.0}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Document, Layer, LayerMask, Size};

    fn setup(configure: impl FnOnce(&mut Layer)) -> (Session, LayerId, LayerId) {
        let mut doc = Document::new("Mask", Size::new(16, 10), ColorMode::Rgb, SampleType::U8);
        let mut src = Layer::raster("Source", doc.pixel_format());
        let mut mask = LayerMask { enabled: false, linked: false, density: 0.75, feather: 2.0, ..LayerMask::reveal_all() };
        mask.surface.write_pixel(-4, 0, &[0.25]);
        mask.surface.write_pixel(3, 1, &[0.0]);
        src.mask = Some(mask);
        let mut dest = Layer::raster("Target", doc.pixel_format());
        configure(&mut dest);
        let (source, target) = (src.id, dest.id);
        doc.layers = vec![dest, src];
        let mut s = Session::new();
        s.add_document(doc, None);
        (s, source, target)
    }

    #[test]
    fn copy_mask_preserves_properties_and_pixels_with_independent_edits() {
        let (mut s, src, dst) = setup(|layer| {
            layer.name = "Background".into();
            layer.locks.transparency = true;
            layer.locks.position = true;
        });
        let before = s.active().unwrap().doc.clone();
        let expected = before.layer(src).unwrap().mask.as_ref().unwrap();
        s.execute(COPY, json!({"source":src.0, "target":dst.0})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.active_layer, Some(dst));
        assert_eq!(st.doc.layers[0].id, dst);
        assert_eq!(st.doc.layers[0].name, "Layer 0");
        assert_eq!(st.doc.layer(dst).unwrap().mask.as_ref(), Some(expected));
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc, before);
        assert!(!s.undo());
        assert!(s.redo());
        assert_eq!(s.active().unwrap().doc.layer(dst).unwrap().mask.as_ref(), Some(expected));
        s.edit("Change copy", |doc, _| {
            let m = doc.layer_mut(dst).unwrap().mask.as_mut().unwrap();
            m.surface.write_pixel(3, 1, &[1.0]);
            m.enabled = true;
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.layer(src).unwrap().mask.as_ref(), Some(expected));
        assert_ne!(doc.layer(dst).unwrap().mask.as_ref(), Some(expected));
    }

    #[test]
    fn copy_mask_rejects_invalid_inputs_without_history() {
        let (mut s, src, dst) = setup(|_| {});
        let before = s.active().unwrap().doc.clone();
        for p in [
            json!({}),
            json!({"source":src.0}),
            json!({"source":"x","target":dst.0}),
            json!({"source":src.0,"target":-1}),
            json!({"source":src.0,"target":u64::MAX}),
            json!({"source":u64::MAX,"target":dst.0}),
            json!({"source":src.0,"target":src.0}),
            json!({"source":dst.0,"target":src.0}),
        ] {
            assert!(s.execute(COPY, p).is_err());
        }
        assert_eq!(s.active().unwrap().doc, before);
        assert!(!s.undo());
        for kind in ["masked", "pixels", "group"] {
            let (mut s, src, dst) = setup(|l| match kind {
                "masked" => l.mask = Some(LayerMask::hide_all()),
                "pixels" => l.locks.pixels = true,
                _ => {}
            });
            if kind == "group" {
                let mut doc = (*s.active().unwrap().doc).clone();
                let mut group = Layer::group("Locked", vec![doc.layers.remove(0)]);
                group.locks.all = true;
                doc.layers.insert(0, group);
                s.add_document(doc, None);
            }
            let before = s.active().unwrap().doc.clone();
            assert!(s.execute(COPY, json!({"source":src.0,"target":dst.0})).is_err());
            assert_eq!(s.active().unwrap().doc, before);
            assert!(!s.undo());
        }
    }
}
