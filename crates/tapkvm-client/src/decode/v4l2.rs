//! The video hardware of ARM boards on Linux, through V4L2. The chip (or its firmware) reads the
//! stream itself: one access unit goes in, and one picture comes out. This file has the order
//! of the steps, and `v4l2_sys.rs` has the calls of the kernel.

use super::worker::{Chip, LARGEST};
use super::{Size, V4L2};
use std::time::{Duration, Instant};
use tapkvm_proto::h264::{self, Info};

/// Shorter than the time that the app waits for an answer.
const PICTURE_TIME: Duration = Duration::from_millis(500);

/// What came from the device.
#[derive(Default)]
pub struct Ready {
    /// An input buffer that the device read.
    pub free: Option<usize>,
    /// The device knows the size of the pictures now.
    pub changed: bool,
    pub picture: Option<Filled>,
}

pub struct Filled {
    pub slot: usize,
    /// The number of the access unit that it comes from.
    pub stamp: u32,
    pub bad: bool,
}

pub trait Device {
    fn name(&self) -> String;
    fn largest(&self) -> (u32, u32);
    /// Makes the input buffers and starts them. Returns how many there are.
    fn start_input(&mut self, size: Size) -> Result<usize, String>;
    fn send(&mut self, slot: usize, au: &[u8], stamp: u32) -> Result<(), String>;
    /// Waits for something from the device, but not longer than `time`.
    fn wait(&mut self, time: Duration) -> Result<Ready, String>;
    /// Makes the buffers for pictures with this visible size, and starts them.
    fn start_output(&mut self, size: Size) -> Result<(), String>;
    /// The picture as NV12 with no space between the rows.
    fn read(&self, slot: usize) -> Result<Vec<u8>, String>;
    /// The device can fill this picture buffer again.
    fn give_back(&mut self, slot: usize) -> Result<(), String>;
    /// Stops both sides and gives back all buffers.
    fn stop(&mut self);
}

struct Session {
    info: Info,
    free: Vec<usize>,
    pictures: bool,
    stamp: u32,
}

pub struct Stateful<D: Device> {
    device: D,
    session: Option<Session>,
}

impl<D: Device> Stateful<D> {
    pub fn new(device: D) -> Self {
        Self { device, session: None }
    }

    fn close(&mut self) {
        if self.session.take().is_some() {
            self.device.stop();
        }
    }

    fn picture(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        let named = h264::info(au);
        // Another size or format starts again from nothing. Its first picture is a keyframe.
        if let (Some(s), Some(n)) = (&self.session, &named)
            && !n.same_picture(&s.info)
        {
            self.close();
        }
        if self.session.is_none() {
            let Some(info) = named else { return Ok(None) };
            let size = (info.width as usize, info.height as usize);
            if size.0 == 0 || size.1 == 0 || size.0 > LARGEST.0 || size.1 > LARGEST.1 {
                return Err("a picture of a wrong size".into());
            }
            // First the session: an error below then stops the device too.
            self.session = Some(Session { info, free: vec![], pictures: false, stamp: 0 });
            let slots = self.device.start_input(size)?;
            if let Some(s) = &mut self.session {
                s.free = (0..slots).collect();
            }
        }
        let Some(s) = &mut self.session else { return Ok(None) };
        let size = (s.info.width as usize, s.info.height as usize);
        s.stamp = s.stamp.wrapping_add(1);
        let end = Instant::now() + PICTURE_TIME;
        let mut sent = false;
        loop {
            if !sent && let Some(slot) = s.free.pop() {
                self.device.send(slot, au, s.stamp)?;
                sent = true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return if sent { Ok(None) } else { Err("the decoder takes no more data".into()) };
            }
            let ready = self.device.wait(left)?;
            s.free.extend(ready.free);
            if ready.changed {
                if s.pictures {
                    return Err("the decoder changed the size of its pictures".into());
                }
                self.device.start_output(size)?;
                s.pictures = true;
            }
            let Some(p) = ready.picture else { continue };
            // A picture of an earlier access unit came too late to show.
            let mine = p.stamp == s.stamp;
            let got = if mine && !p.bad { Some(self.device.read(p.slot)) } else { None };
            self.device.give_back(p.slot)?;
            match got {
                Some(nv12) => return Ok(Some((size, nv12?))),
                None if mine => return Err("the decoder found an error in the picture".into()),
                None => {}
            }
        }
    }
}

impl<D: Device> Chip for Stateful<D> {
    fn api(&self) -> &'static str {
        V4L2
    }
    fn name(&self) -> String {
        self.device.name()
    }
    fn largest(&self) -> (u32, u32) {
        self.device.largest()
    }
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        self.picture(au).inspect_err(|_| self.close())
    }
    fn reset(&mut self) -> Result<(), String> {
        self.close();
        Ok(())
    }
}

impl<D: Device> Drop for Stateful<D> {
    fn drop(&mut self) {
        self.close();
    }
}
