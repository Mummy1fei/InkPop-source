//! Append a single filter or an ordered stack to another smart object. Work on
//! a detached stack until its source has rendered, including for linked targets.
use super::*;

const CMD: &str = "layer.smartFilter.copy";

pub(super) fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let layer = |key: &str| p.get(key).and_then(Value::as_u64).map(LayerId).ok_or_else(|| bad(CMD, format!("pass a layer ID for `{key}`")));
    let source = layer("layer")?;
    let target = layer("target")?;
    if source == target {
        return Err(other("Choose another smart object."));
    }
    let index = p.get("index").map(|n| n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(CMD, "invalid filter index"))).transpose()?;
    s.edit("Copy Smart Filters", |doc, _| {
        let src = smart(doc, source)?;
        let dest = smart(doc, target)?;
        let locks = doc.effective_locks(target);
        if locks.all || locks.pixels {
            return Err(other("The destination layer is locked."));
        }
        let filters = match index {
            Some(i) => std::slice::from_ref(src.smart_filters.get(i).ok_or_else(|| bad(CMD, "invalid filter index"))?),
            None if src.smart_filters.is_empty() => return Err(other("the smart object has no smart filters")),
            None => src.smart_filters.as_slice(),
        };
        ensure_replayable_stack(dest)?;
        // Hidden items also need to be replayable when subsequently enabled.
        for filter in filters {
            let cmd = filter.command.as_str();
            if cmd == UNSUPPORTED_FILTER
                || crate::commands::find(cmd).is_none()
                || !(cmd.starts_with("filter.")
                    || cmd.starts_with("image.adjustments.")
                    || matches!(cmd, crate::plugin_cmds::RUN | crate::distort_cmds::PUPPET_SMART | crate::distort_cmds::PERSPECTIVE_SMART))
                || !(0.0..=1.0).contains(&filter.opacity)
            {
                return Err(other(PRESERVED_FILTER_REPLAY_ERROR));
            }
            if filter.command == "filter.cameraRaw" {
                crate::lens_cmds::raw_params(&filter.command, &filter.params)?.validate().map_err(|e| bad(CMD, e))?;
            }
        }
        let mut result = dest.clone();
        let start = result.smart_filters.len();
        // One mask and one master visibility switch per object. A single
        // filter never carries those controls across to another object.
        if index.is_none() && start == 0 {
            result.filters_enabled = src.filters_enabled;
            if result.filter_mask.is_none() {
                result.filter_mask.clone_from(&src.filter_mask);
            }
        }
        result.smart_filters.extend_from_slice(filters);
        let count = filters.len();
        let pixels =
            render(doc, &result)?.ok_or_else(|| other("the smart object's contents are unavailable (missing linked file?), so it can't be re-rendered"))?;
        result.cache = Some(pixels);
        *smart_mut(doc, target)? = result;
        Ok(json!({"layer":target.0,"source":source.0,"index":start,"count":count}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Session, LayerId, LayerId) {
        let mut s = Session::new();
        s.execute("file.new", json!({"width":32,"height":24,"background":"transparent"})).unwrap();
        s.execute("select.rect", json!({"x":0,"y":0,"width":20,"height":10})).unwrap();
        s.execute("edit.fill", json!({"color":"#4860a0"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        let src = s.active().unwrap().active_layer.unwrap();
        s.execute("select.rect", json!({"x":0,"y":0,"width":10,"height":10})).unwrap();
        s.execute("filter.cameraRaw", json!({"exposure":1.0})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("layer.smartFilter.blendingOptions", json!({"blend":"screen","opacity":0.6})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius":2})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"visible":false})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color":"#39704a"})).unwrap();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        let dst = s.active().unwrap().active_layer.unwrap();
        (s, src, dst)
    }

    fn object(s: &Session, id: LayerId) -> &SmartObject {
        smart(&s.active().unwrap().doc, id).unwrap()
    }

    #[test]
    fn smart_filter_copy_appends_to_an_existing_stack_and_undoes_once() {
        let (mut s, src, dst) = fixture();
        s.execute("select.rect", json!({"x":12,"y":8,"width":14,"height":10})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius":1})).unwrap();
        let source = object(&s, src).clone();
        let prior = object(&s, dst).clone();
        let request = json!({"layer":src.0,"target":dst.0,"index":0});
        let r = s.execute(CMD, request).unwrap();
        assert_eq!(r, json!({"layer":dst.0,"source":src.0,"index":1,"count":1}));
        let changed = object(&s, dst).clone();
        assert_eq!(changed.filter_mask, prior.filter_mask);
        assert_eq!(changed.smart_filters[0], prior.smart_filters[0]);
        assert_eq!(changed.smart_filters[1], source.smart_filters[0]);
        assert_ne!(changed.cache, prior.cache);
        assert_eq!(object(&s, src), &source);
        s.undo();
        assert_eq!(object(&s, dst), &prior);
        s.redo();
        assert_eq!(object(&s, dst), &changed);
        s.execute("layer.smartFilter.setParams", json!({"layer":dst.0,"index":1,"params":{"exposure":-1.0}})).unwrap();
        assert_eq!(object(&s, src), &source);
        assert_eq!(object(&s, dst).smart_filters[1].params["exposure"], -1.0);
    }

    #[test]
    fn smart_filter_copy_group_keeps_visibility_mask_order_and_existing_target_controls() {
        let (mut s, src, dst) = fixture();
        s.execute("layer.smartFilter.disableSmartFilters", json!({"layer":src.0})).unwrap();
        let source = object(&s, src).clone();
        let request = json!({"layer":src.0,"target":dst.0});
        s.execute(CMD, request.clone()).unwrap();
        let copied = object(&s, dst);
        assert_eq!(copied.smart_filters, source.smart_filters);
        assert!(!copied.filters_enabled);
        assert!(source.filter_mask.is_some());
        assert_eq!(copied.filter_mask, source.filter_mask);
        s.execute("layer.smartFilter.disableFilterMask", json!({"layer":dst.0})).unwrap();
        s.execute("layer.smartFilter.disableSmartFilters", json!({"layer":src.0})).unwrap();
        s.execute(CMD, request).unwrap();
        let appended = object(&s, dst);
        assert!(!appended.filters_enabled);
        assert!(!appended.filter_mask.as_ref().unwrap().enabled);
        assert_eq!(appended.smart_filters.len(), 4);
        assert_eq!(&appended.smart_filters[2..], source.smart_filters);
        assert!(object(&s, src).filter_mask.as_ref().unwrap().enabled);
    }

    fn rejected(s: &mut Session, p: Value) {
        let doc = s.active().unwrap().doc.clone();
        let revision = s.active().unwrap().revision;
        let history = s.active().unwrap().history.past_len();
        assert!(s.execute(CMD, p).is_err());
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        assert_eq!(s.active().unwrap().revision, revision);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }

    #[test]
    fn smart_filter_copy_rejects_invalid_layers_locked_targets_and_bad_indices_atomically() {
        let (mut s, src, dst) = fixture();
        s.execute("layer.new.layer", json!({})).unwrap();
        let raster = s.active().unwrap().active_layer.unwrap();
        for target in [raster.0, src.0, u64::MAX] {
            rejected(&mut s, json!({"layer":src.0,"target":target}));
        }
        for index in [json!(2), json!(u64::MAX), json!(-1), json!(null), json!("0")] {
            rejected(&mut s, json!({"layer":src.0,"target":dst.0,"index":index}));
        }
        for key in ["pixels", "all"] {
            s.execute("layer.setProps", json!({"layer":dst.0,"locks":{(key):true}})).unwrap();
            rejected(&mut s, json!({"layer":src.0,"target":dst.0}));
            s.execute("layer.setProps", json!({"layer":dst.0,"locks":{(key):false}})).unwrap();
        }
    }

    #[test]
    fn smart_filter_copy_preserves_unapproved_raw_opaque_and_invalid_filters() {
        let (mut s, src, dst) = fixture();
        let request = json!({"layer":src.0,"target":dst.0});
        let filter = object(&s, src).smart_filters[0].clone();
        for variant in 0..4 {
            let mut trial = filter.clone();
            trial.visible = false;

            let id = match variant {
                0 | 1 => {
                    trial.params[crate::ps_collaboration_cmds::RAW_TEMPLATE_KEY] = json!({});
                    if variant == 0 { src } else { dst }
                }
                2 => {
                    trial.command = UNSUPPORTED_FILTER.into();
                    src
                }

                _ => {
                    trial.params["exposure"] = json!("bad");
                    src
                }
            };
            s.edit("fixture", |doc, _| {
                smart_mut(doc, id)?.smart_filters = vec![trial];
                Ok(())
            })
            .unwrap();
            rejected(&mut s, request.clone());
            s.undo();
        }
    }
}
