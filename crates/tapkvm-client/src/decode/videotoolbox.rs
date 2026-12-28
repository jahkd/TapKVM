//! The video hardware of a Mac through VideoToolbox, a part of macOS.
//!
//! Nothing here is linked: the functions come in a table ([`Api`]), and the program of
//! a Mac looks them up when it opens the decoder (`videotoolbox_sys.rs`). A macOS
//! without one of them gives an error, and the app decodes in software. The tests fill
//! the table with stand-ins, so this file also runs on other systems.
//!
//! The names, the argument types and the values are those of Apple's headers
//! (CoreFoundation, CoreMedia, CoreVideo, VideoToolbox). All of them are in macOS 11.

use super::worker::{Chip, LARGEST};
use super::{Size, VIDEO_TOOLBOX};
use std::ffi::{CStr, c_int, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Mutex, PoisonError};
use tapkvm_proto::h264;

/// A CoreFoundation object: counted references, `CFRelease` gives one back.
pub type Ref = *const c_void;

/// `CMTime`. It is not read here, but it is an argument of the callback.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
pub struct Time {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

/// `VTDecompressionOutputCallback`: the value of the session, the value of the picture,
/// the status, the flags, the picture, its time and its length.
pub type Callback = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, u32, Ref, Time, Time);

/// `VTDecompressionOutputCallbackRecord`.
#[repr(C)]
pub struct CallbackRecord {
    pub callback: Callback,
    pub value: *mut c_void,
}

/// Finds a function or a constant by its name.
pub type Find<'a> = &'a dyn Fn(&CStr) -> Option<NonNull<c_void>>;

macro_rules! api {
    ($($name:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)* [$($constant:ident = $constant_symbol:literal;)*]) => {
        /// The functions and constants of macOS that this file uses.
        pub struct Api {
            $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            $(pub $constant: NonNull<c_void>,)*
        }

        impl Api {
            /// # Safety
            /// `find` must give the functions and constants of macOS (or stand-ins) with these names and types.
            pub unsafe fn load(find: Find) -> Result<Self, String> {
                let get = |name: &CStr| find(name).ok_or_else(|| format!("this macOS has no {}", name.to_string_lossy()));
                Ok(Self {
                    // SAFETY: the caller says that the function with this name has this type.
                    $($name: unsafe { std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(get($symbol)?) },)*
                    $($constant: get($constant_symbol)?,)*
                })
            }
        }
    };
}

api! {
    pool_push = c"objc_autoreleasePoolPush": fn() -> *mut c_void;
    pool_pop = c"objc_autoreleasePoolPop": fn(*mut c_void);
    retain = c"CFRetain": fn(Ref) -> Ref;
    release = c"CFRelease": fn(Ref);
    number = c"CFNumberCreate": fn(Ref, isize, *const c_void) -> Ref;
    dictionary = c"CFDictionaryCreate": fn(Ref, *const Ref, *const Ref, isize, *const c_void, *const c_void) -> Ref;
    format = c"CMVideoFormatDescriptionCreateFromH264ParameterSets": fn(Ref, usize, *const *const u8, *const usize, c_int, *mut Ref) -> i32;
    block = c"CMBlockBufferCreateWithMemoryBlock": fn(Ref, *mut c_void, usize, Ref, *const c_void, usize, usize, u32, *mut Ref) -> i32;
    block_fill = c"CMBlockBufferReplaceDataBytes": fn(*const c_void, Ref, usize, usize) -> i32;
    sample = c"CMSampleBufferCreateReady": fn(Ref, Ref, Ref, isize, isize, *const c_void, isize, *const usize, *mut Ref) -> i32;
    session = c"VTDecompressionSessionCreate": fn(Ref, Ref, Ref, Ref, *const CallbackRecord, *mut Ref) -> i32;
    decode = c"VTDecompressionSessionDecodeFrame": fn(Ref, Ref, u32, *mut c_void, *mut u32) -> i32;
    wait = c"VTDecompressionSessionWaitForAsynchronousFrames": fn(Ref) -> i32;
    invalidate = c"VTDecompressionSessionInvalidate": fn(Ref);
    lock = c"CVPixelBufferLockBaseAddress": fn(Ref, u64) -> i32;
    unlock = c"CVPixelBufferUnlockBaseAddress": fn(Ref, u64) -> i32;
    pixel_format = c"CVPixelBufferGetPixelFormatType": fn(Ref) -> u32;
    planes = c"CVPixelBufferGetPlaneCount": fn(Ref) -> usize;
    plane_width = c"CVPixelBufferGetWidthOfPlane": fn(Ref, usize) -> usize;
    plane_height = c"CVPixelBufferGetHeightOfPlane": fn(Ref, usize) -> usize;
    plane_stride = c"CVPixelBufferGetBytesPerRowOfPlane": fn(Ref, usize) -> usize;
    plane_data = c"CVPixelBufferGetBaseAddressOfPlane": fn(Ref, usize) -> *mut c_void;
    [
    // These two are used by their address, the others hold an object.
    key_callbacks = c"kCFTypeDictionaryKeyCallBacks";
    value_callbacks = c"kCFTypeDictionaryValueCallBacks";
    yes = c"kCFBooleanTrue";
    pixel_format_key = c"kCVPixelBufferPixelFormatTypeKey";
    hardware_key = c"kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder";
    ]
}

