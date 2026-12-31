//! The fingers on a touchscreen as the mouse of the source (D239). The rules are those of the
//! phone apps (`TouchMouse.kt`, `TouchMouse.swift`):
//! * a tap clicks, a long press or a tap with two fingers is a right click, a tap with three
//!   fingers is a middle click;
//! * two fingers turn the wheel;
//! * one finger drags. With the relative mouse type it moves the pointer as on a touchpad, and
//!   drags after a long press or directly after a tap.
//!
//! A touchpad needs none of this: the system makes the right button and the wheel of it.

use eframe::egui::{Event, Pos2, Rect, TouchId, TouchPhase, Vec2};

/// A finger moves this far (points) before it is a movement.
const SLOP: f32 = 10.0;
/// Two fingers that move this far turn the wheel by one step.
const STEP: f32 = 24.0;
const LONG_PRESS: f64 = 0.5;
/// A touch this soon after a tap belongs to it.
const AGAIN: f64 = 0.3;

/// What the fingers do on the source. Places are on the screen.
#[derive(Debug, PartialEq)]
pub enum Act {
    Click(Pos2, u8),
    /// The left button is held there, or released there.
    Drag(Pos2, bool),
    /// Relative mouse type: this movement, with the left button held or not.
    By(Vec2, bool),
    /// + is up.
    Wheel(Pos2, i8),
}

#[derive(Default)]
pub struct Touch {
    down: Vec<(TouchId, Pos2)>,
    /// It started on the picture, not on a button of the window.
    ours: bool,
    start: Pos2,
    at: Pos2,
    last: usize,
    most: usize,
    moved: bool,
    long: bool,
    again: bool,
    held: bool,
    rest: f32,
    began: f64,
    tapped: Option<f64>,
}

impl Touch {
    /// A finger is on the screen.
    pub fn active(&self) -> bool {
        !self.down.is_empty()
    }

    /// Whether a long press can still come: the window must look again.
    pub fn waits(&self) -> bool {
        self.active() && self.ours && !self.moved && !self.long && self.most == 1
    }

    /// `on_picture`: a touch that starts now is for the source. `now`: seconds.
    pub fn frame(&mut self, events: &[Event], pic: Rect, on_picture: bool, relative: bool, now: f64) -> Vec<Act> {
        let mut out = vec![];
        for e in events {
            let Event::Touch { id, phase, pos, .. } = e else { continue };
            match phase {
                TouchPhase::Start => {
                    if self.down.is_empty() {
                        let again = self.tapped.is_some_and(|t| now - t < AGAIN);
                        *self = Self { ours: on_picture && pic.contains(*pos), again, began: now, ..Self::default() };
                    }
                    self.down.retain(|(i, _)| i != id);
                    self.down.push((*id, *pos));
                    self.fingers(&mut out, relative);
                }
                TouchPhase::Move => {
                    if let Some(f) = self.down.iter_mut().find(|(i, _)| i == id) {
                        f.1 = *pos;
                        self.fingers(&mut out, relative);
                    }
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    let before = self.down.len();
                    self.down.retain(|(i, _)| i != id);
                    if !self.down.is_empty() {
                        self.fingers(&mut out, relative);
                    } else if before > 0 {
                        self.end(&mut out, relative, *phase == TouchPhase::Cancel, now);
                    }
                }
            }
        }
        if self.waits() && now - self.began >= LONG_PRESS {
            self.long = true;
        }
        out
    }

    fn fingers(&mut self, out: &mut Vec<Act>, relative: bool) {
        let n = self.down.len();
        if !self.ours || n == 0 {
            return;
        }
        let c = (self.down.iter().fold(Vec2::ZERO, |s, (_, p)| s + p.to_vec2()) / n as f32).to_pos2();
        if n != self.last {
            // Another finger moves the middle of them, not the hand.
            if self.last == 0 {
                self.start = c;
            }
            if n > 1 {
                self.release(out, relative);
            }
            self.last = n;
            self.most = self.most.max(n);
            self.at = c;
            return;
        }
        if !self.moved {
            if (c - self.at).length() < SLOP {
                return;
            }
            self.moved = true;
        }
        if self.most > 1 {
            // The last finger of a scroll leaves the glass: no drag.
            if n > 1 {
                self.rest += c.y - self.at.y;
                let steps = (self.rest / STEP).trunc();
                self.rest -= steps * STEP;
                if steps != 0.0 {
                    out.push(Act::Wheel(self.start, steps as i8));
                }
            }
        } else if relative {
            self.held = self.long || self.again;
            out.push(Act::By(c - self.at, self.held));
        } else {
            if !self.held {
                out.push(Act::Drag(self.start, true));
            }
            self.held = true;
            out.push(Act::Drag(c, true));
        }
        self.at = c;
    }

    fn end(&mut self, out: &mut Vec<Act>, relative: bool, cancelled: bool, now: f64) {
        self.tapped = None;
        if self.held {
            return self.release(out, relative);
        }
        if cancelled || self.moved || !self.ours || self.most == 0 {
            return;
        }
        let button = match self.most {
            1 if !self.long => 1,
            1 | 2 => 2,
            _ => 4,
        };
        out.push(Act::Click(self.start, button));
        self.tapped = (button == 1).then_some(now);
    }

