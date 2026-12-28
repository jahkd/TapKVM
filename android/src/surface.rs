//! The surface of the viewer and the decoder on it, between the threads (D215). The decoder
//! thread uses both, and the main thread of the app takes the surface away and asks for the
//! state four times a second. Video hardware can be slow or hang in each call, thus no call to
//! it is made with the mutex held: the mutex is only for the notes below. `busy` says which
//! surface a call uses now, and each wait for it has a limit. codec_sys.rs has the calls of
//! Android.

use crate::decoder::{HwError, Place};
use crate::window::Slot;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;

/// A hardware decoder that is on a surface.
pub trait Codec: Send + 'static {
    /// Let go of the surface. It can take long, or not end.
    fn close(self);
}

#[derive(Clone, Copy)]
struct Limits {
    open: Duration,
    close: Duration,
}

/// A decoder that works opens and closes long before this.
const LIMITS: Limits = Limits { open: Duration::from_secs(1), close: Duration::from_millis(500) };

const SLOW: &str = "the video hardware does not open";

struct Notes<W, C> {
    win: Option<W>,
    /// The number of the surface: a call that comes back sees whether it is still the same.
    surface: u64,
    /// The surface that a call uses now, without the mutex.
    busy: Option<u64>,
    slot: Slot,
    /// The decoder on the surface while no call uses it, and the number of its owner.
    codec: Option<C>,
    owner: u64,
}

struct Shared<W, C> {
    notes: Mutex<Notes<W, C>>,
    /// `busy` changed.
    free: Condvar,
    /// How many new surfaces were necessary. The app reads it without the mutex.
    asked: AtomicU32,
    /// Decoders that did not open in time and still try.
    late: AtomicU32,
    limits: Limits,
}

pub struct Surface<W, C>(Arc<Shared<W, C>>);

impl<W, C> Clone for Surface<W, C> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<W: Clone + PartialEq + Send + 'static, C: Codec> Default for Surface<W, C> {
    fn default() -> Self {
        Self::with_limits(LIMITS)
    }
}

