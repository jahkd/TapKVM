//! The surface and its decoder between two threads, with a stand-in for both. A stand-in that
//! hangs waits for a message of the test, thus no test depends on the speed of the PC.

use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, channel};

type Phone = Surface<u32, Fake>;

/// How many decoders are open.
type Open = Arc<AtomicU32>;

struct Fake {
    open: Open,
    /// Its close waits for this.
    hangs: Option<Receiver<()>>,
}

impl Fake {
    fn new(open: &Open, hangs: Option<Receiver<()>>) -> Self {
        open.fetch_add(1, Ordering::SeqCst);
        Self { open: open.clone(), hangs }
    }
}

impl Codec for Fake {
    fn close(self) {
        if let Some(h) = &self.hangs {
            let _ = h.recv();
        }
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

const LONG: Duration = Duration::from_secs(20);
const SHORT: Duration = Duration::from_millis(30);

fn phone(open: Duration, close: Duration) -> Phone {
    let p = Phone::with_limits(Limits { open, close });
    p.set(Some(1));
    p
}

/// Run `f` in its own thread: a call that waits for ever is a failure, not a test that hangs.
fn soon<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{what} waits"))
}

/// What the main thread of the app asks: it never waits for the decoder.
fn the_app_goes_on(p: &Phone, when: &str) {
    let p = p.clone();
    soon(&format!("{when}: the app"), move || (p.asked(), p.place(), p.keep(true)));
}

/// Wait for something that another thread does.
fn until(what: &str, f: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::yield_now();
    }
}

/// What a call gave, and its decoder again.
type Ended = (Result<(), HwError>, Lease<u32, Fake>);

/// A call to the decoder that ends when the test says so.
fn in_a_call(lease: Lease<u32, Fake>) -> (Sender<()>, Receiver<Ended>) {
    let ((go, wait), (began, begun), (tx, rx)) = (channel::<()>(), channel(), channel());
    std::thread::spawn(move || {
        let r = lease.with(|_| {
            began.send(()).unwrap();
            let _ = wait.recv();
            Ok(())
        });
        let _ = tx.send((r, lease));
    });
    begun.recv_timeout(Duration::from_secs(5)).expect("the call began");
    (go, rx)
}

#[test]
fn the_app_does_not_wait_while_the_decoder_works() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    let o = open.clone();
    let lease = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    let (go, end) = in_a_call(lease);
    the_app_goes_on(&p, "in a call");
    drop(go);
    let (r, lease) = end.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(r, Ok(()));
    assert_eq!(lease.with(|_| Ok(7)), Ok(7), "the decoder is there for the next call");
    drop(lease);
    assert_eq!((open.load(Ordering::SeqCst), p.place()), (0, Place::Ready));
}

/// After `set` returns, nothing uses the old surface: not a decoder at rest, and not one in a call.
#[test]
fn a_surface_that_goes_waits_for_its_decoder() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    let o = open.clone();
    let lease = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    // The decoder asks again and again, as decoder.rs does while a picture waits.
    let busy = std::thread::spawn(move || {
        let call = |_: &mut Fake| {
            std::thread::sleep(Duration::from_millis(1));
            Ok(())
        };
        while lease.with(call).is_ok() {}
        lease.with(|_| Ok(()))
    });
    let q = p.clone();
    soon("a surface that goes", move || q.set(None));
    assert_eq!((open.load(Ordering::SeqCst), p.place()), (0, Place::None));
    assert_eq!(busy.join().unwrap(), Err(HwError::Gone), "its surface went: no failure of the decoder");
}

/// The surface goes during a call that never ends: the app goes on after the limit.
#[test]
fn a_call_that_hangs_does_not_stop_the_app() {
    let (p, open) = (phone(LONG, SHORT), Open::default());
    let o = open.clone();
    let lease = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    let (go, end) = in_a_call(lease);
    let q = p.clone();
    soon("a surface that goes", move || q.set(None));
    p.set(Some(2));
    let o = open.clone();
    let make = move |w: &u32| {
        assert_eq!(*w, 2);
        Ok(Fake::new(&o, None))
    };
    let next = p.open(make).unwrap();
    drop(go);
    let (r, old) = end.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(r, Err(HwError::Gone));
    drop(old);
    assert_eq!(open.load(Ordering::SeqCst), 1, "the old one is closed when it comes back, the new one is not");
    assert_eq!(next.with(|_| Ok(())), Ok(()));
}

