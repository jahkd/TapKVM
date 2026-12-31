//! The video hardware of Android (MediaCodec, through the `ndk` crate) and the
//! surface of the viewer. The rules are in decoder.rs, window.rs and surface.rs.
//! This file only makes the calls, thus it has no tests on a PC (docs/TESTING.md).

use ndk::hardware_buffer_format::HardwareBufferFormat;
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;
use ndk::native_window::NativeWindow;
use std::time::Duration;
use tapkvm_mobile::decoder::{Hardware, HwError, Place, Screen, Shown};
use tapkvm_mobile::live::Frame;
use tapkvm_mobile::memory::{self, Layout};
use tapkvm_mobile::surface::{self, Lease, Surface};
use tapkvm_mobile::window::copy_rows;
use tapkvm_proto::h264::Info;
use tapkvm_proto::yuv::Colours;

struct Codec {
    codec: MediaCodec,
    /// For a decoder that gives its pictures in memory (memory.rs): the window to draw them on.
    window: Option<NativeWindow>,
}

// SAFETY: AMediaCodec has a lock and a thread of its own, and takes calls from each thread.
// Here one thread at a time has it: surface.rs gives it from one to the next.
unsafe impl Send for Codec {}

impl surface::Codec for Codec {
    fn close(self) {
        let _ = self.codec.stop();
    }
}

/// The surface that the viewer shows the picture on, while there is one.
#[derive(Clone, Default)]
pub struct Window(Surface<NativeWindow, Codec>);

impl Window {
    /// The surface as Android says it is now.
    pub fn set(&self, w: Option<NativeWindow>) {
        self.0.set(w);
    }
}

/// Copy a picture (RGBA) to the window. False: the window does not take it.
fn draw(win: &NativeWindow, rgba: &[u8], w: usize, h: usize) -> bool {
    if win.set_buffers_geometry(w as i32, h as i32, Some(HardwareBufferFormat::R8G8B8A8_UNORM)).is_err() {
        return false;
    }
    let Ok(mut buf) = win.lock(None) else { return false };
    if buf.width() != w || buf.height() != h {
        return true;
    }
    let stride = buf.stride();
    let len = stride * h * 4;
    // SAFETY: the locked buffer holds `stride` × `height` pixels of 4 bytes
    // (R8G8B8A8, set above), and stays locked while the guard lives.
    let dst = unsafe { std::slice::from_raw_parts_mut(buf.bits().cast::<u8>(), len) };
    copy_rows(rgba, w, h, dst, stride);
    true
}

impl Screen for Window {
    /// Draw one picture. The window scales the buffer to the view's size.
    fn draw(&self, f: &Frame) {
        self.0.draw(|win| draw(win, &f.rgba, f.w, f.h));
    }

    fn place(&self) -> Place {
        self.0.place()
    }

    fn keep_for_hardware(&self, on: bool) {
        self.0.keep(on);
    }

    fn new_surface(&self) {
        self.0.ask();
    }

    fn surfaces_asked(&self) -> u32 {
        self.0.asked()
    }

    fn open(&self, name: &str, s: &Info, memory: bool) -> Result<Box<dyn Hardware>, HwError> {
        let (name, s) = (name.to_string(), *s);
        let lease = self.0.open(move |win| {
            let codec = MediaCodec::from_codec_name(&name).ok_or_else(|| format!("{name} does not open"))?;
            let mut f = format(&s);
            if memory {
                f.set_i32("color-format", memory::FLEXIBLE);
            }
            codec.configure(&f, (!memory).then_some(win), MediaCodecDirection::Decoder).map_err(|e| format!("{name}, configure: {e:?}"))?;
            codec.start().map_err(|e| format!("{name}, start: {e:?}"))?;
            Ok(Codec { codec, window: memory.then(|| win.clone()) })
        })?;
        Ok(Box::new(OnSurface { lease, size: None, colours: s.colours, rgba: Vec::new(), way: None }))
    }
}

/// What the decoder needs to know before the first packet.
fn format(s: &Info) -> MediaFormat {
    let mut f = MediaFormat::new();
    f.set_str("mime", "video/avc");
    f.set_i32("width", s.width as i32);
    f.set_i32("height", s.height as i32);
    // Each picture as soon as it is decoded, and before other work of the phone.
    f.set_i32("low-latency", 1);
    f.set_i32("priority", 0);
    // A keyframe of a full screen of text is large.
    f.set_i32("max-input-size", (s.width * s.height).max(1 << 20) as i32);
    // The colours as the software decoder reads them (`tapkvm_proto::yuv`). A stream that names its own
    // colours has the last word: BT.709 is 1, BT.601 is 4. Full range is 1, limited is 2.
    f.set_i32("color-standard", if s.colours.bt709 { 1 } else { 4 });
    f.set_i32("color-range", if s.colours.full { 1 } else { 2 });
    f.set_i32("color-transfer", 3);
    f
}

