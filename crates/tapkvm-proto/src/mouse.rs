//! The unit of a direct mouse movement ([`crate::Control::KvmMove`]). It is here, so that the
//! tests of the server and of the apps use the same calculation.

/// Makes pixels of the main stream from pixels of the picture that a viewer sees. Only the
/// server does this: it knows which stream each viewer gets.
#[derive(Debug, Default)]
pub struct MainPixels {
    /// Parts of a pixel that are still to move.
    rest: (f64, f64),
}

impl MainPixels {
    /// The light stream is smaller than the main one, so one of its pixels is more than one there.
    pub fn of(&mut self, main: (f64, f64), seen: Option<(u32, u32)>, dx: i16, dy: i16) -> (i16, i16) {
        let Some((w, h)) = seen.filter(|(w, h)| (f64::from(*w), f64::from(*h)) != main && *w > 0 && *h > 0) else {
            self.rest = (0.0, 0.0);
            return (dx, dy);
        };
        let x = f64::from(dx) * main.0 / f64::from(w) + self.rest.0;
        let y = f64::from(dy) * main.1 / f64::from(h) + self.rest.1;
        self.rest = (x - x.round(), y - y.round());
        (x.round() as i16, y.round() as i16)
    }
}
