//! When an app on the tunnel looks for the private network again (D159).
//!
//! On the tunnel, the private network is tried quietly in the background: soon at
//! first (the phone may just have joined Wi-Fi), then less often, never more than
//! once every [`MAX`]. Two answers in a row (the pinned certificate, not just an
//! open port) move the app back; one failed try in between starts the count again.
//! Pure: the caller brings the clock.

use std::time::{Duration, Instant};

/// The first tries after moving to the tunnel, then every MAX.
pub const STEPS: [Duration; 4] = [Duration::from_secs(3), Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(20)];
pub const MAX: Duration = Duration::from_secs(30);
/// Answers in a row that move the app back to the private network.
pub const NEEDED: u8 = 2;
/// Between the answers that confirm it.
pub const CONFIRM: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct Schedule {
    next: Instant,
    step: usize,
    streak: u8,
}

impl Schedule {
    /// Just moved to the tunnel.
    pub fn new(now: Instant) -> Self {
        Self { next: now + STEPS[0], step: 0, streak: 0 }
    }

    /// When the private network should be tried next.
    pub fn next(&self) -> Instant {
        self.next
    }

    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// A try's result; true when the app should move back now.
    pub fn result(&mut self, answered: bool, now: Instant) -> bool {
        if answered {
            self.streak += 1;
            if self.streak >= NEEDED {
                return true;
            }
            self.next = now + CONFIRM;
            return false;
        }
        self.streak = 0;
        self.step += 1;
        self.next = now + STEPS.get(self.step).copied().unwrap_or(MAX);
        false
    }

    /// Something suggests the network changed (the tunnel's connection dropped):
    /// look again soon.
    pub fn nudge(&mut self, now: Instant) {
        self.step = 0;
        self.next = self.next.min(now + STEPS[0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tries get rarer up to MAX; two answers in a row move back, a failure between them resets the count.
    #[test]
    fn tries_back_off_and_two_answers_move_back() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        assert!(!s.due(t0) && s.due(t0 + Duration::from_secs(3)));
        let mut now;
        let mut gaps = Vec::new();
        for _ in 0..7 {
            now = s.next();
            assert!(!s.result(false, now));
            gaps.push((s.next() - now).as_secs());
        }
        assert_eq!(gaps, [5, 10, 20, 30, 30, 30, 30]);
        now = s.next();
        assert!(!s.result(true, now), "one answer is not enough");
        assert_eq!(s.next() - now, CONFIRM);
        now = s.next();
        assert!(!s.result(false, now), "a failure between answers starts again");
        now = s.next();
        assert!(!s.result(true, now));
        assert!(s.result(true, s.next()), "two in a row: move back");
    }

    /// A dropped tunnel connection looks again soon, never later than planned.
    #[test]
    fn a_nudge_looks_again_soon() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        for _ in 0..6 {
            let n = s.next();
            s.result(false, n);
        }
        let now = s.next() - Duration::from_secs(25);
        s.nudge(now);
        assert_eq!(s.next(), now + STEPS[0]);
        let before = s.next();
        s.nudge(now);
        assert_eq!(s.next(), before, "not pushed later");
    }
}
