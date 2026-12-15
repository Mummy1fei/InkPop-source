//! Each native menu level owns one paint-only highlight. Hit testing, command
//! dispatch and flyout placement always use the real row, never an animated rect.
use crate::{Color32, Frame, Id, LayerId, Rect, Response, Shape, Ui, ViewportId, layers::ShapeIdx, mutex::Mutex};
use std::sync::Arc;

/// Paint-only vertical motion shared between native and embedded menus.
#[derive(Clone, Copy, Debug)]
pub struct MenuHighlight {
    row: usize,
    target: Rect,
    from: f32,
    start: f64,
    duration: f64,
    initial_slope: f32,
}

impl MenuHighlight {
    /// Returns the top edge and velocity (points per second) at the given time.
    pub fn sample(self, now: f64) -> (f32, f32) {
        if self.duration <= 0.0 || now < self.start {
            return (self.target.top(), 0.0);
        }
        let progress = ((now - self.start) / self.duration).clamp(0.0, 1.0) as f32;
        // Remaining distance is (1-t)^3 (1+(3-s)t). At rest the speed
        // peaks at t=1/3. For an incoming slope s in [0,3] the derivative
        // stays non-negative and both speed and acceleration end at zero.
        let remaining = 1.0 - progress;
        let delta = self.target.top() - self.from;
        let factor = 3.0 - self.initial_slope;
        let y = self.target.top() - delta * remaining.powi(3) * (1.0 + factor * progress);
        let speed = delta / self.duration as f32 * remaining.powi(2) * (self.initial_slope + 4.0 * factor * progress);
        (y, speed)
    }

