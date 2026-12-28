//! How busy a decoder is, and what it can play while another program needs the computer.

use super::{Claim, MOST_FPS, Size, longer};
use std::time::{Duration, Instant};

/// How long one measurement takes.
const WINDOW: Duration = Duration::from_secs(3);
/// A decoder with a lower claim must have low load for this long before the full claim comes
/// back. The time doubles each time that the decoder is too slow again.
const FIRST_REST: Duration = Duration::from_secs(30);
const MOST_REST: Duration = Duration::from_secs(16 * 60);
/// Low load for this long with the full claim: the next rest is short again.
const LONG_CALM: Duration = Duration::from_secs(10 * 60);

/// The load of the decoder in use.
pub(super) struct Load {
    pub(super) since: Instant,
    pub(super) busy: Duration,
    pictures: u32,
    /// The decoder did not keep up: what it can play now.
    pub(super) limit: Option<Claim>,
    /// Software was too slow for the stream, so a slower graphics chip has its place.
    pub(super) software_busy: bool,
    calm: Duration,
    rest: Duration,
}

impl Load {
    pub(super) fn new() -> Self {
        Self {
            since: Instant::now(),
            busy: Duration::ZERO,
            pictures: 0,
            limit: None,
            software_busy: false,
            calm: Duration::ZERO,
            rest: Duration::ZERO,
        }
    }

    /// Another decoder: the measurement starts again.
    pub(super) fn restart(&mut self) {
        self.start_window();
        (self.limit, self.calm) = (None, Duration::ZERO);
    }

    /// A new connection: what was slow before counts no more.
    pub(super) fn forgive(&mut self) {
        self.restart();
        self.software_busy = false;
    }

    fn start_window(&mut self) {
        (self.since, self.busy, self.pictures) = (Instant::now(), Duration::ZERO, 0);
    }

    /// One picture that took from `start` until now.
    pub(super) fn picture(&mut self, size: Size, start: Instant, claim: Claim) {
        self.busy += start.elapsed();
        self.pictures += 1;
        let (time, busy, pictures) = (self.since.elapsed(), self.busy, self.pictures);
        if time >= WINDOW {
            self.start_window();
            self.window(time, busy, pictures, size, claim);
        }
    }

    /// A decoder that is busy nearly all the time can not play this stream without a delay.
    pub(super) fn window(&mut self, time: Duration, busy: Duration, pictures: u32, size: Size, claim: Claim) {
        // A gap in the stream says nothing about the decoder.
        if time >= WINDOW * 2 {
            return;
        }
        if let Some(c) = overload(time, busy, pictures, size) {
            self.calm = Duration::ZERO;
            if c.pixel_rate() < self.limit.unwrap_or(claim).pixel_rate() {
                if self.limit.is_none() {
                    self.rest = longer(self.rest, FIRST_REST, MOST_REST);
                }
                self.limit = Some(c);
            }
        } else if busy > time * 3 / 4 {
            self.calm = Duration::ZERO;
        } else {
            self.calm += time;
            if self.limit.is_some() || self.software_busy {
                if self.calm >= self.rest.max(FIRST_REST) {
                    (self.limit, self.software_busy, self.calm) = (None, false, Duration::ZERO);
                }
            } else if self.calm >= LONG_CALM {
                self.rest = Duration::ZERO;
            }
        }
    }
}

/// The new claim, if the decoder worked for more than 90 % of the time.
pub(super) fn overload(time: Duration, busy: Duration, pictures: u32, (w, h): Size) -> Option<Claim> {
    let fps = pictures as f32 / busy.as_secs_f32().max(0.001) / 1.25;
    (busy.as_secs_f32() > 0.9 * time.as_secs_f32()).then_some(Claim {
        width: w as u32,
        height: h as u32,
        fps: fps.clamp(1.0, MOST_FPS) as u32,
    })
}
