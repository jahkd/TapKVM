//! The sound device and the Opus decoder of Android (AAudio and MediaCodec, through the `ndk` crate). The rules are in sound.rs.
//! This file only makes the calls, thus it has no tests on a PC (docs/TESTING.md).

use ndk::audio::{AudioCallbackResult, AudioContentType, AudioDirection, AudioFormat, AudioSharingMode, AudioStreamBuilder, AudioUsage};
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tapkvm_mobile::sound::{Decoder, Device, Phone};
use tapkvm_proto::audio_out::Jitter;

pub struct Android;

impl Phone for Android {
    fn device(&self) -> Result<Device, String> {
        device()
    }
    fn decoder(&self) -> Result<Box<dyn Decoder>, String> {
        Ok(Box::new(Opus::open()?))
    }
}

/// The Opus decoder that is part of Android.
struct Opus {
    codec: MediaCodec,
    packets: u64,
}

impl Opus {
    fn open() -> Result<Self, String> {
        let codec = MediaCodec::from_decoder_type("audio/opus").ok_or("no Opus decoder")?;
        let mut f = MediaFormat::new();
        f.set_str("mime", "audio/opus");
        f.set_i32("sample-rate", 48_000);
        f.set_i32("channel-count", 2);
        // The Opus header (RFC 7845): version 1, two channels, nothing to skip, 48 kHz, no gain.
        f.set_buffer("csd-0", b"OpusHead\x01\x02\x00\x00\x80\xbb\x00\x00\x00\x00\x00");
        // The time to skip at the start, and the time to decode before a seek (80 ms), in ns.
        f.set_buffer("csd-1", &0i64.to_ne_bytes());
        f.set_buffer("csd-2", &80_000_000i64.to_ne_bytes());
        codec.configure(&f, None, MediaCodecDirection::Decoder).map_err(|e| format!("configure: {e:?}"))?;
        codec.start().map_err(|e| format!("start: {e:?}"))?;
        Ok(Self { codec, packets: 0 })
    }
}

impl Drop for Opus {
    fn drop(&mut self) {
        let _ = self.codec.stop();
    }
}

impl Decoder for Opus {
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let c = &self.codec;
        match c.dequeue_input_buffer(Duration::from_millis(20)).map_err(|e| format!("input: {e:?}"))? {
            DequeuedInputBufferResult::Buffer(mut b) => {
                let dst = b.buffer_mut().get_mut(..packet.len()).ok_or("a packet is too large")?;
                dst.write_copy_of_slice(packet);
                c.queue_input_buffer(b, 0, packet.len(), self.packets * 20_000, 0).map_err(|e| format!("input: {e:?}"))?;
                self.packets += 1;
            }
            // It is busy: this packet is lost, the sound that is ready is not.
            DequeuedInputBufferResult::TryAgainLater => {}
        }
        let mut wait = Duration::from_millis(5);
        loop {
            match c.dequeue_output_buffer(wait).map_err(|e| format!("output: {e:?}"))? {
                DequeuedOutputBufferInfoResult::Buffer(b) => {
                    let (from, len) = (b.info().offset().max(0) as usize, b.info().size().max(0) as usize);
                    // 16-bit samples, the default of each decoder of Android.
                    let pcm = b.buffer().get(from..from + len).unwrap_or_default();
                    out.extend(pcm.as_chunks::<2>().0.iter().map(|s| f32::from(i16::from_ne_bytes(*s)) / 32_768.0));
                    c.release_output_buffer(b, false).map_err(|e| format!("output: {e:?}"))?;
                    wait = Duration::ZERO;
                }
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(()),
                _ => {}
            }
        }
    }
}

/// Open the speaker or the headphones, as Android selects. The volume keys of the phone set the volume.
fn device() -> Result<Device, String> {
    const RATE: u32 = 48_000;
    let queue = Arc::new(Mutex::new(Jitter::new(RATE, 2)));
    let lost = Arc::new(AtomicBool::new(false));
    let (q, gone) = (queue.clone(), lost.clone());
    let stream = AudioStreamBuilder::new()
        .map_err(|e| e.to_string())?
        .direction(AudioDirection::Output)
        .sharing_mode(AudioSharingMode::Shared)
        .usage(AudioUsage::Media)
        .content_type(AudioContentType::Movie)
        .format(AudioFormat::PCM_Float)
        .channel_count(2)
        .sample_rate(RATE as i32)
        .data_callback(Box::new(move |_, data, frames| {
            let samples = usize::try_from(frames).unwrap_or(0) * 2;
            // SAFETY: AAudio gives a buffer for `frames` frames of two floats, for this call only.
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), samples) };
            q.lock().unwrap_or_else(|e| e.into_inner()).fill(out);
            AudioCallbackResult::Continue
        }))
        .error_callback(Box::new(move |_, _| gone.store(true, Ordering::Relaxed)))
        .open_stream()
        .map_err(|e| e.to_string())?;
    stream.request_start().map_err(|e| e.to_string())?;
    Ok(Device { rate: RATE, queue, lost, handle: Box::new(stream) })
}

/// On a phone or an emulator only: `scripts/build-android.sh --ui-tests`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone::{level, tone};

    #[test]
    fn android_decodes_the_sound_of_the_box() {
        let mut d = Android.decoder().unwrap();
        let mut pcm = vec![];
        let t = std::time::Instant::now();
        for p in tone().iter().chain(&tone()) {
            d.decode(p, &mut pcm).unwrap();
        }
        println!("{:?} for 40 packets, {} frames", t.elapsed(), pcm.len() / 2);
        assert!(pcm.len() / 2 >= 960 * 30, "{} frames", pcm.len() / 2);
        let x = &pcm[960 * 2 * 4..960 * 2 * 14];
        assert!((level(x, 1000.0) - 0.5).abs() < 0.08, "{}", level(x, 1000.0));
        assert!(level(x, 700.0) < 0.02);
    }

    #[test]
    fn a_bad_packet_is_an_error_or_no_sound_but_never_the_end() {
        for bad in [&[][..], &[0xff; 3], &[0x55; 1200], &[0; 60_000]] {
            let mut d = Android.decoder().unwrap();
            let mut pcm = vec![];
            for _ in 0..5 {
                let _ = d.decode(bad, &mut pcm);
            }
            assert!(pcm.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn the_device_plays_what_is_in_the_queue() {
        let d = Android.device().unwrap();
        d.queue.lock().unwrap().push(&vec![0.0; 48_000 * 2 / 5]);
        let full = d.queue.lock().unwrap().level();
        std::thread::sleep(Duration::from_millis(600));
        assert!(d.queue.lock().unwrap().level() < full, "the device takes no sound");
        assert!(!d.lost.load(Ordering::Relaxed));
    }
}
