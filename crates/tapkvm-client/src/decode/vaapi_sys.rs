//! The video hardware of Linux through VA-API. The drivers of Intel and AMD have it for chips and
//! for versions of Mesa where Vulkan Video is not there. What the chip must know about each
//! picture comes from `slices.rs`. No logic here: only the calls that need a real chip.
//!
//! The libraries are looked up when this runs, so the app starts on a system without them. The
//! structures are those of `va.h` (libva 2, which never changes them).

use super::rows::packed;
use super::slices::{Picture, Reference, Stream};
use super::worker::{Chip, LARGEST};
use super::{Size, VAAPI};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::ptr::null_mut;

type Display = *mut c_void;
type Status = c_int;
const NONE: u32 = u32::MAX;
const NV12: u32 = 0x3231_564e;
const YUV420: u32 = 1;
const DECODE: c_int = 1;
/// High, Main and Constrained Baseline. High decodes all three.
const HIGH: c_int = 7;
const MAX_WIDTH: c_int = 18;
const MAX_HEIGHT: c_int = 19;
const NOT_SUPPORTED: u32 = 0x8000_0000;

#[repr(C)]
#[derive(Clone, Copy)]
struct VaPicture {
    surface: u32,
    index: u32,
    flags: u32,
    poc: [i32; 2],
    reserved: [u32; 4],
}
const INVALID: VaPicture = VaPicture { surface: NONE, index: 0, flags: 1, poc: [0; 2], reserved: [0; 4] };

#[repr(C)]
struct PictureParameters {
    current: VaPicture,
    refs: [VaPicture; 16],
    width_minus1: u16,
    height_minus1: u16,
    bit_depth: [u8; 2],
    most_refs: u8,
    sequence: u32,
    groups: [u8; 2],
    group_rate: u16,
    init_qp: i8,
    init_qs: i8,
    chroma_qp: [i8; 2],
    picture: u32,
    frame_num: u16,
    reserved: [u32; 8],
}

#[repr(C)]
struct SliceParameters {
    size: u32,
    offset: u32,
    flag: u32,
    bit_offset: u16,
    first_mb: u16,
    kind: u8,
    direct: u8,
    active_minus1: [u8; 2],
    cabac_init: u8,
    qp_delta: i8,
    deblocking: [i8; 3],
    lists: [[VaPicture; 32]; 2],
    /// The weights, which are not in use: all zero.
    weights: [u16; 390],
    reserved: [u32; 4],
}

#[repr(C)]
struct Image {
    id: u32,
    fourcc: u32,
    format: [u32; 11],
    buffer: u32,
    width: u16,
    height: u16,
    size: u32,
    planes: u32,
    pitches: [u32; 3],
    offsets: [u32; 3],
    palette: [i32; 3],
    reserved: [u32; 4],
}

/// The sizes in the C header, on each processor.
const _: () = assert!(
    size_of::<VaPicture>() == 36
        && size_of::<PictureParameters>() == 672
        && size_of::<SliceParameters>() == 3128
        && size_of::<Image>() == 120
);

macro_rules! api {
    ($($name:ident = $symbol:literal: fn($($arg:ty),*) -> $ret:ty;)*) => {
        /// The functions of `libva.so.2` that this file uses.
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) -> $ret,)*
            from_drm: unsafe extern "C" fn(c_int) -> Display,
        }
        impl Api {
            fn load() -> Result<Self, String> {
                let open = |name: &CStr| {
                    // SAFETY: the name ends with zero. The library stays loaded until the process ends.
                    let lib = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
                    if lib.is_null() { Err(format!("{} is not installed", name.to_string_lossy())) } else { Ok(lib) }
                };
                let (va, drm) = (open(c"libva.so.2")?, open(c"libva-drm.so.2")?);
                let find = |lib: *mut c_void, name: &CStr| {
                    // SAFETY: the library is loaded, and the name ends with zero.
                    let f = unsafe { libc::dlsym(lib, name.as_ptr()) };
                    if f.is_null() { Err(format!("libva has no {}", name.to_string_lossy())) } else { Ok(f) }
                };
                Ok(Self {
                    // SAFETY: the types are those of the functions with these names in `va.h`.
                    $($name: unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) -> $ret>(find(va, $symbol)?) },)*
                    // SAFETY: the same, in `va_drm.h`.
                    from_drm: unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(c_int) -> Display>(find(drm, c"vaGetDisplayDRM")?) },
                })
            }
        }
    };
}

