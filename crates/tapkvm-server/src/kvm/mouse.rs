//! Mouse reports: absolute, and relative with homing for hosts that only take a plain mouse.
//!
//! Part of remote keyboard/mouse (`kvm/mod.rs` has the controller and settings; D44).

use super::*;

// --------------------------------------------------------------------- mouse

/// Left, right, middle, back and forward. [`Shape::fit`] takes out what a device does not have.
pub const ALL_BUTTONS: u8 = 0x1F;

/// Absolute report: buttons, X (u16 LE), Y (u16 LE), wheel.
pub fn abs_report(x: f32, y: f32, buttons: u8, wheel: i8) -> [u8; 6] {
    let s = |v: f32| ((v.clamp(0.0, 1.0) * ABS_MAX as f32).round() as u16).to_le_bytes();
    let (xb, yb) = (s(x), s(y));
    [buttons & ALL_BUTTONS, xb[0], xb[1], yb[0], yb[1], wheel as u8]
}

/// Relative report: buttons, dx, dy, wheel.
pub fn rel_report(buttons: u8, dx: i8, dy: i8, wheel: i8) -> [u8; 4] {
    [buttons & ALL_BUTTONS, dx as u8, dy as u8, wheel as u8]
}

/// Pointer tracking for relative mode. Positions are in screen pixels of the
/// HDMI picture. Small steps keep the host's pointer acceleration out of the
/// way; `scale` corrects hosts that move more/less than one pixel per count.
#[derive(Debug, Clone)]
pub struct RelMouse {
    pos: Option<(f64, f64)>,
    pub step: i8,
    pub scale: f64,
}

impl RelMouse {
    pub fn new(step: i8, scale: f64) -> Self {
        Self { pos: None, step: step.clamp(1, 127), scale: if scale > 0.05 { scale } else { 1.0 } }
    }

    pub fn rehome(&mut self) {
        self.pos = None;
    }

    /// Moves (dx, dy) to bring the pointer to `target` (pixels) on a `screen`
    /// of the given size. The first call parks the pointer top-left.
    pub fn moves_to(&mut self, target: (f64, f64), screen: (f64, f64)) -> Vec<(i8, i8)> {
        let mut out = vec![];
        let step = self.step as f64;
        let (cx, cy) = match self.pos {
            Some(p) => p,
            None => {
                // Overshoot into the corner: the host clamps at its edge.
                let n = ((screen.0.max(screen.1) * 1.5) / (127.0 * self.scale)).ceil() as usize + 2;
                out.extend(std::iter::repeat_n((-127i8, -127i8), n));
                (0.0, 0.0)
            }
        };
        let mut dx = ((target.0 - cx) / self.scale).round();
        let mut dy = ((target.1 - cy) / self.scale).round();
        let (mut nx, mut ny) = (cx, cy);
        while dx != 0.0 || dy != 0.0 {
            let sx = dx.clamp(-step, step);
            let sy = dy.clamp(-step, step);
            out.push((sx as i8, sy as i8));
            dx -= sx;
            dy -= sy;
            nx += sx * self.scale;
            ny += sy * self.scale;
        }
        self.pos = Some((nx.clamp(0.0, screen.0), ny.clamp(0.0, screen.1)));
        out
    }
}
