//! The video hardware through the decoder that is a part of Windows (Media Foundation with
//! Direct3D 11). It works with the graphics drivers that have no Vulkan Video, for example those
//! of Intel chips of the 6th generation and AMD chips of the same time. No logic here: only the
//! calls that need a real chip.
//!
//! The functions of `mfplat.dll` are looked up when this runs. An edition of Windows without the
//! media features does not have that file, and the app must start there too.

use super::rows::packed;
use super::worker::{Chip, LARGEST};
use super::{D3D11, Size};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, Interface, PCSTR, Result, s, w};

/// `MFCreateSample` and `MFCreateMediaType`.
type Make = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
/// `MFCreateMemoryBuffer`.
type MakeBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
/// `MFCreateDXGIDeviceManager`.
type MakeManager = unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT;
/// `MFStartup`.
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;

/// The functions of Media Foundation that this file uses.
struct Api {
    sample: Make,
    media_type: Make,
    buffer: MakeBuffer,
    manager: MakeManager,
}

impl Api {
    fn load() -> std::result::Result<Self, String> {
        // SAFETY: the name is a constant that ends with zero. Only the folder of Windows is searched.
        let lib = unsafe { LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|_| "this Windows has no media features (Media Feature Pack)".to_string())?;
        let find = |name: PCSTR| {
            // SAFETY: the library stays loaded until the process ends, and the name ends with zero.
            unsafe { GetProcAddress(lib, name) }.ok_or_else(|| "a function of Media Foundation is missing".to_string())
        };
        // SAFETY: the types are those of the functions with these names in the headers of Windows.
        unsafe {
            let startup: Startup = std::mem::transmute(find(s!("MFStartup"))?);
            startup(MF_VERSION, MFSTARTUP_LITE).ok().map_err(|e| e.message())?;
            Ok(Self {
                sample: std::mem::transmute::<unsafe extern "system" fn() -> isize, Make>(find(s!("MFCreateSample"))?),
                media_type: std::mem::transmute::<unsafe extern "system" fn() -> isize, Make>(find(s!("MFCreateMediaType"))?),
                buffer: std::mem::transmute::<unsafe extern "system" fn() -> isize, MakeBuffer>(find(s!("MFCreateMemoryBuffer"))?),
                manager: std::mem::transmute::<unsafe extern "system" fn() -> isize, MakeManager>(find(s!("MFCreateDXGIDeviceManager"))?),
            })
        }
    }
}

/// The object that `make` gives.
///
/// # Safety
/// `make` must give an object of the type `T`, with one reference for the caller.
unsafe fn made<T: Interface>(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T> {
    let mut p = null_mut();
    make(&mut p).ok()?;
    // SAFETY: the function gave an object of this type, as the caller says.
    unsafe { T::from_raw_borrowed(&p) }.map(|_| ()).ok_or(MF_E_UNEXPECTED)?;
    // SAFETY: the same, and the pointer is not null.
    Ok(unsafe { T::from_raw(p) })
}

struct D3d11 {
    api: Api,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    manager: IMFDXGIDeviceManager,
    decoder: IMFTransform,
    /// The picture of the chip, where the processor can read it.
    copy: Option<(ID3D11Texture2D, (u32, u32))>,
    /// The number of the access unit, as its time.
    time: i64,
    name: String,
    largest: (u32, u32),
}

/// The graphics chip after the first `pass_over` that decode H.264. The one with the most memory of its own comes first.
pub fn open(pass_over: usize) -> Option<std::result::Result<Box<dyn Chip>, String>> {
    let all = match chips() {
        Ok(c) => c,
        Err(e) => return (pass_over == 0).then(|| Err(e.message())),
    };
    let chip = all.into_iter().nth(pass_over)?;
    let name = chip.name.clone();
    Some(D3d11::new(chip).map(|d| Box::new(d) as Box<dyn Chip>).map_err(|e| format!("{name}: {e}")))
}

/// A graphics chip whose driver decodes H.264 into NV12.
struct Found {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    name: String,
    memory: usize,
    largest: (u32, u32),
}

fn chips() -> Result<Vec<Found>> {
    // SAFETY: plain calls. Each object keeps its own reference.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let mut all: Vec<Found> = (0..)
        // SAFETY: as above. The end of the list is an error.
        .map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok())
        .filter_map(|a| found(&a).ok().flatten())
        .collect();
    all.sort_by_key(|c| std::cmp::Reverse(c.memory));
    Ok(all)
}