#[test]
fn a_decoder_that_does_not_open_in_time_failed() {
    let (p, open) = (phone(SHORT, SHORT), Open::default());
    let ((go, wait), (began, begun)) = (channel::<()>(), channel());
    let (q, o) = (p.clone(), open.clone());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let make = move |_: &u32| {
            began.send(()).unwrap();
            let _ = wait.recv();
            Ok(Fake::new(&o, None))
        };
        let _ = tx.send(q.open(make).map(|_| ()));
    });
    begun.recv_timeout(Duration::from_secs(5)).unwrap();
    the_app_goes_on(&p, "while it opens");
    let r = rx.recv_timeout(Duration::from_secs(5)).expect("the decoder thread goes on");
    assert!(matches!(&r, Err(HwError::Failed(e)) if e.contains("does not open")), "{r:?}");
    // Software takes the surface now.
    p.keep(false);
    let drawn = AtomicBool::new(false);
    p.draw(|w| {
        drawn.store(*w == 1, Ordering::SeqCst);
        true
    });
    assert!(drawn.into_inner());
    // While that one hangs, no other is tried: each would leave one more thread behind.
    p.set(None);
    p.set(Some(2));
    let r = p.open(|_| panic!("not tried")).map(|_| ());
    assert!(matches!(&r, Err(HwError::Failed(e)) if e.contains("does not open")), "{r:?}");
    assert_eq!(p.place(), Place::Ready);
    // It opens after all: it is closed, and the next one can open.
    drop(go);
    until("the late decoder is closed", || p.0.late.load(Ordering::SeqCst) == 0);
    assert_eq!(open.load(Ordering::SeqCst), 0);
    let r = p.open(|_| Err("tried".into())).map(|_| ());
    assert_eq!(r, Err(HwError::Failed("tried".into())));
}

#[test]
fn a_surface_that_goes_while_the_decoder_opens() {
    let (p, open) = (phone(LONG, SHORT), Open::default());
    let ((go, wait), (began, begun), (tx, rx)) = (channel::<()>(), channel(), channel());
    let (q, o) = (p.clone(), open.clone());
    std::thread::spawn(move || {
        let make = move |_: &u32| {
            began.send(()).unwrap();
            let _ = wait.recv();
            Ok(Fake::new(&o, None))
        };
        let _ = tx.send(q.open(make).map(|_| ()));
    });
    begun.recv_timeout(Duration::from_secs(5)).unwrap();
    let q = p.clone();
    soon("a surface that goes", move || {
        q.set(None);
        q.set(Some(2));
    });
    drop(go);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Err(HwError::Gone), "never on another surface");
    assert_eq!((open.load(Ordering::SeqCst), p.place()), (0, Place::Ready));
}

#[test]
fn a_decoder_that_does_not_close_does_not_stop_the_app() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    let (go, hangs) = channel();
    let o = open.clone();
    let lease = p.open(move |_| Ok(Fake::new(&o, Some(hangs)))).unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        drop(lease);
        let _ = tx.send(());
    });
    the_app_goes_on(&p, "while it closes");
    p.draw(|_| panic!("not while the decoder has the surface"));
    drop(go);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(open.load(Ordering::SeqCst), 0);
    // And one that never closes has a limit.
    let p = phone(LONG, SHORT);
    let (_go, hangs) = channel();
    let o = open.clone();
    let _lease = p.open(move |_| Ok(Fake::new(&o, Some(hangs)))).unwrap();
    let q = p.clone();
    soon("a surface that goes", move || q.set(None));
    assert_eq!(p.place(), Place::None);
}