api! {
    initialize = c"vaInitialize": fn(Display, *mut c_int, *mut c_int) -> Status;
    terminate = c"vaTerminate": fn(Display) -> Status;
    error = c"vaErrorStr": fn(Status) -> *const c_char;
    vendor = c"vaQueryVendorString": fn(Display) -> *const c_char;
    attributes = c"vaGetConfigAttributes": fn(Display, c_int, c_int, *mut [u32; 2], c_int) -> Status;
    create_config = c"vaCreateConfig": fn(Display, c_int, c_int, *mut c_void, c_int, *mut u32) -> Status;
    create_surfaces = c"vaCreateSurfaces": fn(Display, u32, u32, u32, *mut u32, u32, *mut c_void, u32) -> Status;
    destroy_surfaces = c"vaDestroySurfaces": fn(Display, *mut u32, c_int) -> Status;
    create_context = c"vaCreateContext": fn(Display, u32, c_int, c_int, c_int, *mut u32, c_int, *mut u32) -> Status;
    destroy_context = c"vaDestroyContext": fn(Display, u32) -> Status;
    create_buffer = c"vaCreateBuffer": fn(Display, u32, c_int, u32, u32, *const c_void, *mut u32) -> Status;
    destroy_buffer = c"vaDestroyBuffer": fn(Display, u32) -> Status;
    begin = c"vaBeginPicture": fn(Display, u32, u32) -> Status;
    render = c"vaRenderPicture": fn(Display, u32, *mut u32, c_int) -> Status;
    end = c"vaEndPicture": fn(Display, u32) -> Status;
    sync = c"vaSyncSurface": fn(Display, u32) -> Status;
    create_image = c"vaCreateImage": fn(Display, *const [u32; 12], c_int, c_int, *mut Image) -> Status;
    get_image = c"vaGetImage": fn(Display, u32, c_int, c_int, u32, u32, u32) -> Status;
    destroy_image = c"vaDestroyImage": fn(Display, u32) -> Status;
    map = c"vaMapBuffer": fn(Display, u32, *mut *mut c_void) -> Status;
    unmap = c"vaUnmapBuffer": fn(Display, u32) -> Status;
}

/// The memory for the pictures of one size.
struct Session {
    context: u32,
    surfaces: Vec<u32>,
    image: Image,
    size: (u32, u32),
}

struct Vaapi {
    api: Api,
    display: Display,
    config: u32,
    session: Option<Session>,
    stream: Stream,
    name: String,
    largest: (u32, u32),
    /// The display uses it until the end.
    _device: File,
}

/// The graphics chip after the first `pass_over`, in the order of the devices.
pub fn open(pass_over: usize) -> Option<Result<Box<dyn Chip>, String>> {
    // Another way would print on the screen of a person who starts the app from a terminal.
    let device =
        (128..192).filter_map(|n| File::options().read(true).write(true).open(format!("/dev/dri/renderD{n}")).ok()).nth(pass_over)?;
    Some(Vaapi::new(device).map(|v| Box::new(v) as Box<dyn Chip>))
}