    /// Advances to a logical row. Pass a zero duration to snap immediately.
    pub fn retarget(previous: Option<Self>, row: usize, target: Rect, now: f64, seconds: f32) -> Self {
        let steady = Self { row, target, from: target.top(), start: now, duration: 0.0, initial_slope: 0.0 };
        let Some(old) = previous else { return steady };
        if !seconds.is_finite() || seconds <= 0.0 || !now.is_finite() || now < old.start {
            return steady;
        }
        if row == old.row && target == old.target {
            return old;
        }
        let (from, speed) = old.sample(now);
        // Never sweep over disabled commands, separators, or a reflowed/scrolling list.
        let steps = row.abs_diff(old.row);
        if !(1..=3).contains(&steps)
            || target.size() != old.target.size()
            || target.left() != old.target.left()
            || ((target.top() - old.target.top()).abs() - target.height() * steps as f32).abs() > 1.0
        {
            return steady;
        }
        // A sampled pointer can already be several rows ahead. Tighten the
        // catch-up window with the cadence instead of restarting a full glide.
        let elapsed = (now - old.start) as f32;
        let rush = if steps > 1 {
            1.0
        } else if old.duration > 0.0 {
            ((0.09 - elapsed) / 0.07).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Prioritize position continuity at normal speeds. Ease the tighter
        // bound in over 20–50 ms per row, independently of the glide time.
        let blend = if steps > 1 {
            0.0
        } else if old.duration <= 0.0 {
            1.0
        } else {
            ((elapsed - 0.02) / 0.03).clamp(0.0, 1.0)
        };
        let limit = target.height() * (0.42 + 0.88 * blend * blend * (3.0 - 2.0 * blend));
        // Keep the drawn position on adjacent reversals, dropping momentum
        // away from the new destination. Never overshoot the active command.
        let reversing = (target.top() - old.target.top()) * (old.target.top() - old.from) < 0.0;
        let from = if reversing && steps == 1 { from } else { from.clamp(target.top() - limit, target.top() + limit) };
        let distance = target.top() - from;
        if distance.abs() <= 0.01 {
            return steady;
        }
        let duration = seconds.min(0.090 - 0.050 * rush);
        let initial_slope = (speed * duration / distance).clamp(0.0, 3.0);
        Self { from, duration: f64::from(duration), initial_slope, ..steady }
    }
}

#[derive(Clone, Copy)]
struct LastRow {
    pass: u64,
    motion: MenuHighlight,
}

pub(crate) struct Rows {
    layer: LayerId,
    selectable_only: bool,
    next: usize,
    slot: Option<ShapeIdx>,
    previous: Option<MenuHighlight>,
    current: Option<MenuHighlight>,
}

/// Apply vertical hover motion to a list of menu items without creating a child
/// UI or changing widget IDs. Use a stable, distinct ID for each menu level.
pub fn menu_motion_scope<R>(ui: &mut Ui, id: Id, content: impl FnOnce(&mut Ui) -> R) -> R {
    scope(ui, id, false, content)
}

pub(crate) fn scope<R>(ui: &mut Ui, id: Id, selectable_only: bool, content: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.is_sizing_pass() || !ui.is_visible() {
        return content(ui);
    }
    let key = Id::new(("egui-menu-motion", ui.viewport_id(), ui.layer_id(), id));
    let pass = ui.cumulative_pass_nr_for(ViewportId::ROOT);
    let previous = ui.data(|d| d.get_temp::<LastRow>(key)).filter(|last| pass.saturating_sub(last.pass) <= 1).map(|last| last.motion);
    let rows = Arc::new(Mutex::new(Rows { layer: ui.layer_id(), selectable_only, next: 0, slot: None, previous, current: None }));
    let outer = ui.menu_motion.replace(Arc::clone(&rows));
    let result = content(ui);
    ui.menu_motion = outer;
    let current = rows.lock().current;
    ui.data_mut(|d| {
        if let Some(motion) = current {
            d.insert_temp(key, LastRow { pass, motion });
        } else {
            d.remove::<LastRow>(key);
        }
    });
    result
}

impl Rows {
    pub(crate) fn paint(&mut self, ui: &Ui, response: &Response, frame: &mut Frame, selectable: bool, indicator: bool) {
        if self.layer != ui.layer_id() || ui.is_grid() || !ui.layout().is_vertical() || (self.selectable_only && !selectable) {
            return;
        }
        let row = self.next;
        self.next += if response.enabled() { 1 } else { 4 };
        if !response.enabled() || !ui.is_rect_visible(response.rect) {
            return;
        }
        let slot = *self.slot.get_or_insert_with(|| ui.painter().add(Shape::Noop));
        if !response.hovered() || response.is_pointer_button_down_on() || response.clicked() {
            return;
        }
        let (now, snap) = ui.input(|i| (i.time, i.pointer.any_pressed() || i.pointer.any_released() || i.smooth_scroll_delta.y != 0.0));
        let seconds = if snap { 0.0 } else { ui.style().animation_time };
        // Use row pitch for the trajectory. Preserve the actual width, margins
        // and stroke of the target, even when two labels have different lengths.
        let rect = response.rect;
        let pitch = rect.height() + ui.spacing().item_spacing.y;
        let target = Rect::from_min_size(rect.min, crate::vec2(1., pitch));
        let motion = MenuHighlight::retarget(self.previous, row, target, now, seconds);
        self.current = Some(motion);
        let dy = motion.sample(now).0 - target.top();
        let mut bg = *frame;
        if indicator {
            bg.fill = ui.visuals().widgets.hovered.weak_bg_fill;
            bg.corner_radius = ui.visuals().widgets.hovered.corner_radius;
        } else {
            frame.fill = Color32::TRANSPARENT;
            frame.stroke.color = Color32::TRANSPARENT;
        }
        let content = rect.translate(crate::vec2(0., dy)) - bg.total_margin();
        ui.painter().set(slot, bg.paint(content));
        if dy.abs() > 0.01 {
            ui.request_repaint();
            if ui.viewport_id() != ViewportId::ROOT {
                ui.request_repaint_of(ViewportId::ROOT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(n: usize) -> Rect {
        Rect::from_min_size(crate::pos2(5., 27. * n as f32), crate::vec2(225., 27.))
    }
    #[test]
    fn adjacent_rows_animate_by_time_and_reverse_from_current_position() {
        let initial = MenuHighlight::retarget(None, 2, row(2), 0., 0.2);
        let down = MenuHighlight::retarget(Some(initial), 3, row(3), 0., 0.2);
        for hz in [60., 120., 144.] {
            let mut y = down.sample(0.).0;
            for i in 1..=(hz * down.duration).ceil() as usize {
                let now = i as f64 / hz;
                let next = MenuHighlight::retarget(Some(down), 3, row(3), now, 0.2).sample(now).0;
                assert!(next > y && next <= 81.);
                y = next;
            }
            assert_eq!(y, 81.);
        }
        let reverse = MenuHighlight::retarget(Some(down), 2, row(2), 0.035, 0.2);
        assert_eq!(reverse.sample(0.035).0, down.sample(0.035).0);
        assert!(reverse.sample(0.045).0 < reverse.sample(0.035).0);
        assert_eq!(reverse.sample(0.14).0, 54.);
    }

    #[test]
    fn single_glide_accelerates_then_coasts_to_rest() {
        let first = MenuHighlight::retarget(None, 1, row(1), 0., 0.2);
        let glide = MenuHighlight::retarget(Some(first), 2, row(2), 0., 0.2);
        let speed = |ms: f64| glide.sample(ms / 1000.).1;
        assert_eq!(speed(0.), 0.);
        assert!(speed(10.) < speed(30.) && speed(30.) > speed(50.));
        assert!(speed(50.) > speed(70.) && speed(70.) > speed(85.));
        assert_eq!(speed(91.), 0.);
    }

    #[test]
    fn fast_sweep_carries_velocity_and_bounds_lag() {
        let first = MenuHighlight::retarget(None, 1, row(1), 0., 0.2);
        let glide = MenuHighlight::retarget(Some(first), 2, row(2), 0., 0.2);
        let next = MenuHighlight::retarget(Some(glide), 3, row(3), 0.015, 0.2);
        let (y, speed) = next.sample(0.015);
        assert!(81. - y < 13.);
        assert!((speed - glide.sample(0.015).1).abs() < 0.01);
        assert_eq!(next.sample(0.056), (81., 0.));
        let skip = MenuHighlight::retarget(Some(next), 6, row(6), 0.026, 0.2);
        let reverse = MenuHighlight::retarget(Some(skip), 5, row(5), 0.035, 0.2);
        assert_eq!(reverse.sample(0.035), (skip.sample(0.035).0, 0.));
        for ms in 35..80 {
            let (y, speed) = reverse.sample(ms as f64 / 1000.);
            assert!(y >= 135. && speed <= 0.);
        }
        assert_eq!(reverse.sample(0.08), (135., 0.));
    }

    #[test]
    fn ordinary_sweep_preserves_position_and_speed_at_row_changes() {
        let first = MenuHighlight::retarget(None, 1, row(1), 0., 0.2);
        let glide = MenuHighlight::retarget(Some(first), 2, row(2), 0., 0.2);
        assert_eq!(glide.sample(0.), (27., 0.));
        for ms in [50, 60, 70, 80] {
            let now = ms as f64 / 1000.;
            let next = MenuHighlight::retarget(Some(glide), 3, row(3), now, 0.2);
            let (y, speed) = glide.sample(now);
            let (y2, speed2) = next.sample(now);
            assert!((y2 - y).abs() < 0.001 && (speed2 - speed).abs() < 0.01);
        }
    }

    #[test]
    fn jumps_reflow_and_disabled_animation_are_immediate() {
        let first = MenuHighlight::retarget(None, 2, row(2), 0., 0.2);
        let moving = MenuHighlight::retarget(Some(first), 3, row(3), 0., 0.2);
        for (index, rect, duration) in [(7, row(7), 0.2), (4, row(5), 0.2), (3, row(2), 0.2), (3, row(3), 0.0), (4, row(4), f32::NAN)] {
            let direct = MenuHighlight::retarget(Some(moving), index, rect, 0.04, duration);
            assert_eq!(direct.sample(0.04).0, rect.top());
        }
    }
}
