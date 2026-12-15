//! Preserve reveal/focus FIFO while applying reused-host geometry before painting.

pub(super) fn take_prepaint_geometry(commands: &mut Vec<egui::ViewportCommand>) -> Vec<egui::ViewportCommand> {
    let mut geometry = Vec::new();
    let mut deferred = Vec::new();
    for command in core::mem::take(commands) {
        if matches!(command, egui::ViewportCommand::OuterPosition(_) | egui::ViewportCommand::InnerSize(_)) {
            geometry.push(command);
        } else {
            deferred.push(command);
        }
    }
    *commands = deferred;
    geometry
}

/// An immediate viewport has no deferred callback. egui leaves its output
/// class at the default (Root), including in nested end-pass output.
pub(super) fn is_root_child_immediate(id: egui::ViewportId, output: &egui::ViewportOutput) -> bool {
    id != egui::ViewportId::ROOT && output.parent == egui::ViewportId::ROOT && output.viewport_ui_cb.is_none()
}

/// Only a standalone move from the current panel drag may leave the normal FIFO.
/// Leave resize, focus, hide, close and any other compound updates untouched.
pub(super) fn take_panel_position(commands: &mut Vec<egui::ViewportCommand>, marked: bool, pending: bool) -> Option<egui::ViewportCommand> {
    if marked && !pending && matches!(commands.as_slice(), [egui::ViewportCommand::OuterPosition(p)] if p.is_finite()) { commands.pop() } else { None }
}

#[cfg(test)]
mod immediate_geometry_tests {
    use super::{take_panel_position, take_prepaint_geometry};

    #[test]
    fn only_a_marked_solitary_panel_move_is_taken_once() {
        use egui::ViewportCommand as C;
        let position = C::OuterPosition(egui::pos2(-120.0, 430.0));
        for other in [C::Visible(true), C::Visible(false), C::InnerSize(egui::vec2(320.0, 180.0)), C::Focus, C::Close, position.clone()] {
            for mut commands in [vec![other.clone(), position.clone()], vec![position.clone(), other]] {
                let original = commands.clone();
                assert!(take_panel_position(&mut commands, true, false).is_none());
                assert_eq!(commands, original);
            }
        }
        let mut commands = vec![position.clone()];
        assert!(take_panel_position(&mut commands, false, false).is_none());
        assert!(take_panel_position(&mut commands, true, true).is_none());
        assert_eq!(take_panel_position(&mut commands, true, false), Some(position));
        assert!(take_panel_position(&mut commands, true, false).is_none());
        let mut invalid = vec![C::OuterPosition(egui::pos2(f32::NAN, 0.0))];
        assert!(take_panel_position(&mut invalid, true, false).is_none());
        assert_eq!(invalid.len(), 1);
    }

    #[test]
    fn resizing_a_reused_menu_precedes_paint_but_visibility_and_focus_wait() {
        use egui::ViewportCommand as C;
        let mut commands =
            vec![C::Visible(false), C::OuterPosition(egui::pos2(40.0, 25.0)), C::InnerSize(egui::vec2(280.0, 700.0)), C::Visible(true), C::Focus];
        let geometry = take_prepaint_geometry(&mut commands);
        assert!(matches!(geometry.as_slice(), [C::OuterPosition(_), C::InnerSize(_)]));
        assert!(matches!(commands.as_slice(), [C::Visible(false), C::Visible(true), C::Focus]));
        assert!(take_prepaint_geometry(&mut commands).is_empty());
        assert!(matches!(commands.as_slice(), [C::Visible(false), C::Visible(true), C::Focus]));
    }
}
