//! The queue between the stream and the video decoder, for both apps.
//!
//! The box sends all pictures since its last keyframe at once to a viewer that starts:
//! one second of them, so 60 at 60 a second. The queue takes these. After the start, only a few
//! pictures may wait: a decoder that is too slow must not show an old picture.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvError, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::time::Duration;

/// The first pictures of a stream: all of them go into the queue. They are the pictures since the
/// last keyframe and one second more, in which the decoder catches up.
pub const START: usize = 120;
/// After the start: no picture more goes into the queue while this many wait.
pub const BEHIND: usize = 30;

pub struct Sender<T> {
    tx: SyncSender<T>,
    waiting: Arc<AtomicUsize>,
    /// How many pictures of the start can still come.
    starting: usize,
    start: usize,
    behind: usize,
}

pub struct Receiver<T> {
    rx: mpsc::Receiver<T>,
    waiting: Arc<AtomicUsize>,
}

/// A queue for a new stream, with the limits [`START`] and [`BEHIND`].
pub fn queue<T>() -> (Sender<T>, Receiver<T>) {
    with_limits(START, BEHIND)
}

/// A queue with other limits (for tests).
pub fn with_limits<T>(start: usize, behind: usize) -> (Sender<T>, Receiver<T>) {
    // The start can come while the queue still has pictures of the stream before it.
    let (tx, rx) = mpsc::sync_channel(start + behind);
    let waiting = Arc::new(AtomicUsize::new(0));
    (Sender { tx, waiting: waiting.clone(), starting: start, start, behind }, Receiver { rx, waiting })
}

impl<T> Sender<T> {
    /// The next picture is the first one of a stream: after a connection, or after a break in
    /// the stream.
    pub fn start(&mut self) {
        self.starting = self.start;
    }

    /// Put a picture into the queue. When it is full, only a keyframe helps the decoder.
    pub fn try_send(&mut self, picture: T) -> Result<(), TrySendError<T>> {
        let starts = self.starting > 0;
        self.starting = self.starting.saturating_sub(1);
        if !starts && self.waiting.load(Ordering::Acquire) >= self.behind {
            // Without a receiver nothing leaves the queue any more.
            let gone = Arc::strong_count(&self.waiting) == 1;
            return Err(if gone { TrySendError::Disconnected(picture) } else { TrySendError::Full(picture) });
        }
        // Before it is in the queue: the receiver counts down only what was counted.
        self.waiting.fetch_add(1, Ordering::AcqRel);
        self.tx.try_send(picture).inspect_err(|_| {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
        })
    }
}

impl<T> Receiver<T> {
    fn took(&self, picture: T) -> T {
        self.waiting.fetch_sub(1, Ordering::AcqRel);
        picture
    }

    pub fn recv(&self) -> Result<T, RecvError> {
        self.rx.recv().map(|p| self.took(p))
    }

    pub fn try_recv(&self) -> Result<T, TryRecvError> {
        self.rx.try_recv().map(|p| self.took(p))
    }

    pub fn recv_timeout(&self, wait: Duration) -> Result<T, RecvTimeoutError> {
        self.rx.recv_timeout(wait).map(|p| self.took(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(r: Result<(), TrySendError<u32>>) -> bool {
        matches!(r, Err(TrySendError::Full(_)))
    }

    /// One second at 60 pictures a second comes at once, and one second more while the decoder
    /// catches up.
    #[test]
    fn the_start_goes_into_the_queue_and_then_few_may_wait() {
        let (mut tx, rx) = queue();
        for i in 0..START as u32 {
            assert!(tx.try_send(i).is_ok(), "picture {i}");
        }
        assert!(full(tx.try_send(0)), "the start is over, and too many wait");
        for i in 0..=(START - BEHIND) as u32 {
            assert!(full(tx.try_send(0)), "{i} taken");
            assert_eq!(rx.try_recv(), Ok(i), "in order");
        }
        assert!(tx.try_send(1000).is_ok(), "one less than the limit waits");
        assert!(full(tx.try_send(0)), "the limit waits");
    }

    /// A slow decoder does not show older and older pictures: as many wait as in 1.5.1.
    #[test]
    fn a_slow_decoder_stays_near_the_present() {
        let (mut tx, rx) = queue();
        let mut newest_shown = 0;
        // It takes two of three pictures.
        for i in 0..3000u32 {
            let _ = tx.try_send(i);
            if i % 3 != 0 {
                newest_shown = rx.try_recv().unwrap_or(newest_shown);
            }
        }
        // 30 pictures wait, and it takes two of three: the oldest came 45 pictures ago.
        assert!(3000 - newest_shown <= 50, "{newest_shown}");
    }

    #[test]
    fn a_new_start_takes_a_whole_start_again_and_the_memory_has_a_limit() {
        let (mut tx, _rx) = with_limits(4, 2);
        let put = |tx: &mut Sender<u32>| (0..20).filter(|_| tx.try_send(0).is_ok()).count();
        assert_eq!(put(&mut tx), 4);
        tx.start();
        assert_eq!(put(&mut tx), 2, "6 in the queue is the end");
        tx.start();
        assert_eq!(put(&mut tx), 0);
    }

    /// A picture that the full channel refuses does not count as one that waits.
    #[test]
    fn a_refused_picture_does_not_wait() {
        let (mut tx, rx) = with_limits(4, 2);
        for _ in 0..3 {
            tx.start();
            for i in 0..20 {
                let _ = tx.try_send(i);
            }
        }
        for _ in 0..2 {
            while rx.try_recv().is_ok() {}
            assert!(tx.try_send(1).is_ok(), "an empty queue takes a picture");
            for i in 0..20 {
                let _ = tx.try_send(i);
            }
        }
    }

    #[test]
    fn both_ends_see_that_the_other_one_is_gone() {
        let (mut tx, rx) = with_limits(0, 1);
        assert!(tx.try_send(1).is_ok());
        drop(rx);
        assert!(matches!(tx.try_send(2), Err(TrySendError::Disconnected(2))), "also with a full queue");
        let (mut tx, rx) = with_limits(1, 1);
        assert!(tx.try_send(1).is_ok());
        drop(tx);
        assert_eq!((rx.recv(), rx.recv()), (Ok(1), Err(RecvError)));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Err(RecvTimeoutError::Disconnected));
    }
}