fn found(adapter: &IDXGIAdapter1) -> Result<Option<Found>> {
    // SAFETY: each pointer is to a value on this stack, and each object lives until the end of the function.
    unsafe {
        let about = adapter.GetDesc1()?;
        if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            return Ok(None);
        }
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (Some(device), Some(context)) = (device, context) else { return Ok(None) };
        // The decoder of Windows uses the device in threads of its own.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let video: ID3D11VideoDevice = device.cast()?;
        let h264: GUID = D3D11_DECODER_PROFILE_H264_VLD_NOFGT;
        if !video.CheckVideoDecoderFormat(&h264, DXGI_FORMAT_NV12)?.as_bool() {
            return Ok(None);
        }
        let plays = |(w, h): (u32, u32)| {
            let size = D3D11_VIDEO_DECODER_DESC { Guid: h264, SampleWidth: w, SampleHeight: h, OutputFormat: DXGI_FORMAT_NV12 };
            video.GetVideoDecoderConfigCount(&size).is_ok_and(|n| n > 0)
        };
        let most = (LARGEST.0 as u32, LARGEST.1 as u32);
        let Some(largest) = [most, (3840, 2160), (2560, 1440), (1920, 1200), (1920, 1088)].into_iter().find(|s| plays(*s)) else {
            return Ok(None);
        };
        let end = about.Description.iter().position(|c| *c == 0).unwrap_or(about.Description.len());
        let name = String::from_utf16_lossy(&about.Description[..end]).trim().to_string();
        Ok(Some(Found { device, context, name, memory: about.DedicatedVideoMemory, largest }))
    }
}

impl D3d11 {
    fn new(chip: Found) -> std::result::Result<Self, String> {
        let text = |e: windows::core::Error| format!("{} ({:#010x})", e.message().trim(), e.code().0);
        // SAFETY: the first call of this process for COM. A second one does no harm.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().map_err(text)?;
        let api = Api::load()?;
        let mut token = 0;
        // SAFETY: the function gives an object of this type, and the token is on this stack.
        let manager: IMFDXGIDeviceManager = unsafe { made(|p| (api.manager)(&mut token, p)) }.map_err(text)?;
        // SAFETY: the token is that of this manager.
        unsafe { manager.ResetDevice(&chip.device, token) }.map_err(text)?;
        let decoder = new_decoder(&api, &manager).map_err(text)?;
        let Found { device, context, name, largest, .. } = chip;
        Ok(Self { api, device, context, manager, decoder, copy: None, time: 0, name, largest })
    }

    fn picture_of(&mut self, au: &[u8]) -> std::result::Result<Option<(Size, Vec<u8>)>, windows::core::Error> {
        let len = u32::try_from(au.len())?;
        // SAFETY: the functions give objects of these types. The buffer has room for `len` bytes, and
        // it is unlocked before the decoder gets it.
        let sample: IMFSample = unsafe {
            let buffer: IMFMediaBuffer = made(|p| (self.api.buffer)(len, p))?;
            let mut to = null_mut();
            buffer.Lock(&mut to, None, None)?;
            std::ptr::copy_nonoverlapping(au.as_ptr(), to, au.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(len)?;
            let sample: IMFSample = made(|p| (self.api.sample)(p))?;
            sample.AddBuffer(&buffer)?;
            // In units of 100 ns. Only the order counts.
            sample.SetSampleTime(self.time)?;
            sample.SetSampleDuration(1)?;
            sample
        };
        self.time += 1;
        let mut newest = None;
        // SAFETY: the decoder and the sample are alive.
        match unsafe { self.decoder.ProcessInput(0, &sample, 0) } {
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                newest = self.take()?;
                // SAFETY: as above.
                unsafe { self.decoder.ProcessInput(0, &sample, 0) }?;
            }
            r => r?,
        }
        Ok(self.take()?.or(newest))
    }

    /// The newest picture that is ready.
    fn take(&mut self) -> Result<Option<(Size, Vec<u8>)>> {
        let mut newest = None;
        loop {
            let mut out = [MFT_OUTPUT_DATA_BUFFER::default()];
            let mut status = 0;
            // SAFETY: with Direct3D, the decoder gives its own sample, so `pSample` is empty here.
            let got = unsafe { self.decoder.ProcessOutput(0, &mut out, &mut status) };
            let [out] = out;
            let sample = ManuallyDrop::into_inner(out.pSample);
            drop(ManuallyDrop::into_inner(out.pEvents));
            match got {
                Ok(()) => newest = sample.or(newest),
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => set_output(&self.decoder)?,
                Err(e) => return Err(e),
            }
        }
        newest.map(|s| self.read(&s)).transpose()
    }

