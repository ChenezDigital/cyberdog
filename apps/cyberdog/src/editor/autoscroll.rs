//! Middle-button scrolling, as on Windows. A middle click leaves a mark; the view then scrolls
//! towards the pointer in any direction, faster the further it is from the mark. Another click
//! (any button), Escape, or letting go after holding the middle button down ends it.
//!
//! It feeds egui's scroll input, so whichever scroll areas are under the pointer move: a table
//! scrolls down and across at once.

use egui::{CursorIcon, Pos2, Rect, Stroke, Ui, Vec2, pos2, vec2};

/// Around the mark, the pointer scrolls nothing.
const DEAD_ZONE: f32 = 10.0;
/// Points a second, for each point the pointer is past the dead zone.
const SPEED: f32 = 8.0;
/// Held longer than this, or moved further, the middle button scrolls until it is let go.
const HOLD: f64 = 0.35;
const DRAG: f32 = 6.0;

/// The mark while scrolling: where it is, and when and whether the button went down there.
#[derive(Clone, Copy, Debug, Default)]
pub struct Autoscroll {
    mark: Option<Pos2>,
    pressed_at: f64,
    /// The button is still down from the press that started it.
    holding: bool,
}

impl Autoscroll {
    pub fn active(&self) -> bool {
        self.mark.is_some()
    }

    /// Start, steer or stop, for `area`. Call before the scroll areas it moves are drawn.
    pub fn update(&mut self, ui: &Ui, area: Rect) {
        let (pointer, pressed, released, any_other, escape, time, dt) = ui.input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.button_released(egui::PointerButton::Middle),
                i.pointer.button_pressed(egui::PointerButton::Primary) || i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.key_pressed(egui::Key::Escape),
                i.time,
                i.stable_dt.min(0.1),
            )
        });
        let Some(mark) = self.mark else {
            if pressed && pointer.is_some_and(|p| area.contains(p) && ui.rect_contains_pointer(area)) {
                *self = Self { mark: pointer, pressed_at: time, holding: true };
                ui.ctx().request_repaint();
            }
            return;
        };
        let pointer = pointer.unwrap_or(mark);
        let held_long = time - self.pressed_at > HOLD || (pointer - mark).length() > DRAG;
        let stop = (pressed && !self.holding) || any_other || escape || (released && self.holding && held_long);
        if released {
            self.holding = false;
        }
        if stop {
            *self = Self::default();
            return;
        }
        let offset = pointer - mark;
        let past = |d: f32| d.signum() * (d.abs() - DEAD_ZONE).max(0.0);
        let speed = vec2(past(offset.x), past(offset.y)) * SPEED;
        // A positive scroll delta moves the content down and right: the view goes the other way.
        let delta = -speed * dt;
        if delta != Vec2::ZERO {
            ui.ctx().input_mut(|i| i.smooth_scroll_delta += delta);
        }
        ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
        ui.ctx().request_repaint();
        paint_mark(ui, mark);
    }
}

/// A ring with an arrow out of each side, where the middle button went down.
fn paint_mark(ui: &Ui, at: Pos2) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("autoscroll-mark")));
    let ink = ui.visuals().strong_text_color();
    painter.circle(at, 13.0, ui.visuals().window_fill.gamma_multiply(0.85), Stroke::new(1.0, ink));
    painter.circle_filled(at, 2.0, ink);
    for (dx, dy) in [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)] {
        let tip = pos2(at.x + dx * 10.0, at.y + dy * 10.0);
        let base = pos2(at.x + dx * 6.0, at.y + dy * 6.0);
        let side = vec2(dy, dx) * 3.0;
        painter.add(egui::Shape::convex_polygon(vec![tip, base + side, base - side], ink, Stroke::NONE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    /// One frame at `time` with `events`; the scroll the frame was fed.
    fn frame(ctx: &egui::Context, scroll: &mut Autoscroll, time: f64, events: Vec<Event>) -> Vec2 {
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), time: Some(time), events, ..Default::default() };
        let mut fed = Vec2::ZERO;
        let mut output = ctx.run_ui(input, |ui| {
            scroll.update(ui, ui.max_rect());
            fed = ui.input(|i| i.smooth_scroll_delta);
        });
        output.textures_delta.clear();
        fed
    }

    fn button(at: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn a_middle_click_scrolls_towards_the_pointer_until_the_next_click() {
        let ctx = egui::Context::default();
        let mut scroll = Autoscroll::default();
        let mark = pos2(400.0, 300.0);
        let click = |b| vec![Event::PointerMoved(mark), button(mark, b, true), button(mark, b, false)];
        frame(&ctx, &mut scroll, 0.0, click(PointerButton::Middle));
        assert!(scroll.active());
        // Below and to the right of the mark: the view goes down and right (the content up and left).
        let fed = frame(&ctx, &mut scroll, 0.1, vec![Event::PointerMoved(pos2(500.0, 500.0))]);
        let fed2 = frame(&ctx, &mut scroll, 0.2, vec![]);
        assert!(fed.x < 0.0 && fed.y < 0.0 || fed2.x < 0.0 && fed2.y < 0.0, "{fed:?} {fed2:?}");
        // Within the dead zone nothing moves.
        frame(&ctx, &mut scroll, 0.3, vec![Event::PointerMoved(mark + vec2(4.0, -4.0))]);
        assert_eq!(frame(&ctx, &mut scroll, 0.4, vec![]), Vec2::ZERO);
        frame(&ctx, &mut scroll, 0.5, click(PointerButton::Primary));
        assert!(!scroll.active(), "a click ends it");
    }

    #[test]
    fn holding_the_middle_button_scrolls_until_it_is_let_go() {
        let ctx = egui::Context::default();
        let mut scroll = Autoscroll::default();
        let mark = pos2(400.0, 300.0);
        frame(&ctx, &mut scroll, 0.0, vec![Event::PointerMoved(mark), button(mark, PointerButton::Middle, true)]);
        let away = pos2(400.0, 400.0);
        frame(&ctx, &mut scroll, 0.5, vec![Event::PointerMoved(away)]);
        assert!(scroll.active());
        frame(&ctx, &mut scroll, 0.6, vec![button(away, PointerButton::Middle, false)]);
        assert!(!scroll.active(), "let go after a drag");
    }
}
