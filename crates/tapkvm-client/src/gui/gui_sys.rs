//! The parts of the window that need a real screen and sound device (D124):
//! opening the native window, and the sound output stream. Everything they
//! call is in `gui.rs` and tested there; this file only connects it to
//! eframe and cpal.

use super::{AudioControl, TapKvmApp, fill_f32, fill_i16, window_icon};
use crate::config::ServerEntry;
use eframe::egui;
use std::sync::{Arc, Mutex};

impl eframe::App for TapKvmApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl TapKvmApp {
    pub fn new(cc: &eframe::CreationContext<'_>, autoconnect: Option<ServerEntry>) -> Self {
        Self::start(&cc.egui_ctx, autoconnect)
    }
}

/// An open sound output: the stream, its rate and channels, and the jitter
/// buffer it plays from.
pub(super) struct Output {
    pub stream: cpal::Stream,
    pub rate: u32,
    pub channels: usize,
    pub jit: Arc<Mutex<crate::audio_out::Jitter>>,
}

/// Open the default sound device (`None`: no device, or none that works).
pub(super) fn open_output(ctl: Arc<AudioControl>) -> Option<Output> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let Some(dev) = host.default_output_device() else {
        tracing::warn!("no audio output device, so the client plays video only");
        return None;
    };
    let sc = dev.default_output_config().ok()?;
    let fmt = sc.sample_format();
    let cfg: cpal::StreamConfig = sc.config();
    let (rate, channels) = (cfg.sample_rate, cfg.channels as usize);
    let jit = Arc::new(Mutex::new(crate::audio_out::Jitter::new(rate, channels)));
    let j2 = jit.clone();
    let err = |e| tracing::warn!("audio output error: {e}");
    let stream = match fmt {
        cpal::SampleFormat::F32 => {
            dev.build_output_stream::<f32, _, _>(cfg, move |out: &mut [f32], _| fill_f32(&j2, ctl.gain(), out), err, None)
        }
        cpal::SampleFormat::I16 => {
            let mut tmp: Vec<f32> = Vec::new();
            dev.build_output_stream::<i16, _, _>(cfg, move |out: &mut [i16], _| fill_i16(&j2, ctl.gain(), &mut tmp, out), err, None)
        }
        other => {
            tracing::warn!("unsupported audio sample format {other:?}, so the client plays video only");
            return None;
        }
    };
    match stream {
        Ok(s) => {
            let _ = s.play();
            Some(Output { stream: s, rate, channels, jit })
        }
        Err(e) => {
            tracing::warn!("cannot open audio output: {e}");
            None
        }
    }
}

/// Start the GUI. `autoconnect` jumps straight to playback.
pub fn run(autoconnect: Option<ServerEntry>, fullscreen: bool) -> anyhow::Result<()> {
    // Debug builds: `TAPKVM_UI_SHOTS=<folder>` saves a picture of every screen instead (gui/shots.rs).
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("TAPKVM_UI_SHOTS") {
        return super::shots_sys::run(dir.into());
    }
    let opts = eframe::NativeOptions {
        viewport: {
            let v = egui::ViewportBuilder::default()
                .with_title("TapKVM")
                .with_app_id("tapkvm")
                .with_inner_size([1280.0, 760.0])
                .with_fullscreen(fullscreen);
            match window_icon() {
                Some(i) => v.with_icon(std::sync::Arc::new(i)),
                None => v,
            }
        },
        renderer: match super::pick_drawing(std::env::var("TAPKVM_RENDERER").ok().as_deref(), wgpu_finds_a_gpu) {
            super::Drawing::Wgpu => eframe::Renderer::Wgpu,
            super::Drawing::Glow => eframe::Renderer::Glow,
        },
        ..Default::default()
    };
    eframe::run_native(
        "TapKVM",
        opts,
        Box::new(move |cc| {
            let mut app = TapKvmApp::new(cc, autoconnect);
            // Started in fullscreen (`play --fullscreen`, the full-screen screen):
            // the window knows it, so the bar works and is shown first (D133).
            if fullscreen {
                app.set_fullscreen(true, &cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI failed: {e}"))
}

/// Does wgpu see a real graphics chip (not only a software renderer such as
/// llvmpipe)? None: it couldn't be asked.
fn wgpu_finds_a_gpu() -> Option<bool> {
    use eframe::wgpu;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let rt = tokio::runtime::Builder::new_current_thread().build().ok()?;
    let adapters = rt.block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    for a in &adapters {
        let i = a.get_info();
        tracing::debug!("graphics: {} ({:?}, {:?})", i.name, i.backend, i.device_type);
    }
    Some(adapters.iter().any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu))
}