/// NV12 with limited range (`420v`) and with full range (`420f`).
const NV12: u32 = u32::from_be_bytes(*b"420v");
const NV12_FULL: u32 = u32::from_be_bytes(*b"420f");
/// `kCFNumberSInt32Type`, `kCMBlockBufferAssureMemoryNowFlag`, `kCVPixelBufferLock_ReadOnly`.
const NUMBER_I32: isize = 3;
const MEMORY_NOW: u32 = 1;
const READ_ONLY: u64 = 1;
/// The most parameter sets that H.264 allows.
const MOST_SPS: usize = 32;
const MOST_PPS: usize = 256;

/// An object that this file must give back.
struct Object(&'static Api, Ref);

impl Object {
    /// From a function that writes the object to its last argument.
    fn made(api: &'static Api, what: &str, make: impl FnOnce(*mut Ref) -> i32) -> Result<Self, String> {
        let mut r = null();
        let status = make(&mut r);
        // An object that comes with an error is given back too.
        Self::some(api, r).filter(|_| status == 0).ok_or_else(|| format!("VideoToolbox: {what}: error {status}"))
    }
    fn some(api: &'static Api, r: Ref) -> Option<Self> {
        // Not `then_some`: it makes the object first, and gives back an object that is not there.
        if r.is_null() { None } else { Some(Self(api, r)) }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: a valid object, of which this value has one reference.
        unsafe { (self.0.release)(self.1) }
    }
}

/// What the callback got for the access unit.
#[derive(Default)]
struct Got {
    status: i32,
    picture: Option<Object>,
}

struct Slot(&'static Api, Mutex<Got>);

/// VideoToolbox gives a picture. It can come from another thread.
unsafe extern "C" fn on_picture(slot: *mut c_void, _: *mut c_void, status: i32, _: u32, picture: Ref, _: Time, _: Time) {
    // SAFETY: the pointer is the slot of the session, which lives longer than the session.
    let slot = unsafe { &*slot.cast::<Slot>() };
    // SAFETY: a picture is a valid object during this call. The reference keeps it longer.
    let picture = (!picture.is_null()).then(|| Object(slot.0, unsafe { (slot.0.retain)(picture) }));
    *slot.1.lock().unwrap_or_else(PoisonError::into_inner) = Got { status, picture };
}

/// A decoder for one set of parameters.
struct Session {
    session: Object,
    format: Object,
    slot: Box<Slot>,
}

impl Session {
    fn new(api: &'static Api, sets: &Sets, only_hardware: bool) -> Result<Self, String> {
        let all = || sets.sps.iter().chain(&sets.pps);
        let (data, sizes): (Vec<_>, Vec<_>) = all().map(|s| (s.as_ptr(), s.len())).unzip();
        // SAFETY (this function): the arguments are valid during the calls, the counts are those of the
        // lists, and the objects that the calls keep get a reference of their own.
        let format =
            Object::made(api, "the format", |out| unsafe { (api.format)(null(), data.len(), data.as_ptr(), sizes.as_ptr(), 4, out) })?;
        let pixels = if sets.full_range { NV12_FULL } else { NV12 } as i32;
        let number = Object::some(api, unsafe { (api.number)(null(), NUMBER_I32, (&raw const pixels).cast()) }).ok_or("no memory")?;
        let held = |c: NonNull<c_void>| unsafe { *c.cast::<Ref>().as_ptr() };
        let dictionary = |key: Ref, value: Ref| {
            let (k, v) = (api.key_callbacks.as_ptr(), api.value_callbacks.as_ptr());
            Object::some(api, unsafe { (api.dictionary)(null(), &key, &value, 1, k, v) }).ok_or("no memory")
        };
        let output = dictionary(held(api.pixel_format_key), number.1)?;
        let hardware = if only_hardware { Some(dictionary(held(api.hardware_key), held(api.yes))?) } else { None };
        let slot = Box::new(Slot(api, Mutex::default()));
        let call = CallbackRecord { callback: on_picture, value: (&raw const *slot).cast_mut().cast() };
        let session = Object::made(api, "no hardware decoder for this video", |out| unsafe {
            (api.session)(null(), format.1, hardware.as_ref().map_or(null(), |h| h.1), output.1, &call, out)
        })?;
        Ok(Self { session, format, slot })
    }

    /// One picture with its slices, each with its length in front.
    fn decode(&self, slices: &[u8]) -> Result<Option<Object>, String> {
        let (api, len) = (self.slot.0, slices.len());
        // SAFETY (this function): the arguments are valid during the calls. The block has its own copy of `slices`.
        let block =
            Object::made(api, "memory", |out| unsafe { (api.block)(null(), null_mut(), len, null(), null(), 0, len, MEMORY_NOW, out) })?;
        let status = unsafe { (api.block_fill)(slices.as_ptr().cast(), block.1, 0, len) };
        if status != 0 {
            return Err(format!("VideoToolbox: memory: error {status}"));
        }
        let sample =
            Object::made(api, "the sample", |out| unsafe { (api.sample)(null(), block.1, self.format.1, 1, 0, null(), 1, &len, out) })?;
        // No flags: the decoder gives the picture before it returns. Some decoders use
        // their own threads all the same, so wait before the slot is read.
        let status = unsafe { (api.decode)(self.session.1, sample.1, 0, null_mut(), null_mut()) };
        let waited = unsafe { (api.wait)(self.session.1) };
        let got = std::mem::take(&mut *self.slot.1.lock().unwrap_or_else(PoisonError::into_inner));
        match [status, got.status, waited].into_iter().find(|s| *s != 0) {
            Some(s) => Err(format!("VideoToolbox: error {s}")),
            None => Ok(got.picture),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session is valid. After this call it does not use the slot any more.
        unsafe { (self.slot.0.invalidate)(self.session.1) }
    }
}

/// The parameter sets of a stream.
#[derive(Default, Clone, PartialEq)]
struct Sets {
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    full_range: bool,
}

/// The parameter sets of an access unit, and its slices as VideoToolbox reads them: with the
/// length in place of a start code. Other units (delimiters, extra information) are left out.
fn split(au: &[u8]) -> Result<(Sets, Vec<u8>), String> {
    let mut sets = Sets { full_range: h264::info(au).is_some_and(|i| i.colours.full), ..Default::default() };
    let mut slices = Vec::with_capacity(au.len() + 64);
    for unit in h264::nals(au).map(|r| &au[r]) {
        let (list, most) = match unit.first().map(|b| b & 31) {
            Some(1..=5) => {
                slices.extend_from_slice(&u32::try_from(unit.len()).map_err(|e| e.to_string())?.to_be_bytes());
                slices.extend_from_slice(unit);
                continue;
            }
            Some(7) => (&mut sets.sps, MOST_SPS),
            Some(8) => (&mut sets.pps, MOST_PPS),
            _ => continue,
        };
        if !list.iter().any(|s| s == unit) {
            if list.len() == most {
                return Err("too many parameter sets".into());
            }
            list.push(unit.to_vec());
        }
    }
    Ok((sets, slices))
}

pub struct VideoToolbox {
    api: &'static Api,
    name: String,
    only_hardware: bool,
    sets: Sets,
    /// The visible size that the stream gives.
    size: Option<Size>,
    session: Option<Session>,
}

impl VideoToolbox {
    /// `only_hardware`: VideoToolbox also has a software decoder, which the app does not use.
    pub fn new(api: &'static Api, name: String, only_hardware: bool) -> Self {
        Self { api, name, only_hardware, sets: Sets::default(), size: None, session: None }
    }

    fn picture(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        let (mut sets, slices) = split(au)?;
        if !sets.sps.is_empty() || !sets.pps.is_empty() {
            // A stream can send one of the two alone: the other one stays.
            if sets.sps.is_empty() {
                (sets.sps, sets.full_range) = (self.sets.sps.clone(), self.sets.full_range);
            } else {
                self.size = h264::info(au).map(|i| (i.width as usize, i.height as usize));
            }
            if sets.pps.is_empty() {
                sets.pps = self.sets.pps.clone();
            }
            if sets != self.sets {
                self.session = None;
                self.sets = sets;
            }
        }
        if slices.is_empty() {
            return Ok(None);
        }
        let session = match &mut self.session {
            Some(s) => s,
            None if self.sets.sps.is_empty() || self.sets.pps.is_empty() => return Err("a picture before its parameter sets".into()),
            None => self.session.insert(Session::new(self.api, &self.sets, self.only_hardware)?),
        };
        let Some(picture) = session.decode(&slices)? else { return Ok(None) };
        copy(self.api, &picture, self.size).map(Some)
    }
}

/// The rows of a picture without the space between them. `visible`: the size that the
/// stream gives. The picture can have more rows, because H.264 has blocks of 16.
fn copy(api: &Api, picture: &Object, visible: Option<Size>) -> Result<(Size, Vec<u8>), String> {
    let p = picture.1;
    // SAFETY (this function): `p` is a valid picture. Its rows are read only while it is locked,
    // inside the sizes that it gives.
    let format = unsafe { (api.pixel_format)(p) };
    if ![NV12, NV12_FULL].contains(&format) || unsafe { (api.planes)(p) } != 2 {
        return Err(format!("a picture of an unknown kind ({format:#x})"));
    }
    let status = unsafe { (api.lock)(p, READ_ONLY) };
    if status != 0 {
        return Err(format!("the picture cannot be read: error {status}"));
    }
    let plane = |n| unsafe { ((api.plane_width)(p, n), (api.plane_height)(p, n), (api.plane_stride)(p, n), (api.plane_data)(p, n)) };
    let ((w, h, luma_stride, luma), (cw, ch, chroma_stride, chroma)) = (plane(0), plane(1));
    let (w, h) = visible.filter(|v| v.0 <= w && v.1 <= h).unwrap_or((w, h));
    let fits = w % 2 == 0 && h % 2 == 0 && w <= LARGEST.0 && h <= LARGEST.1 && cw >= w / 2 && ch >= h / 2;
    let good = fits && luma_stride >= w && chroma_stride >= w && !luma.is_null() && !chroma.is_null();
    let mut nv12 = Vec::with_capacity(if good { w * h * 3 / 2 } else { 0 });
    if good {
        for (data, stride, rows) in [(luma, luma_stride, h), (chroma, chroma_stride, h / 2)] {
            for y in 0..rows {
                nv12.extend_from_slice(unsafe { std::slice::from_raw_parts(data.cast::<u8>().add(y * stride), w) });
            }
        }
    }
    unsafe { (api.unlock)(p, READ_ONLY) };
    if good { Ok(((w, h), nv12)) } else { Err(format!("a picture of a wrong size ({w}×{h})")) }
}

impl Chip for VideoToolbox {
    fn api(&self) -> &'static str {
        VIDEO_TOOLBOX
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn largest(&self) -> (u32, u32) {
        (LARGEST.0 as u32, LARGEST.1 as u32)
    }
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        // macOS puts some objects in a pool. This process has no event loop that empties it.
        // SAFETY: the pool that is made here is emptied here, on the same thread.
        let pool = unsafe { (self.api.pool_push)() };
        let got = self.picture(au);
        unsafe { (self.api.pool_pop)(pool) };
        got
    }
    fn reset(&mut self) -> Result<(), String> {
        (self.session, self.sets, self.size) = (None, Sets::default(), None);
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/videotoolbox.rs"]
pub mod tests;