impl Vaapi {
    fn new(device: File) -> Result<Self, String> {
        let api = Api::load()?;
        // The variable names one driver for all chips, which is wrong for a computer with two.
        // First without it: libva then finds the driver of this chip.
        const DRIVER: &str = "LIBVA_DRIVER_NAME";
        let named = std::env::var_os(DRIVER);
        // SAFETY: this process has one thread until a driver starts its own.
        unsafe {
            std::env::remove_var(DRIVER);
            // Only errors: a person who starts the app in a terminal does not need the rest.
            std::env::set_var("LIBVA_MESSAGING_LEVEL", "1");
        }
        let display = match start(&api, &device) {
            Ok(d) => d,
            Err(e) => {
                let Some(v) = named else { return Err(e) };
                // SAFETY: as above. The driver that failed is closed.
                unsafe { std::env::set_var(DRIVER, v) };
                start(&api, &device)?
            }
        };
        // From here, `drop` closes the display.
        let mut this = Self {
            api,
            display,
            config: NONE,
            session: None,
            stream: Stream::default(),
            name: String::new(),
            largest: (0, 0),
            _device: device,
        };
        // SAFETY: the display is open. The text belongs to the driver and ends with zero.
        let vendor = unsafe {
            let v = (this.api.vendor)(display);
            if v.is_null() { String::new() } else { CStr::from_ptr(v).to_string_lossy().into_owned() }
        };
        this.name = short_name(&vendor);
        let mut config = NONE;
        let mut limits = [[MAX_WIDTH as u32, NOT_SUPPORTED], [MAX_HEIGHT as u32, NOT_SUPPORTED]];
        // SAFETY: each pointer is to a value on this stack, with the count that goes with it.
        unsafe {
            this.ok((this.api.attributes)(display, HIGH, DECODE, limits.as_mut_ptr(), 2)).map_err(|e| format!("{}: {e}", this.name))?;
            this.ok((this.api.create_config)(display, HIGH, DECODE, null_mut(), 0, &mut config))
                .map_err(|e| format!("{}: {e}", this.name))?;
        }
        this.config = config;
        // A driver that does not know its limit: the size of each chip since 2011.
        let limit = |v: u32, other: u32, most: usize| if v == NOT_SUPPORTED || v == 0 { other } else { v.min(most as u32) };
        this.largest = (limit(limits[0][1], 1920, LARGEST.0), limit(limits[1][1], 1088, LARGEST.1));
        Ok(this)
    }

    fn ok(&self, s: Status) -> Result<(), String> {
        ok(&self.api, s)
    }

