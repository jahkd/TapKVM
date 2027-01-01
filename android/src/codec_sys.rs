//! The video hardware of Android (MediaCodec, through the `ndk` crate) and the
//! surface of the viewer. The rules are in decoder.rs, window.rs and surface.rs.
//! This file only makes the calls, thus it has no tests on a PC (docs/TESTING.md).

use ndk::hardware_buffer::HardwareBufferUsage;
use ndk::hardware_buffer_format::HardwareBufferFormat;
use ndk::media::image_reader::{AcquireResult, Image, ImageFormat, ImageReader};
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;
use ndk::native_window::NativeWindow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tapkvm_mobile::decoder::{Hardware, HwError, Place, Screen, Shown};
use tapkvm_mobile::live::Frame;
use tapkvm_mobile::memory::{self, Layout, Part, Way};
use tapkvm_mobile::setup::{Values, first_that_opens, setups};
use tapkvm_mobile::surface::{self, Lease, Surface};
use tapkvm_mobile::window::copy_rows;
use tapkvm_proto::h264::Info;
use tapkvm_proto::yuv::Colours;

struct Codec {
    codec: MediaCodec,
    /// The app draws the pictures (memory.rs): the window for them.
    window: Option<NativeWindow>,
    /// The surface of the app that the decoder puts them on. It goes after the decoder.
    images: Option<ImageReader>,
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

    fn open(&self, name: &str, s: &Info, way: Way) -> Result<Box<dyn Hardware>, HwError> {
        let (name, s) = (name.to_string(), *s);
        let fewer = Arc::new(AtomicUsize::new(0));
        let less = fewer.clone();
        let lease = self.0.open(move |win| {
            let images = (way == Way::Images).then(|| images(&s)).transpose()?;
            let own = images.as_ref().map(|r| r.window()).transpose().map_err(|e| format!("image reader: {e:?}"))?;
            let on = if way == Way::Surface { Some(win) } else { own.as_ref() };
            // A decoder that refused a setup takes no other one: each try has a new one.
            let (codec, refused) = first_that_opens(&setups(&s), |values| {
                let codec = MediaCodec::from_codec_name(&name).ok_or_else(|| format!("{name} does not open"))?;
                let mut f = format(values);
                if way == Way::Buffers {
                    f.set_i32("color-format", memory::FLEXIBLE);
                }
                codec.configure(&f, on, MediaCodecDirection::Decoder).map_err(|e| format!("{name}, configure: {e:?}"))?;
                codec.start().map_err(|e| format!("{name}, start: {e:?}"))?;
                Ok(codec)
            })?;
            less.store(refused, Ordering::Relaxed);
            Ok(Codec { codec, window: (way != Way::Surface).then(|| win.clone()), images })
        })?;
        Ok(Box::new(OnSurface {
            lease,
            size: None,
            colours: s.colours,
            rgba: Vec::new(),
            spare: Default::default(),
            way: None,
            came: 0,
            fewer: fewer.load(Ordering::Relaxed),
        }))
    }
}

/// The surface of the app: the processor reads its images.
fn images(s: &Info) -> Result<ImageReader, String> {
    // One that the app reads, the newest one, and one for the decoder.
    ImageReader::new_with_usage(s.width as i32, s.height as i32, ImageFormat::YUV_420_888, HardwareBufferUsage::CPU_READ_OFTEN, 3)
        .map_err(|e| format!("image reader: {e:?}"))
}

/// One of the setups of setup.rs.
fn format(values: &Values) -> MediaFormat {
    let mut f = MediaFormat::new();
    f.set_str("mime", "video/avc");
    for (name, n) in values {
        f.set_i32(name, *n);
    }
    f
}

/// The decoder on the surface.
struct OnSurface {
    lease: Lease<NativeWindow, Codec>,
    size: Option<(u32, u32)>,
    colours: Colours,
    /// The last picture from memory, and how it came.
    rgba: Vec<u8>,
    spare: [Vec<u8>; 2],
    way: Option<String>,
    /// Pictures that the decoder gave, and that are not on the screen yet.
    came: u64,
    /// How many setups the decoder refused (setup.rs).
    fewer: usize,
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
        let Self { lease, size, colours, rgba, spare, way, came, .. } = self;
        lease.with(|Codec { codec: c, window, images }| {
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
            if let (Some(win), Some(images)) = (&window, &images) {
                if let Some(b) = newest {
                    c.release_output_buffer(b, true).map_err(error("output"))?;
                    *came += count;
                    way.get_or_insert_with(|| "the decoder gave some, but no image arrived".into());
                }
                let image = match images.acquire_latest_image().map_err(error("image"))? {
                    AcquireResult::Image(i) => i,
                    _ => return Ok(None),
                };
                let words = read(&image, *colours, rgba, spare, size)?;
                if *way != Some(words.clone()) {
                    *way = Some(words);
                }
                let packet = (image.timestamp().map_err(error("image"))?.max(0) / 1000) as u64;
                drop(image);
                let (w, h) = size.unwrap_or_default();
                return match draw(win, rgba, w as usize, h as usize) {
                    true => Ok(Some(Shown { w, h, packet, count: std::mem::take(came) })),
                    false => Err(HwError::Failed("the window takes no picture".into())),
                };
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
        let less = (self.fewer > 0).then(|| format!("setup {} of 3", self.fewer + 1));
        let parts: Vec<String> = self.way.clone().into_iter().chain(less).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// Read an image into `rgba` and its size. The answer is for the statistics.
fn read(
    i: &Image,
    colours: Colours,
    rgba: &mut Vec<u8>,
    spare: &mut [Vec<u8>; 2],
    size: &mut Option<(u32, u32)>,
) -> Result<String, HwError> {
    let e = error("image");
    let n = |v: i32| usize::try_from(v).unwrap_or(0);
    let part = |p: i32| -> Result<Part, HwError> {
        // The brightness always has one byte for a pixel.
        Ok(Part {
            data: i.plane_data(p).map_err(&e)?,
            pixel: n(i.plane_pixel_stride(p).map_err(&e)?),
            row: n(i.plane_row_stride(p).map_err(&e)?),
        })
    };
    let parts = [part(0)?, part(1)?, part(2)?];
    let c = i.crop_rect().map_err(&e)?;
    let (mut w, mut h) = (n(c.right - c.left), n(c.bottom - c.top));
    if w == 0 || h == 0 {
        (w, h) = (n(i.width().map_err(&e)?), n(i.height().map_err(&e)?));
    }
    *size = Some((w as u32, h as u32));
    let words = format!("as images, rows of {} bytes, colours {} apart", parts[0].row, parts[1].pixel);
    let short = || HwError::Failed(format!("{words}: too few bytes"));
    let picture = memory::from_parts([n(c.left), n(c.top), w, h], parts, spare).map_err(HwError::Failed)?;
    if picture.to_rgba(colours, rgba) { Ok(words) } else { Err(short()) }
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
