//! The "No HDMI signal" picture for Remote Desktop and VNC (D129).
//!
//! Those apps show a blank window while the source sends nothing; the admin
//! page and the viewer say "no signal". The notice is drawn once per size,
//! encoded as one H.264 keyframe and handed to a session as if it were a
//! frame from the encoder, so it takes the same path as real video: unchanged
//! to apps with H.264, decoded to a still picture for the others.

use crate::hub::Media;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// No video for this long: show the notice.
pub const AFTER: Duration = Duration::from_secs(3);
/// How often a session looks (and repeats the notice for an app that missed it).
pub const EVERY: Duration = Duration::from_secs(2);

const LINES: [&str; 2] = ["NO HDMI SIGNAL", "CHECK THE SOURCE AND ITS CABLE"];
const BACK: [u8; 3] = [16, 24, 40];
const INK: [u8; 3] = [235, 235, 235];

/// 5×7 capital letters, one row per byte, bit 4 = left.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        'D' => [0x1e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1e],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
        'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        'H' => [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0c],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0a],
        'X' => [0x11, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1f],
        _ => [0; 7],
    }
}

/// The notice as 3 bytes a pixel (red, green, blue). Text that doesn't fit is cut off, never out of bounds.
pub fn rgb(w: usize, h: usize) -> Vec<u8> {
    let mut px = Vec::with_capacity(w * h * 3);
    for _ in 0..w * h {
        px.extend_from_slice(&BACK);
    }
    let big = (w / 200).max(2);
    let scales = [big, (big / 2).max(1)];
    let heights: usize = scales.iter().map(|s| s * 7).sum::<usize>() + big * 4;
    let mut top = h.saturating_sub(heights) / 2;
    for (line, s) in LINES.iter().zip(scales) {
        let width = line.len() * 6 * s;
        let left = w.saturating_sub(width) / 2;
        for (i, c) in line.chars().enumerate() {
            for (row, bits) in glyph(c).iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) == 0 {
                        continue;
                    }
                    for dy in 0..s {
                        for dx in 0..s {
                            let (x, y) = (left + (i * 6 + col) * s + dx, top + row * s + dy);
                            if x < w && y < h {
                                px[(y * w + x) * 3..][..3].copy_from_slice(&INK);
                            }
                        }
                    }
                }
            }
        }
        top += s * 7 + big * 4;
    }
    px
}

/// The notice as one H.264 keyframe in the hub's frame format, made once per
/// size. `None` for sizes H.264 can't carry (odd, tiny) or if encoding fails.
pub fn frame(w: u16, h: u16) -> Option<Arc<Media>> {
    type Made = HashMap<(u16, u16), Option<Arc<Media>>>;
    static MADE: Mutex<Option<Made>> = Mutex::new(None);
    let mut made = MADE.lock().unwrap();
    made.get_or_insert_with(HashMap::new).entry((w, h)).or_insert_with(|| encode(w, h)).clone()
}

fn encode(w: u16, h: u16) -> Option<Arc<Media>> {
    if w < 16 || h < 16 || !w.is_multiple_of(2) || !h.is_multiple_of(2) {
        return None;
    }
    let (uw, uh) = (usize::from(w), usize::from(h));
    let yuv = openh264::formats::YUVBuffer::from_rgb_source(openh264::formats::RgbSliceU8::new(&rgb(uw, uh), (uw, uh)));
    let h264 = openh264::encoder::Encoder::new().ok()?.encode(&yuv).ok()?.to_vec();
    if h264.is_empty() {
        return None;
    }
    let hdr = tapkvm_proto::FrameHeader {
        kind: tapkvm_proto::MediaKind::Video,
        flags: tapkvm_proto::flags::KEYFRAME | tapkvm_proto::flags::HAS_CONFIG | tapkvm_proto::flags::DISCONTINUITY,
        generation: 0,
        pts_us: 0,
    };
    Some(Arc::new(Media { kind: tapkvm_proto::MediaKind::Video, keyframe: true, pts_us: 0, msg: hdr.encode(&h264).into() }))
}

/// [`frame`] off the async threads (the first call for a size encodes).
pub async fn frame_async(w: u16, h: u16) -> Option<Arc<Media>> {
    tokio::task::spawn_blocking(move || frame(w, h)).await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_is_drawn_in_the_middle() {
        let (w, h) = (1280, 720);
        let px = rgb(w, h);
        assert_eq!(px.len(), w * h * 3);
        let ink = |x: usize, y: usize| px[(y * w + x) * 3..][..3] == INK;
        let count = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| ink(x, y)).count();
        assert!(count > 5_000 && count < w * h / 10, "{count}");
        // Nothing near the edges; something in the middle band.
        assert!((0..w).all(|x| !ink(x, 10) && !ink(x, h - 10)));
        assert!((0..w).any(|x| ink(x, h / 2 - 30)));
        // Tiny and odd sizes are cut off, not a crash.
        assert_eq!(rgb(31, 9).len(), 31 * 9 * 3);
        assert_eq!(rgb(0, 0).len(), 0);
        // Every letter of the text has a glyph.
        for c in LINES.iter().flat_map(|l| l.chars()).filter(|c| *c != ' ') {
            assert_ne!(glyph(c), [0; 7], "{c}");
        }
    }

    #[test]
    fn the_notice_is_a_keyframe_any_decoder_can_start_from() {
        use openh264::formats::YUVSource;
        let m = frame(320, 180).expect("encodes");
        assert!(m.keyframe);
        assert!(Arc::ptr_eq(&m, &frame(320, 180).unwrap()), "made once per size");
        let (hdr, h264) = tapkvm_proto::FrameHeader::decode(&m.msg).unwrap();
        assert_ne!(hdr.flags & tapkvm_proto::flags::HAS_CONFIG, 0);
        let mut dec = openh264::decoder::Decoder::new().unwrap();
        let yuv = dec.decode(h264).unwrap().expect("a picture from the first frame");
        assert_eq!(yuv.dimensions(), (320, 180));
        let mut out = vec![0u8; 320 * 180 * 4];
        yuv.write_rgba8(&mut out);
        // Dark background in a corner, light text somewhere.
        assert!(out[0] < 60 && out[2] < 90, "{:?}", &out[..4]);
        assert!(out.chunks(4).any(|p| p[0] > 180 && p[1] > 180 && p[2] > 180));
        assert!(frame(321, 180).is_none() && frame(8, 8).is_none());
    }
}