    /// Memory for pictures of this size, if it is not there.
    fn prepare(&mut self, p: &Picture) -> Result<(), String> {
        let (size, count) = ((p.sps.width * 16, p.sps.height * 16), p.sps.most_refs as usize + 2);
        if self.session.as_ref().is_some_and(|s| s.size == size && s.surfaces.len() >= count) {
            return Ok(());
        }
        self.close();
        let (w, h) = (size.0 as c_int, size.1 as c_int);
        let mut surfaces = vec![NONE; count];
        // SAFETY: each pointer is to memory of this function, with the count that goes with it. What is made here
        // goes back to the driver in `close`, or below after an error.
        unsafe {
            self.ok((self.api.create_surfaces)(self.display, YUV420, size.0, size.1, surfaces.as_mut_ptr(), count as u32, null_mut(), 0))?;
            let mut s = Session { context: NONE, surfaces, image: std::mem::zeroed(), size };
            s.image.id = NONE;
            let list = s.surfaces.as_mut_ptr();
            let made = self.ok((self.api.create_context)(self.display, self.config, w, h, 1, list, count as c_int, &mut s.context));
            // NV12 with the lowest byte first and 12 bits for each pixel.
            let format = [NV12, 1, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let made = made.and_then(|()| self.ok((self.api.create_image)(self.display, &format, w, h, &mut s.image)));
            self.session = Some(s);
            made.inspect_err(|_| self.close())
        }
    }

    fn close(&mut self) {
        let Some(mut s) = self.session.take() else { return };
        // SAFETY: the driver made all of these for this display, and nothing uses them now.
        unsafe {
            if s.image.id != NONE {
                (self.api.destroy_image)(self.display, s.image.id);
            }
            if s.context != NONE {
                (self.api.destroy_context)(self.display, s.context);
            }
            (self.api.destroy_surfaces)(self.display, s.surfaces.as_mut_ptr(), s.surfaces.len() as c_int);
        }
    }

    /// The chip decodes the picture into its surface.
    fn render(&self, s: &Session, p: &Picture, au: &[u8]) -> Result<(), String> {
        let surface = |n: usize| s.surfaces.get(n).copied().unwrap_or(NONE);
        let of = |r: &Reference| VaPicture {
            surface: surface(r.surface),
            index: r.long.unwrap_or(r.frame_num),
            flags: if r.long.is_some() { 16 } else { 8 },
            poc: r.poc,
            ..INVALID
        };
        let all = |refs: &[Reference], list: &mut [VaPicture]| list.iter_mut().zip(refs).for_each(|(to, r)| *to = of(r));
        let mut refs = [INVALID; 16];
        all(&p.refs, &mut refs);
        let bit = |on: bool, at: u32| u32::from(on) << at;
        let (sps, pps) = (&p.sps, &p.pps);
        let picture = PictureParameters {
            current: VaPicture {
                surface: surface(p.surface),
                index: p.frame_num,
                flags: if p.reference { 8 } else { 0 },
                poc: p.poc,
                ..INVALID
            },
            refs,
            width_minus1: (sps.width - 1) as u16,
            height_minus1: (sps.height - 1) as u16,
            bit_depth: [0; 2],
            most_refs: sps.most_refs as u8,
            // 4:2:0, whole pictures, and the numbers of bits.
            sequence: 1
                | bit(sps.gaps, 3)
                | bit(true, 4)
                | bit(sps.direct_8x8, 6)
                | (sps.frame_num_bits - 4) << 8
                | sps.poc_type << 12
                | sps.poc_bits.saturating_sub(4) << 14,
            groups: [0; 2],
            group_rate: 0,
            init_qp: pps.init_qp,
            init_qs: pps.init_qs,
            chroma_qp: pps.chroma_qp,
            picture: bit(pps.cabac, 0)
                | bit(pps.transform_8x8, 4)
                | bit(pps.constrained_intra, 6)
                | bit(pps.poc_present, 7)
                | bit(pps.deblocking, 8)
                | bit(pps.redundant, 9)
                | bit(p.reference, 10),
            frame_num: p.frame_num as u16,
            reserved: [0; 8],
        };
        // The same factor for all frequencies, and the reserved bytes.
        let mut flat = [16u8; 240];
        flat[224..].fill(0);
        let mut buffers = Buffers { va: self, context: s.context, all: vec![] };
        buffers.add(0, (&raw const picture).cast(), size_of_val(&picture))?;
        buffers.add(1, flat.as_ptr().cast(), flat.len())?;
        for slice in &p.slices {
            let nal = &au[slice.nal.clone()];
            let mut lists = [[INVALID; 32]; 2];
            all(&slice.refs, &mut lists[0]);
            let parameters = SliceParameters {
                size: nal.len() as u32,
                offset: 0,
                flag: 0,
                bit_offset: slice.bits as u16,
                first_mb: slice.first_mb as u16,
                kind: if slice.intra { 2 } else { 0 },
                direct: 0,
                active_minus1: [slice.active.saturating_sub(1) as u8, 0],
                cabac_init: slice.cabac_init,
                qp_delta: slice.qp_delta,
                deblocking: slice.deblocking,
                lists,
                weights: [0; 390],
                reserved: [0; 4],
            };
            buffers.add(4, (&raw const parameters).cast(), size_of_val(&parameters))?;
            buffers.add(5, nal.as_ptr().cast(), nal.len())?;
        }
        // SAFETY: the context, the surface and the buffers belong to this display.
        unsafe {
            self.ok((self.api.begin)(self.display, s.context, surface(p.surface)))?;
            let sent = self.ok((self.api.render)(self.display, s.context, buffers.all.as_mut_ptr(), buffers.all.len() as c_int));
            // Each `begin` needs its `end`.
            let ended = self.ok((self.api.end)(self.display, s.context));
            sent.and(ended)
        }
    }

    /// The visible part of a surface.
    fn read(&self, s: &Session, p: &Picture) -> Result<Vec<u8>, String> {
        let surface = s.surfaces.get(p.surface).copied().unwrap_or(NONE);
        // SAFETY: the image has the size of the surfaces. The mapped memory has `size` bytes, as the driver
        // says, and it is not used after `unmap`.
        unsafe {
            self.ok((self.api.sync)(self.display, surface))?;
            self.ok((self.api.get_image)(self.display, surface, 0, 0, s.size.0, s.size.1, s.image.id))?;
            let mut at = null_mut();
            self.ok((self.api.map)(self.display, s.image.buffer, &mut at))?;
            let all = if at.is_null() { &[][..] } else { std::slice::from_raw_parts(at.cast::<u8>(), s.image.size as usize) };
            let (pitch, first, second) = (s.image.pitches[0] as usize, s.image.offsets[0] as usize, s.image.offsets[1] as usize);
            // Both parts have rows of the same length, and the second part starts at a row.
            let rows = second
                .checked_sub(first)
                .filter(|n| pitch > 0 && n % pitch == 0 && s.image.pitches[1] as usize == pitch)
                .map(|n| n / pitch);
            let nv12 = rows.and_then(|rows| packed(all.get(first..)?, pitch, rows, p.sps.at, p.sps.visible));
            (self.api.unmap)(self.display, s.image.buffer);
            nv12.ok_or_else(|| "a picture of a wrong size".into())
        }
    }
}

/// The buffers of one picture. They go back to the driver at the end.
struct Buffers<'a> {
    va: &'a Vaapi,
    context: u32,
    all: Vec<u32>,
}