    /// The visible part of the picture, from the memory of the chip.
    fn read(&mut self, sample: &IMFSample) -> Result<(Size, Vec<u8>)> {
        let wrong = || windows::core::Error::new(MF_E_INVALIDMEDIATYPE, "a picture of a wrong size");
        // SAFETY: each pointer is to a value on this stack. The texture belongs to the sample, which
        // lives until the end. The mapped memory has `RowPitch` bytes for each row of NV12 (one and a
        // half times the height), and it is not used after `Unmap`.
        unsafe {
            // A picture that is not a texture comes from the software decoder of Windows.
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let texture: ID3D11Texture2D = {
                let mut p = null_mut();
                buffer.GetResource(&ID3D11Texture2D::IID, &mut p)?;
                ID3D11Texture2D::from_raw(p)
            };
            let mut about = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut about);
            let size = (about.Width, about.Height);
            if about.Format != DXGI_FORMAT_NV12 {
                return Err(wrong());
            }
            if self.copy.as_ref().is_none_or(|c| c.1 != size) {
                let how = D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut t = None;
                self.device.CreateTexture2D(&how, None, Some(&mut t))?;
                self.copy = t.map(|t| (t, size));
            }
            let Some((copy, _)) = &self.copy else { return Err(wrong()) };
            self.context.CopySubresourceRegion(copy, 0, 0, 0, 0, &texture, buffer.GetSubresourceIndex()?, None);
            let (at, visible) = visible(&self.decoder)?;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let (pitch, rows) = (m.RowPitch as usize, size.1 as usize);
            let all = std::slice::from_raw_parts(m.pData.cast::<u8>(), pitch * (rows + rows / 2));
            let nv12 = packed(all, pitch, rows, at, visible);
            self.context.Unmap(copy, 0);
            Ok((visible, nv12.ok_or_else(wrong)?))
        }
    }
}

fn new_decoder(api: &Api, manager: &IMFDXGIDeviceManager) -> Result<IMFTransform> {
    // SAFETY: the functions give objects of these types. The manager lives as long as the decoder.
    unsafe {
        let d: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
        // Each picture comes at once, not after the next ones.
        d.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
        d.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
        let input: IMFMediaType = made(|p| (api.media_type)(p))?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        d.SetInputType(0, &input, 0)?;
        set_output(&d)?;
        d.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        d.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(d)
    }
}

/// NV12, in the size that the stream has now. An error: the chip does not do it.
fn set_output(d: &IMFTransform) -> Result<()> {
    // SAFETY: plain calls on a decoder that is alive.
    unsafe {
        let mut i = 0;
        loop {
            let t = d.GetOutputAvailableType(0, i)?;
            if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                d.SetOutputType(0, &t, 0)?;
                break;
            }
            i += 1;
        }
        // Without Direct3D, the decoder wants memory from the app, and it decodes in software.
        if d.GetOutputStreamInfo(0)?.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
            return Err(windows::core::Error::new(MF_E_UNSUPPORTED_D3D_TYPE, "Windows does not use the chip for this video"));
        }
        Ok(())
    }
}

/// Where the visible part of a picture starts, and its size.
fn visible(d: &IMFTransform) -> Result<((usize, usize), Size)> {
    // SAFETY: the area is a plain structure of numbers, and its size is right.
    unsafe {
        let t = d.GetOutputCurrentType(0)?;
        let mut area = MFVideoArea::default();
        let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), size_of::<MFVideoArea>());
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
            let n = |v: i32| usize::try_from(v).unwrap_or(0);
            return Ok(((n(area.OffsetX.value.into()), n(area.OffsetY.value.into())), (n(area.Area.cx), n(area.Area.cy))));
        }
        let both = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        Ok(((0, 0), ((both >> 32) as usize, both as u32 as usize)))
    }
}

impl Chip for D3d11 {
    fn api(&self) -> &'static str {
        D3D11
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn largest(&self) -> (u32, u32) {
        self.largest
    }
    fn decode(&mut self, au: &[u8]) -> std::result::Result<Option<(Size, Vec<u8>)>, String> {
        self.picture_of(au).map_err(|e| format!("{} ({:#010x})", e.message().trim(), e.code().0))
    }
    fn reset(&mut self) -> std::result::Result<(), String> {
        self.decoder = new_decoder(&self.api, &self.manager).map_err(|e| e.message())?;
        Ok(())
    }
}
