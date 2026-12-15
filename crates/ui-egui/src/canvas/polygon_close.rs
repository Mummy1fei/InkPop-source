//! A lone Ctrl/Command tap closes an active polygon on release. The release is
//! what distinguishes the gesture from Ctrl+Z, Ctrl+Space, or Ctrl-click.

use egui::{Context, Event, Id, Key, Modifiers};
use photocraft_doc::DocId;

use crate::{PhotocraftApp, state::Tool};

pub(super) fn only_control(modifiers: Modifiers) -> bool {
    crate::hold_keys::control_held(modifiers) && !modifiers.alt && !modifiers.shift && !(modifiers.ctrl && modifiers.mac_cmd)
}

#[derive(Clone, Copy, Default)]
struct ControlTap {
    modifiers: Modifiers,
    armed: Option<DocId>,
    frame: Option<u64>,
}

pub(super) fn modifier_tap(app: &PhotocraftApp, ctx: &Context, editable: bool, keyboard_available: bool) -> bool {
    let id = Id::new(("pc-polygon-control-tap", ctx.viewport_id()));
    if !editable {
        // A secondary view should neither close the polygon nor claim the input pass.
        return false;
    }
    let owner = app.polygon_document.filter(|_| {
        keyboard_available
            && app.ui.tool == Tool::PolygonLasso
            && app.ui.polygon.len() >= 3
            && app.drag.is_none()
            && app.ui.transform.is_none()
            && app.jpeg_options.is_none()
            && app.ui.canvas_tool_menu.is_none()
            && !crate::layer_row_ui::rename_active(ctx)
            && !crate::hold_keys::keyboard_protected(app, ctx)
    });
    let mut tap = ctx.data(|data| data.get_temp::<ControlTap>(id)).unwrap_or_default();
    let frame = ctx.cumulative_frame_nr();
    if tap.frame == Some(frame) {
        return false;
    }
    if tap.frame != frame.checked_sub(1) || tap.armed != owner {
        tap.armed = None;
    }
    tap.frame = Some(frame);
    let mac = ctx.os().is_mac();
    let control_key = |key: Key| matches!(key, Key::ControlLeft | Key::ControlRight) || mac && matches!(key, Key::SuperLeft | Key::SuperRight);
    let close = ctx.input(|input| {
        // Earlier consumers may remove a key event from `input.events`. The raw
        // events still tell us if there was a shortcut between Ctrl down and up.
        let events = &input.raw.events;
        if !input.focused || input.viewport().focused == Some(false) || events.iter().any(|event| matches!(event, Event::WindowFocused(_))) {
            tap.armed = None;
            tap.modifiers = input.modifiers;
            return false;
        }
        let mut close = false;
        for event in events {
            match event {
                Event::ModifiersChanged(modifiers) => {
                    if let Some(owner) = owner {
                        // Native backends send the physical key as well as the modifier change.
                        if tap.modifiers.is_none() && only_control(*modifiers) && input.keys_down.iter().copied().all(control_key) && !input.pointer.any_down()
                        {
                            tap.armed = Some(owner);
                        } else if !only_control(*modifiers) {
                            close |= modifiers.is_none() && tap.armed.take() == Some(owner);
                            tap.armed = None;
                        }
                    }
                    tap.modifiers = *modifiers;
                }
                Event::Key { key, .. } if control_key(*key) => {}
                Event::Key { .. } | Event::PointerButton { .. } | Event::MouseWheel { .. } | Event::Copy | Event::Cut | Event::Paste(_) => {
                    tap.armed = None;
                }
                _ => {}
            }
        }
        if tap.modifiers != input.modifiers {
            tap.armed = None;
            tap.modifiers = input.modifiers;
        }
        close
    });
    ctx.data_mut(|data| data.insert_temp(id, tap));
    close
}
