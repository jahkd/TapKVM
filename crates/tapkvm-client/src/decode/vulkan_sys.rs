//! The graphics chips of this computer through Vulkan Video (crate `gpu-video`). It loads
//! the Vulkan library when it runs. No logic here: only the calls that need a real chip.

use super::Size;
use super::worker::Chip;
use gpu_video::capabilities::DeviceType;
use gpu_video::parameters::{DecoderParameters, VideoDeviceDescriptor};
use gpu_video::{BytesDecoderH264, DecoderEvent, EncodedInputChunk, OutputFrame, RawFrameData, VideoDevice, VideoInstance};
use std::sync::{Arc, Mutex};

type Frames = Arc<Mutex<Vec<(Size, Vec<u8>)>>>;

struct Vulkan {
    device: VideoDevice,
    decoder: BytesDecoderH264,
    frames: Frames,
    name: String,
    largest: (u32, u32),
}

/// The graphics chip after the first `pass_over` that say they decode H.264 High. A graphics card comes first.
pub fn open(pass_over: usize) -> Option<Result<Box<dyn Chip>, String>> {
    let instance = match VideoInstance::new(&Default::default()) {
        Ok(i) => i,
        Err(e) => return (pass_over == 0).then(|| Err(e.to_string())),
    };
    let mut chips: Vec<_> = match instance.iter_adapters() {
        Ok(a) => a.filter_map(|a| Some((a.info().decode_capabilities.h264?.high_profile?, a))).collect(),
        Err(e) => return (pass_over == 0).then(|| Err(e.to_string())),
    };
    chips.sort_by_key(|(_, a)| match a.info().device_type {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        _ => 2,
    });
    let (caps, adapter) = chips.into_iter().nth(pass_over)?;
    let name = adapter.info().name.clone();
    let largest = (caps.max_width, caps.max_height);
    Some((|| {
        let device = adapter.create_device(&VideoDeviceDescriptor::default()).map_err(|e| e.to_string())?;
        let frames = Frames::default();
        let decoder = new_decoder(&device, &frames)?;
        Ok(Box::new(Vulkan { device, decoder, frames, name, largest }) as Box<dyn Chip>)
    })())
}

fn new_decoder(device: &VideoDevice, frames: &Frames) -> Result<BytesDecoderH264, String> {
    let frames = frames.clone();
    // Each call waits for its own picture: no delay.
    let how = DecoderParameters { max_in_flight_submissions: 0, ..Default::default() };
    device
        .create_bytes_decoder_h264(how, move |f: OutputFrame<RawFrameData>| {
            if let Ok(mut all) = frames.lock() {
                all.push(((f.data.width as usize, f.data.height as usize), f.data.frame));
            }
        })
        .map_err(|e| e.to_string())
}

impl Chip for Vulkan {
    fn api(&self) -> &'static str {
        super::VULKAN
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn largest(&self) -> (u32, u32) {
        self.largest
    }
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        self.decoder.decode(EncodedInputChunk { data: au, pts: None }).map_err(|e| e.to_string())?;
        // Without this, the picture comes with the next access unit.
        self.decoder.process_event(DecoderEvent::SignalFrameEnd).map_err(|e| e.to_string())?;
        // More than one: only the newest is of use.
        Ok(self.frames.lock().map_err(|e| e.to_string())?.drain(..).next_back())
    }
    fn reset(&mut self) -> Result<(), String> {
        self.decoder = new_decoder(&self.device, &self.frames)?;
        self.frames.lock().map_err(|e| e.to_string())?.clear();
        Ok(())
    }
}