    fn release(&mut self, out: &mut Vec<Act>, relative: bool) {
        if std::mem::take(&mut self.held) {
            out.push(if relative { Act::By(Vec2::ZERO, false) } else { Act::Drag(self.at, false) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{TouchDeviceId, pos2, vec2};

    fn ev(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos: pos2(x, y), force: None }
    }

    fn run(t: &mut Touch, relative: bool, steps: &[(f64, Event)]) -> Vec<Act> {
        let pic = Rect::from_min_size(pos2(0.0, 40.0), vec2(1000.0, 500.0));
        steps.iter().flat_map(|(now, e)| t.frame(std::slice::from_ref(e), pic, true, relative, *now)).collect()
    }

    use TouchPhase::*;

    #[test]
    fn taps_are_the_three_buttons() {
        let mut t = Touch::default();
        let p = pos2(100.0, 100.0);
        assert_eq!(
            run(&mut t, false, &[(0.0, ev(1, Start, 100.0, 100.0)), (0.1, ev(1, Move, 103.0, 100.0)), (0.1, ev(1, End, 103.0, 100.0))]),
            [Act::Click(p, 1)]
        );
        let two = [
            (5.0, ev(1, Start, 100.0, 100.0)),
            (5.0, ev(2, Start, 200.0, 100.0)),
            (5.1, ev(1, End, 100.0, 100.0)),
            (5.1, ev(2, End, 200.0, 100.0)),
        ];
        assert_eq!(run(&mut t, false, &two), [Act::Click(p, 2)], "two fingers");
        run(&mut t, false, &[(9.0, ev(1, Start, 100.0, 100.0))]);
        assert!(t.waits());
        assert!(t.frame(&[], Rect::EVERYTHING, true, false, 9.6).is_empty() && !t.waits());
        assert_eq!(run(&mut t, false, &[(9.7, ev(1, End, 100.0, 100.0))]), [Act::Click(p, 2)], "a long press");
        let mut three: Vec<_> = (1..=3).map(|i| (12.0, ev(i, Start, 100.0, 100.0))).collect();
        three.extend((1..=3).map(|i| (12.1, ev(i, End, 100.0, 100.0))));
        assert_eq!(run(&mut t, false, &three), [Act::Click(p, 4)], "three fingers");
        assert_eq!(run(&mut t, false, &[(15.0, ev(1, Start, 100.0, 100.0)), (15.0, ev(1, Cancel, 100.0, 100.0))]), [], "taken away");
        assert!(!t.active());
    }

    #[test]
    fn one_finger_drags_and_two_turn_the_wheel() {
        let mut t = Touch::default();
        let v = run(&mut t, false, &[(0.0, ev(1, Start, 100.0, 100.0)), (0.1, ev(1, Move, 200.0, 100.0)), (0.2, ev(1, End, 200.0, 100.0))]);
        assert_eq!(v, [Act::Drag(pos2(100.0, 100.0), true), Act::Drag(pos2(200.0, 100.0), true), Act::Drag(pos2(200.0, 100.0), false)]);
        let v = run(
            &mut t,
            false,
            &[
                (1.0, ev(1, Start, 100.0, 100.0)),
                (1.0, ev(2, Start, 200.0, 100.0)),
                (1.1, ev(1, Move, 100.0, 148.0)),
                (1.1, ev(2, Move, 200.0, 148.0)),
                (1.2, ev(1, End, 100.0, 148.0)),
                (1.3, ev(2, Move, 300.0, 300.0)),
                (1.3, ev(2, End, 300.0, 300.0)),
            ],
        );
        assert_eq!(v, [Act::Wheel(pos2(100.0, 100.0), 1), Act::Wheel(pos2(100.0, 100.0), 1)], "and the last finger does not drag");
    }

    #[test]
    fn the_relative_type_is_a_touchpad() {
        let mut t = Touch::default();
        let slide = |at: f64| [(at, ev(1, Start, 100.0, 100.0)), (at, ev(1, Move, 150.0, 100.0)), (at + 0.1, ev(1, End, 150.0, 100.0))];
        assert_eq!(run(&mut t, true, &slide(0.0)), [Act::By(vec2(50.0, 0.0), false)], "it only moves");
        // A tap, and at once a touch that moves: a drag, as on the touchpad of a laptop.
        let tap = [(2.0, ev(1, Start, 100.0, 100.0)), (2.05, ev(1, End, 100.0, 100.0))];
        assert_eq!(run(&mut t, true, &tap), [Act::Click(pos2(100.0, 100.0), 1)]);
        assert_eq!(run(&mut t, true, &slide(2.2)), [Act::By(vec2(50.0, 0.0), true), Act::By(Vec2::ZERO, false)]);
        assert_eq!(run(&mut t, true, &slide(2.4)), [Act::By(vec2(50.0, 0.0), false)], "a drag is no tap");
    }

    #[test]
    fn a_touch_that_starts_outside_the_picture_is_not_for_the_source() {
        let mut t = Touch::default();
        let v = run(&mut t, false, &[(0.0, ev(1, Start, 100.0, 10.0)), (0.1, ev(1, Move, 100.0, 200.0)), (0.2, ev(1, End, 100.0, 200.0))]);
        assert!(v.is_empty(), "{v:?}");
        assert!(
            t.frame(&[ev(1, Start, 100.0, 100.0)], Rect::EVERYTHING, false, false, 1.0).is_empty() && t.active() && !t.waits(),
            "a menu is over it"
        );
    }
}
