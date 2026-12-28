//! Real streams for the tests of the apps (feature `test-support`). Made with GStreamer 1.28.2
//! and the encoder options of the server. The two samples without colour data are BT.709
//! pictures (YUY2, as from a capture card) that went through the text of the server for a PC
//! (`uvc va (PC)` and `uvc openh264 (PC)` in its golden file), from `videoconvert` on.

use crate::yuv::Colours;

/// A stream that shows [`PATCHES`], from one keyframe on.
pub struct Sample {
    /// The encoder, and what the stream says about its colours.
    pub name: &'static str,
    pub data: &'static [u8],
    pub size: (usize, usize),
    pub colours: Colours,
}

/// The colours in the source picture: four in the upper half, from left to right, and four in
/// the lower half. They are the right answer for each decoder of each app.
pub const PATCHES: [[u8; 3]; 8] =
    [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255], [0, 0, 0], [128, 128, 128], [200, 120, 40], [40, 90, 200]];

/// The encoder, 8 bits for a colour and the rounding of the converters cost up to this much.
const TOLERANCE: u8 = 6;

const fn sample(name: &'static str, data: &'static [u8], size: (usize, usize), bt709: bool, full: bool) -> Sample {
    Sample { name, data, size, colours: Colours { bt709, full } }
}

/// The two last ones do not come from a box: they are for the rule.
pub const COLOURS: [Sample; 7] = [
    sample("nvh264enc, BT.709", include_bytes!("samples/colours-nvenc-709.h264"), (1920, 1080), true, false),
    sample("x264enc, BT.709", include_bytes!("samples/colours-x264-709.h264"), (1920, 1080), true, false),
    sample("vah264enc, no colour data", include_bytes!("samples/colours-va-none.h264"), (1920, 1080), false, false),
    sample("openh264enc, no colour data", include_bytes!("samples/colours-openh264-none.h264"), (1280, 720), false, false),
    sample("x264enc, BT.601", include_bytes!("samples/colours-x264-601.h264"), (640, 480), false, false),
    sample("BT.709, full range", include_bytes!("samples/colours-x264-709-full.h264"), (640, 480), true, true),
    sample("BT.601, full range", include_bytes!("samples/colours-x264-601-full.h264"), (640, 480), false, true),
];

/// 300 pictures of `vah264enc` on an AMD chip after one keyframe, 320×240: High profile with
/// picture order type 0. OpenH264 loses pictures of such a stream without `h264::low_delay`.
pub const AMD_300: &[u8] = include_bytes!("samples/amd-high-300.h264");

/// The access units of a sample. Each one starts with a delimiter.
pub fn access_units(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..data.len()).filter(|&i| data[i..].starts_with(&[0, 0, 0, 1, 9])).chain([data.len()]).collect();
    starts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}

/// The first patch of an RGBA picture that is wrong, in words.
pub fn wrong_patch(rgba: &[u8], (w, h): (usize, usize)) -> Option<String> {
    if rgba.len() != w * h * 4 {
        return Some(format!("{} bytes for {w}×{h}", rgba.len()));
    }
    PATCHES.iter().enumerate().find_map(|(i, want)| {
        let (x, y) = ((i % 4 * 2 + 1) * w / 8, (i / 4 * 2 + 1) * h / 4);
        let got = &rgba[(y * w + x) * 4..][..4];
        let good = got[3] == 255 && got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= TOLERANCE);
        (!good).then(|| format!("patch {i} is {got:?}, not {want:?}"))
    })
}