/// A stream that ends can still have its decoder on the surface: the new stream takes it.
#[test]
fn a_new_stream_takes_the_surface() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    let o = open.clone();
    let old = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    let (go, end) = in_a_call(old);
    let (q, o) = (p.clone(), open.clone());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(q.open(move |_| {
            assert_eq!(o.load(Ordering::SeqCst), 0, "the old one is closed first");
            Ok(Fake::new(&o, None))
        }));
    });
    drop(go);
    let new = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    let (_, old) = end.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(old.with(|_| Ok(())), Err(HwError::Gone));
    drop(old);
    assert_eq!(new.with(|_| Ok(())), Ok(()), "the end of the old one does not touch the new one");
    assert_eq!(open.load(Ordering::SeqCst), 1);
}

#[test]
fn a_decoder_that_fails_leaves_the_surface_to_software() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    assert_eq!(p.open(|_| Err("error -1010".into())).map(|_| ()), Err(HwError::Failed("error -1010".into())));
    let r = p.open(|_| panic!("in the library")).map(|_| ());
    assert!(matches!(r, Err(HwError::Failed(_))), "{r:?}");
    let o = open.clone();
    let lease = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    // The `ndk` crate panics when a decoder that failed has no buffer to give.
    let r = lease.with(|_| -> Result<(), HwError> { panic!("in the library") });
    assert!(matches!(r, Err(HwError::Failed(_))), "{r:?}");
    drop(lease);
    assert_eq!(open.load(Ordering::SeqCst), 0);
    p.draw(|_| true);
    assert_eq!((p.place(), p.asked()), (Place::Used, 0));
}

#[test]
fn a_surface_that_takes_no_picture_is_replaced() {
    let p = phone(LONG, LONG);
    p.keep(true);
    p.draw(|_| panic!("kept for the hardware"));
    p.keep(false);
    p.draw(|_| false);
    p.draw(|_| false);
    assert_eq!(p.asked(), 1, "once for each surface");
    p.set(Some(1));
    p.ask();
    assert_eq!(p.asked(), 1, "another size of the same surface is no new one");
    p.set(Some(2));
    p.ask();
    assert_eq!(p.asked(), 2);
    p.set(None);
    p.draw(|_| panic!("no surface"));
    assert_eq!(p.open(|_| panic!("no surface")).map(|_| ()), Err(HwError::Gone));
}

/// The new stream cannot use hardware, and the old one had its decoder on the surface: it is
/// closed all the same, or the surface shows nothing any more.
#[test]
fn software_gets_the_surface_from_a_stream_that_ended() {
    let (p, open) = (phone(LONG, LONG), Open::default());
    let o = open.clone();
    let _old = p.open(move |_| Ok(Fake::new(&o, None))).unwrap();
    p.0.late.store(1, Ordering::SeqCst);
    assert!(matches!(p.open(|_| panic!("not tried")), Err(HwError::Failed(_))));
    assert_eq!(open.load(Ordering::SeqCst), 0);
    let drawn = AtomicBool::new(false);
    p.draw(|_| {
        drawn.store(true, Ordering::SeqCst);
        true
    });
    assert!(drawn.into_inner());
}

#[test]
fn a_surface_with_a_call_that_hangs_is_replaced() {
    let (p, open) = (phone(SHORT, SHORT), Open::default());
    let o = open.clone();
    let (go, end) = in_a_call(p.open(move |_| Ok(Fake::new(&o, None))).unwrap());
    let q = p.clone();
    let r = soon("a new stream", move || q.open(|_| panic!("not tried")).map(|_| ()));
    assert!(matches!(r, Err(HwError::Failed(_))), "{r:?}");
    assert_eq!(p.asked(), 1, "software needs another surface");
    // The call ends after all, and nobody owns its decoder.
    drop(go);
    assert_eq!(end.recv_timeout(Duration::from_secs(5)).unwrap().0, Err(HwError::Gone));
    assert_eq!(open.load(Ordering::SeqCst), 0);
    p.draw(|_| true);
    assert_eq!(p.place(), Place::Used);
}
