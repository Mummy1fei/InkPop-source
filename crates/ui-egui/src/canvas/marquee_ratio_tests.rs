use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::{PhotocraftApp, Tool};
use egui::Modifiers;
use serde_json::json;

fn fixed() -> ToolOptions {
    ToolOptions { marquee_style: "fixedRatio".into(), marquee_width: 24., marquee_height: 10., ..Default::default() }
}

#[test]
fn full_width_caps_both_axes_and_reversing_the_drag_shrinks_again() {
    let options = fixed();
    let d = Drag::new(Tool::RectMarquee, [0., 54.], vec![], Modifiers::NONE, false);
    let bounds = |end| clipped_readout(bounded_corners(&options, &d, end, [1224, 690]), [1224, 690]);
    for y in [564., 690., 970.] {
        assert_eq!(bounds([1224., y]), [0., 54., 1224., 564.]);
    }
    assert_eq!(bounds([720., 354.]), [0., 54., 720., 354.]);
}

#[test]
fn fixed_ratio_in_every_direction_preserves_anchor_and_uses_nearest_pixels() {
    let mut options = fixed();
    for (w, h) in [(24., 10.), (10., 24.), (1., 1.), (1.25, 2.75)] {
        options.marquee_width = w;
        options.marquee_height = h;
        for centered in [false, true] {
            for start in [[80., 45.], [61.3, 71.7], [0., 0.], [201., 121.]] {
                let mut d = Drag::new(Tool::EllipseMarquee, start, vec![], Modifiers::NONE, false);
                d.live.shift = true;
                d.live.alt = centered;
                for end in [[-50., -50.], [-50., 400.], [500., 400.], [500., -50.], [111.6, 30.1]] {
                    let (a, b) = bounded_corners(&options, &d, end, [201, 121]);
                    let [x, y, r, bottom] = marquee_px(a, b);
                    assert!(x >= 0. && y >= 0. && r <= 201. && bottom <= 121.);
                    assert!(((r - x) * f64::from(h) - (bottom - y) * f64::from(w)).abs() <= 0.5 * f64::from(w + h) + 1e-6);
                    if centered {
                        assert!(((r + x) / 2. - start[0].round()).abs() <= 0.5 && ((bottom + y) / 2. - start[1].round()).abs() <= 0.5);
                    } else {
                        assert_eq!(a, start.map(f64::round));
                    }
                }
            }
        }
    }
}

#[test]
fn alt_at_press_is_subtract_until_repressed_and_space_moves_the_anchor() {
    let mut d = Drag::new(Tool::RectMarquee, [60., 40.], vec![[60., 40., 1.], [120., 65., 1.]], Modifiers::ALT, false);
    let bounds = |d: &Drag, end| bounded_corners(&fixed(), d, end, [240, 140]);
    assert_eq!(bounds(&d, [120., 65.]), ([60., 40.], [120., 65.]));
    d.shift_to([150., 85.]);
    assert_eq!(bounds(&d, [150., 85.]), ([90., 60.], [150., 85.]));
    d.track(Modifiers::NONE);
    d.track(Modifiers::ALT);
    assert_eq!(bounds(&d, [450., 200.]), ([0., 23.], [180., 98.]));
}

#[test]
fn actual_mask_at_edge_matches_fixed_ratio_for_both_tools_and_combine_modes() {
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee] {
        for mode in [0, 1, 2, 3] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width":240,"height":160})).unwrap();
            if mode >= 2 {
                app.run("select.rect", json!({"x":0,"y":0,"width":240,"height":160})).unwrap();
            }
            app.ui.tool = tool;
            app.ui.selection_mode = mode;
            app.ui.tool_options = fixed();
            for event in [
                ToolEvent::Down { x: 0., y: 10., pressure: 1. },
                ToolEvent::Move { x: 240., y: 110., pressure: 1. },
                ToolEvent::Move { x: 240., y: 160., pressure: 1. },
                ToolEvent::Up { x: 240., y: 250. },
            ] {
                tool_event(&mut app, event, Modifiers::NONE);
            }
            let mask = app.session.active().unwrap().doc.selection.as_ref().unwrap();
            let selected = |x, y| mask.sample_channel(x, y, 0) > 0.5;
            assert_eq!(selected(120, 60), mode != 2);
            assert_eq!(selected(120, 115), mode == 2);
            if mode != 2 {
                assert_eq!(mask.content_bounds(), photocraft_geom::Rect::new(0, 10, 240, 110));
                assert_eq!(selected(2, 12), tool == Tool::RectMarquee);
            }
        }
    }
}

#[test]
fn tangential_edge_drags_face_inward_but_outward_motion_is_not_mirrored() {
    let options = fixed();
    for (start, outside, tip) in [([0., 0.], -100., [120., 50.]), ([240., 0.], 340., [120., 50.])] {
        let d = Drag::new(Tool::RectMarquee, start, vec![], Modifiers::NONE, false);
        let bounds = |end| bounded_corners(&options, &d, end, [240, 160]);
        assert_eq!(bounds([outside, 50.]), (start, tip));
        assert_eq!(bounds([outside, 0.]), (start, start));
    }
}
