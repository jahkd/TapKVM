//! The notice that the box restarts after system updates (`restart_notice`, D197), as the
//! desktop client and the Android app show it (D198).

use std::time::{Duration, Instant};

/// A person who postponed can do it again after this time, when the box gave no answer.
const NO_ANSWER: Duration = Duration::from_secs(5);
/// The most of the reason to keep: the card stays small.
const REASON: usize = 160;

/// Shown for a moment when the box postponed the restart or called it off.
pub const CALLED_OFF: &str = "The box does not restart now.";

/// The countdown that a card shows.
#[derive(Clone, Debug)]
pub struct Restart {
    at: Instant,
    reason: String,
    can_postpone: bool,
    asked: Option<Instant>,
}

/// The state of the button *Postpone*.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Postpone {
    /// No button: this account may not postpone, or it is too late.
    No,
    Offer,
    /// The box was asked and has not answered yet.
    Asked,
}

impl Restart {
    /// What a `restart_notice` says at `now`. Without `seconds` there is no restart.
    pub fn told(seconds: Option<u32>, reason: &str, can_postpone: bool, now: Instant) -> Option<Self> {
        // Not every system can add 136 years to its clock.
        let at = now + Duration::from_secs(seconds?.min(24 * 3600).into());
        let mut line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((end, _)) = line.char_indices().nth(REASON) {
            line.truncate(end);
            line.push('…');
        }
        Some(Self { at, reason: line, can_postpone, asked: None })
    }

    /// The countdown: "The box restarts in 4:59."
    pub fn words(&self, now: Instant) -> String {
        match self.at.saturating_duration_since(now).as_millis().div_ceil(1000) {
            0 => "The box restarts now.".into(),
            s => format!("The box restarts in {}:{:02}.", s / 60, s % 60),
        }
    }

    /// Why, in the words of the box. It can be empty.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn postpone(&self, now: Instant) -> Postpone {
        if !self.can_postpone || now >= self.at {
            Postpone::No
        } else if self.asked.is_some_and(|t| now.saturating_duration_since(t) < NO_ANSWER) {
            Postpone::Asked
        } else {
            Postpone::Offer
        }
    }

    /// The person selected *Postpone*. `true`: send `postpone_restart` now.
    pub fn ask(&mut self, now: Instant) -> bool {
        let send = self.postpone(now) == Postpone::Offer;
        if send {
            self.asked = Some(now);
        }
        send
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u32, can_postpone: bool) -> (Restart, Instant) {
        let now = Instant::now();
        (Restart::told(Some(seconds), "System updates are installed.", can_postpone, now).expect("a countdown"), now)
    }

    #[test]
    fn the_card_counts_down() {
        let (r, t) = at(300, true);
        for (after, want) in [
            (0, "The box restarts in 5:00."),
            (1, "The box restarts in 4:59."),
            (291, "The box restarts in 0:09."),
            (300, "The box restarts now."),
            (900, "The box restarts now."),
        ] {
            assert_eq!(r.words(t + Duration::from_secs(after)), want);
        }
        assert_eq!(r.words(t + Duration::from_millis(299_500)), "The box restarts in 0:01.", "the last second counts until its end");
        assert_eq!(at(3725, true).0.words(at(3725, true).1), "The box restarts in 62:05.");
    }

    #[test]
    fn no_seconds_means_no_restart() {
        assert!(Restart::told(None, "", true, Instant::now()).is_none());
    }

    #[test]
    fn a_number_that_is_too_large_does_no_harm() {
        assert!(at(u32::MAX, true).0.words(Instant::now()).starts_with("The box restarts in "));
    }

    #[test]
    fn postpone_is_offered_only_with_the_right_and_in_time() {
        let (mut r, t) = at(60, false);
        assert_eq!(r.postpone(t), Postpone::No);
        assert!(!r.ask(t), "nothing is sent without the right");
        let (mut r, t) = at(60, true);
        assert_eq!(r.postpone(t), Postpone::Offer);
        assert!(r.ask(t));
        assert_eq!(r.postpone(t), Postpone::Asked);
        assert!(!r.ask(t), "asked once");
        let later = t + Duration::from_secs(6);
        assert_eq!(r.postpone(later), Postpone::Offer, "no answer: the person can try again");
        assert!(r.ask(later));
        assert_eq!(r.postpone(t + Duration::from_secs(60)), Postpone::No, "too late");
        assert!(!r.ask(t + Duration::from_secs(60)));
    }

    #[test]
    fn the_reason_is_one_short_line() {
        let now = Instant::now();
        let r = |s: &str| Restart::told(Some(9), s, true, now).unwrap().reason().to_string();
        assert_eq!(r(" a new\nkernel\t is there "), "a new kernel is there");
        assert_eq!(r(""), "");
        let long = r(&"é".repeat(5000));
        assert!(long.chars().count() <= REASON + 1 && long.ends_with('…'), "{long}");
    }
}
