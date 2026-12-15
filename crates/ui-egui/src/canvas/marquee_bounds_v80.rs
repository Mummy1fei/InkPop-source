//! Clip the live selection polygon in document coordinates. In particular an
//! ellipse crossing a canvas edge stays the original ellipse, rather than being
//! squeezed into its clipped bounding rectangle. No pixel buffers are touched.
use super::{Drag, marquee_corners, marquee_px};
use crate::state::ToolOptions;

/// Resolve once in document pixels for preview, readout and commit. A fixed
/// ratio must stop on *both* axes at the first edge. Clipping a larger box
/// afterwards would let one side grow independently and cut off ellipses.
pub(super) fn bounded_corners(options: &ToolOptions, drag: &Drag, end: [f64; 2], size: [u32; 2]) -> ([f64; 2], [f64; 2]) {
    let [w, h] = [options.marquee_width, options.marquee_height].map(f64::from);
    if options.marquee_style != "fixedRatio" || !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return marquee_corners(options, drag, end);
    }
    let centered = drag.marquee_mods().1;
    let axis = |start: f64, pointer: f64, length: u32| {
        let limit = f64::from(length);
        let anchor = start.round().clamp(0., limit);
        // Along an edge, ignore outward travel and extend towards the
        // interior. A purely outward gesture must never select its mirror.
        let delta = pointer.clamp(0., limit) - start.clamp(0., limit);
        let negative = anchor == limit || (anchor > 0. && delta < 0.);
        let room = if centered {
            anchor.min(limit - anchor)
        } else if negative {
            anchor
        } else {
            limit - anchor
        };
        (anchor, delta.abs(), room, if negative { -1. } else { 1. })
    };
    let (x, dx, available_x, sx) = axis(drag.start[0], end[0], size[0]);
    let (y, dy, available_y, sy) = axis(drag.start[1], end[1], size[1]);
    let scale = (dx / w).max(dy / h).min(available_x / w).min(available_y / h);
    // Round the whole extent, not each edge independently. For centred
    // drags an odd pixel goes on the pointer side of the anchor.
    let span = |anchor: f64, unit: f64, sign: f64| {
        let length = (scale * unit * if centered { 2. } else { 1. }).round();
        let start = if centered { anchor - sign * (length / 2.).floor() } else { anchor };
        (start, start + sign * length)
    };
    let (x0, x1) = span(x, w, sx);
    let (y0, y1) = span(y, h, sy);
    ([x0, y0], [x1, y1])
}

pub fn clip_polygon(points: Vec<[f64; 2]>, size: [u32; 2]) -> Vec<[f64; 2]> {
    if size.contains(&0) || points.iter().any(|point| point.iter().any(|value| !value.is_finite())) {
        return Vec::new();
    }
    let mut polygon = points;
    for (axis, edge, lower) in [(0, 0.0, true), (0, f64::from(size[0]), false), (1, 0.0, true), (1, f64::from(size[1]), false)] {
        let Some(mut previous) = polygon.last().copied() else { return polygon };
        let inside = |point: [f64; 2]| if lower { point[axis] >= edge } else { point[axis] <= edge };
        let mut previous_inside = inside(previous);
        let mut clipped = Vec::with_capacity(polygon.len().saturating_add(4));
        for current in polygon {
            let current_inside = inside(current);
            if current_inside != previous_inside {
                let denominator = current[axis] - previous[axis];
                if denominator != 0.0 && denominator.is_finite() {
                    let t = ((edge - previous[axis]) / denominator).clamp(0.0, 1.0);
                    let mut crossing = [previous[0] + (current[0] - previous[0]) * t, previous[1] + (current[1] - previous[1]) * t];
                    crossing[axis] = edge;
                    if crossing.iter().all(|value| value.is_finite()) {
                        clipped.push(crossing);
                    }
                }
            }
            if current_inside {
                clipped.push(current);
            }
            previous = current;
            previous_inside = current_inside;
        }
        polygon = clipped;
    }
    polygon
}

/// Display-size readout follows the in-canvas portion; the underlying ellipse
/// geometry is deliberately retained for the existing bounded engine command.
pub fn clipped_readout(corners: ([f64; 2], [f64; 2]), size: [u32; 2]) -> [f64; 4] {
    let [x0, y0, x1, y1] = marquee_px(corners.0, corners.1);
    [x0.clamp(0.0, f64::from(size[0])), y0.clamp(0.0, f64::from(size[1])), x1.clamp(0.0, f64::from(size[0])), y1.clamp(0.0, f64::from(size[1]))]
}

#[cfg(test)]
#[path = "marquee_bounds_tests_v80.rs"]
mod tests;

#[cfg(test)]
#[path = "marquee_ratio_tests.rs"]
mod ratio_tests;