impl Buffers<'_> {
    fn add(&mut self, kind: c_int, data: *const c_void, len: usize) -> Result<(), String> {
        let mut id = NONE;
        // SAFETY: `data` has `len` bytes (each caller passes a value with its size), and the driver copies them.
        self.va.ok(unsafe { (self.va.api.create_buffer)(self.va.display, self.context, kind, len as u32, 1, data, &mut id) })?;
        self.all.push(id);
        Ok(())
    }
}

impl Drop for Buffers<'_> {
    fn drop(&mut self) {
        for id in &self.all {
            // SAFETY: the driver made this buffer for this display.
            unsafe { (self.va.api.destroy_buffer)(self.va.display, *id) };
        }
    }
}

impl Drop for Vaapi {
    fn drop(&mut self) {
        self.close();
        // SAFETY: the display is open, and nothing uses it after this.
        unsafe { (self.api.terminate)(self.display) };
    }
}

fn ok(api: &Api, s: Status) -> Result<(), String> {
    if s == 0 {
        return Ok(());
    }
    // SAFETY: the function gives a constant text for each number.
    let text = unsafe { (api.error)(s) };
    // SAFETY: the text ends with zero.
    Err(if text.is_null() { format!("VA-API error {s}") } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() })
}

fn start(api: &Api, device: &File) -> Result<Display, String> {
    // SAFETY: the device stays open as long as the display. The two numbers are on this stack.
    unsafe {
        let display = (api.from_drm)(device.as_raw_fd());
        if display.is_null() {
            return Err("no VA-API for this graphics chip".into());
        }
        let (mut major, mut minor) = (0, 0);
        ok(api, (api.initialize)(display, &mut major, &mut minor)).inspect_err(|_| {
            (api.terminate)(display);
        })?;
        Ok(display)
    }
}

/// The chip in the text of a driver: `Mesa Gallium driver 26.2.4 for AMD Radeon 780M (radeonsi, …)`.
fn short_name(vendor: &str) -> String {
    let name = vendor.split_once(" for ").map_or(vendor, |(_, n)| n);
    let name = name.split(" (").next().unwrap_or(name).trim();
    if name.is_empty() { "graphics chip".into() } else { name.into() }
}

impl Chip for Vaapi {
    fn api(&self) -> &'static str {
        VAAPI
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn largest(&self) -> (u32, u32) {
        self.largest
    }
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        let Some(p) = self.stream.picture(au)? else { return Ok(None) };
        self.prepare(&p)?;
        let Some(s) = &self.session else { return Err("no memory for the pictures".into()) };
        self.render(s, &p, au)?;
        Ok(Some((p.sps.visible, self.read(s, &p)?)))
    }
    fn reset(&mut self) -> Result<(), String> {
        self.stream = Stream::default();
        Ok(())
    }
}