impl<W: Clone + PartialEq + Send + 'static, C: Codec> Surface<W, C> {
    fn with_limits(limits: Limits) -> Self {
        let notes = Notes { win: None, surface: 0, busy: None, slot: Slot::default(), codec: None, owner: 0 };
        let (free, asked, late) = (Condvar::new(), AtomicU32::new(0), AtomicU32::new(0));
        Self(Arc::new(Shared { notes: Mutex::new(notes), free, asked, late, limits }))
    }

    fn lock(&self) -> MutexGuard<'_, Notes<W, C>> {
        self.0.notes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait at most `limit` while `f` is true.
    fn wait<'a>(&self, n: MutexGuard<'a, Notes<W, C>>, limit: Duration, f: impl Fn(&Notes<W, C>) -> bool) -> MutexGuard<'a, Notes<W, C>> {
        self.0.free.wait_timeout_while(n, limit, |n| f(n)).unwrap_or_else(|e| e.into_inner()).0
    }

    /// A call that used `surface` came back. `f` runs when it is still the surface.
    fn done(&self, surface: u64, f: impl FnOnce(&mut Notes<W, C>)) {
        let mut n = self.lock();
        if n.surface == surface {
            f(&mut n);
        }
        if n.busy == Some(surface) {
            n.busy = None;
        }
        self.0.free.notify_all();
    }

    /// Close a decoder, never with the mutex held. One that hangs must not stop the app.
    fn close(&self, codec: C) {
        let (tx, rx) = channel();
        let started = std::thread::Builder::new().spawn(move || {
            codec.close();
            let _ = tx.send(());
        });
        if started.is_err() || rx.recv_timeout(self.0.limits.close).is_err() {
            log::warn!("tapkvm-android: the video hardware does not close");
        }
    }

    /// The surface as Android says it is now. When it goes, nothing uses it after this call,
    /// except a decoder that hangs longer than the limit.
    pub fn set(&self, w: Option<W>) {
        let mut n = self.lock();
        // Another size of the same surface changes nothing here.
        if n.win == w {
            return;
        }
        let old = n.surface;
        n.surface += 1;
        n.slot.changed(w.is_some());
        let win = std::mem::replace(&mut n.win, w);
        let codec = n.codec.take();
        drop(n);
        match codec {
            Some(c) => self.close(c),
            // A call that uses it closes the decoder when it comes back.
            None => drop(self.wait(self.lock(), self.0.limits.close, |n| n.busy == Some(old))),
        }
        drop(win);
    }

    pub fn asked(&self) -> u32 {
        self.0.asked.load(Ordering::Relaxed)
    }

    pub fn place(&self) -> Place {
        self.lock().slot.place()
    }

    pub fn keep(&self, on: bool) {
        self.lock().slot.keep(on);
    }

    /// This surface is of no use: ask for another one, once.
    pub fn ask(&self) {
        self.ask_with(&mut self.lock());
    }

    fn ask_with(&self, n: &mut Notes<W, C>) {
        n.slot.ask();
        self.0.asked.store(n.slot.asked(), Ordering::Relaxed);
    }

    /// Draw a software picture when software may. `f` says whether the surface took it.
    pub fn draw(&self, f: impl FnOnce(&W) -> bool) {
        let mut n = self.lock();
        if !n.slot.software() {
            return;
        }
        if n.busy == Some(n.surface) {
            // The last picture of a stream that ends.
            n = self.wait(n, self.0.limits.close, |n| n.busy == Some(n.surface));
            if n.busy == Some(n.surface) || !n.slot.software() {
                return;
            }
        }
        let (Some(win), surface) = (n.win.clone(), n.surface) else { return };
        n.busy = Some(surface);
        drop(n);
        let took = f(&win);
        self.done(surface, |n| {
            if !took {
                self.ask_with(n);
            }
        });
    }

    /// Put the decoder that `make` opens on the surface. It takes the place of the one there:
    /// a stream that ends can still have its decoder on it.
    pub fn open(&self, make: impl FnOnce(&W) -> Result<C, String> + Send + 'static) -> Result<Lease<W, C>, HwError> {
        let limits = self.0.limits;
        let mut n = self.lock();
        // From here on, the calls of the old owner end.
        n.owner += 1;
        let owner = n.owner;
        n = self.wait(n, limits.open + limits.close, |n| n.owner == owner && n.busy == Some(n.surface));
        let Some(win) = n.win.clone().filter(|_| n.owner == owner) else { return Err(HwError::Gone) };
        if n.busy == Some(n.surface) {
            // The old owner hangs in a call: software needs another surface too.
            self.ask_with(&mut n);
            return Err(HwError::Failed(SLOW.into()));
        }
        let surface = n.surface;
        n.busy = Some(surface);
        n.slot.hardware(true);
        let old = n.codec.take();
        drop(n);
        if let Some(c) = old {
            self.close(c);
        }
        if self.0.late.load(Ordering::SeqCst) > 0 {
            // A decoder that hangs keeps its thread. Another one would hang too.
            self.done(surface, |n| n.slot.hardware(false));
            return Err(HwError::Failed(SLOW.into()));
        }

        // This channel holds nothing: a decoder that comes too late goes back to its thread.
        let (tx, rx) = sync_channel(0);
        let shared = self.0.clone();
        let started = std::thread::Builder::new().spawn(move || {
            let made = catch_unwind(AssertUnwindSafe(|| make(&win))).unwrap_or_else(|_| Err("the library failed".into()));
            drop(win);
            if let Err(late) = tx.send(made) {
                if let Ok(c) = late.0 {
                    c.close();
                }
                shared.late.fetch_sub(1, Ordering::SeqCst);
            }
        });
        let made = match started {
            Ok(_) => rx.recv_timeout(limits.open).unwrap_or_else(|_| {
                // Before `rx` goes, because the thread then counts down.
                self.0.late.fetch_add(1, Ordering::SeqCst);
                Err(SLOW.into())
            }),
            Err(e) => Err(e.to_string()),
        };
        drop(rx);
        let codec = match made {
            Ok(c) => c,
            Err(e) => {
                let mut same = false;
                self.done(surface, |n| {
                    n.slot.hardware(false);
                    same = true;
                });
                // On a surface that went, a good decoder fails too.
                return Err(if same { HwError::Failed(e) } else { HwError::Gone });
            }
        };
        match self.give_back(surface, codec, |n| n.owner == owner) {
            true => Ok(Lease { on: self.clone(), owner }),
            false => Err(HwError::Gone),
        }
    }

    /// Put the decoder back when its surface is still there and `f` agrees, else close it.
    fn give_back(&self, surface: u64, codec: C, f: impl Fn(&Notes<W, C>) -> bool) -> bool {
        let mut n = self.lock();
        if n.surface == surface && f(&n) {
            n.codec = Some(codec);
            n.busy = None;
            self.0.free.notify_all();
            return true;
        }
        drop(n);
        self.close(codec);
        self.done(surface, |n| n.slot.hardware(false));
        false
    }
}

/// The decoder on the surface. It is gone when the surface is, or when another one took it.
pub struct Lease<W: Clone + PartialEq + Send + 'static, C: Codec> {
    on: Surface<W, C>,
    owner: u64,
}

impl<W: Clone + PartialEq + Send + 'static, C: Codec> Lease<W, C> {
    /// Take the decoder off the notes, to use it without the mutex.
    fn take(&self) -> Option<(u64, C)> {
        let mut n = self.on.lock();
        let c = if n.owner == self.owner { n.codec.take() } else { None }?;
        n.busy = Some(n.surface);
        Some((n.surface, c))
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut C) -> Result<T, HwError>) -> Result<T, HwError> {
        let Some((surface, mut c)) = self.take() else { return Err(HwError::Gone) };
        // The `ndk` crate panics when a decoder that failed has no buffer to give.
        let r = catch_unwind(AssertUnwindSafe(|| f(&mut c))).unwrap_or_else(|_| Err(HwError::Failed("no buffer".into())));
        // Without the surface, an error says nothing about the decoder.
        if self.on.give_back(surface, c, |n| n.owner == self.owner) { r } else { Err(HwError::Gone) }
    }
}

impl<W: Clone + PartialEq + Send + 'static, C: Codec> Drop for Lease<W, C> {
    fn drop(&mut self) {
        if let Some((surface, c)) = self.take() {
            self.on.give_back(surface, c, |_| false);
        }
    }
}