/// The decoder on the surface.
struct OnSurface {
    lease: Lease<NativeWindow, Codec>,
    size: Option<(u32, u32)>,
    colours: Colours,
    /// The last picture from memory, and how it came.
    rgba: Vec<u8>,
    way: Option<String>,
}

fn error(what: &str) -> impl Fn(ndk::media_error::MediaError) -> HwError + '_ {
    move |e| HwError::Failed(format!("{what}: {e:?}"))
}

impl Hardware for OnSurface {
    fn put(&mut self, data: &[u8], packet: u64) -> Result<bool, HwError> {
        self.lease.with(|Codec { codec: c, .. }| {
            let mut buf = match c.dequeue_input_buffer(Duration::from_millis(5)).map_err(error("input"))? {
                DequeuedInputBufferResult::Buffer(b) => b,
                DequeuedInputBufferResult::TryAgainLater => return Ok(false),
            };
            let dst = buf.buffer_mut();
            let Some(dst) = dst.get_mut(..data.len()) else {
                return Err(HwError::Failed(format!("a packet of {} bytes is too large", data.len())));
            };
            dst.write_copy_of_slice(data);
            // The number is the time in microseconds: it only has to grow.
            c.queue_input_buffer(buf, 0, data.len(), packet, 0).map_err(error("input"))?;
            Ok(true)
        })
    }

    fn take(&mut self, wait: Duration) -> Result<Option<Shown>, HwError> {
        let Self { lease, size, colours, rgba, way } = self;
        lease.with(|Codec { codec: c, window }| {
            let (mut wait, mut newest, mut count) = (wait, None, 0);
            loop {
                match c.dequeue_output_buffer(wait).map_err(error("output"))? {
                    DequeuedOutputBufferInfoResult::Buffer(b) => {
                        // Two pictures at once: only the newest is shown, the other would delay it.
                        if let Some(old) = newest.replace(b) {
                            c.release_output_buffer(old, false).map_err(error("output"))?;
                        }
                        count += 1;
                        wait = Duration::ZERO;
                    }
                    DequeuedOutputBufferInfoResult::OutputFormatChanged => *size = Some(picture_size(&c.output_format())),
                    DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
                    DequeuedOutputBufferInfoResult::TryAgainLater => break,
                }
            }
            let Some(b) = newest else { return Ok(None) };
            let packet = b.info().presentation_time_us().max(0) as u64;
            let (w, h) = *size.get_or_insert_with(|| picture_size(&c.output_format()));
            let Some(win) = window else {
                c.release_output_buffer(b, true).map_err(error("show"))?;
                return Ok(Some(Shown { w, h, packet, count }));
            };
            let l = layout(&b.format());
            let (at, len) = (b.info().offset().max(0) as usize, b.info().size().max(0) as usize);
            let data = b.buffer();
            let data = data.get(at..at.saturating_add(len).min(data.len())).unwrap_or_default();
            if !l.picture(data).map_err(HwError::Failed)?.to_rgba(*colours, rgba) {
                return Err(HwError::Failed(format!("a picture of only {} bytes, {}", data.len(), l.words())));
            }
            way.get_or_insert_with(|| l.words());
            c.release_output_buffer(b, false).map_err(error("output"))?;
            match draw(win, rgba, l.size.0, l.size.1) {
                true => Ok(Some(Shown { w, h, packet, count })),
                false => Err(HwError::Failed("the window takes no picture".into())),
            }
        })
    }

    fn way(&self) -> Option<String> {
        self.way.clone()
    }
}

/// Where the parts of a picture in memory are.
fn layout(f: &MediaFormat) -> Layout {
    let n = |k: &str| f.i32(k).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    let (w, h) = picture_size(f);
    let (left, top) = f.rect("crop").map_or((0, 0), |(l, t, ..)| (l.max(0) as usize, t.max(0) as usize));
    Layout {
        size: (w as usize, h as usize),
        left,
        top,
        stride: n("stride").or(n("width")).unwrap_or(0),
        rows: n("slice-height").or(n("height")).unwrap_or(0),
        format: f.i32("color-format").unwrap_or(0),
        image: f.buffer("image-data").map(<[u8]>::to_vec),
    }
}

/// The part of the decoder's buffer that is the picture.
fn picture_size(f: &MediaFormat) -> (u32, u32) {
    if let Some((l, t, r, b)) = f.rect("crop") {
        return ((r - l + 1).max(0) as u32, (b - t + 1).max(0) as u32);
    }
    let n = |k: &str| f.i32(k).unwrap_or(0).max(0) as u32;
    (n("width"), n("height"))
}
