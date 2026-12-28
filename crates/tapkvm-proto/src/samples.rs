//! Real streams for the tests of the apps (feature `test-support`). Made with GStreamer 1.28.2
//! and the encoder options of the server. The test `real_encoders_name_the_colours_that_they_have`
//! of the server makes those of a PC, with the text and the parser of the server. The two
//! samples without colour data are the same streams before the server named the colours. The
//! source is YUY2: BT.709 for `vah264enc`, and as most capture cards report it for `openh264enc`.

use crate::yuv::Colours;

/// A stream that shows [`PATCHES`], from one keyframe on.
pub struct Sample {
    /// The encoder, and what the stream says about its colours.
    pub name: &'static str,
    pub data: &'static [u8],
    pub size: (usize, usize),
    pub colours: Colours,
    /// How far a colour can be from its source.
    tolerance: u8,
}

impl Sample {
    /// The first patch of an RGBA picture of this stream that is wrong, in words.
    pub fn wrong(&self, rgba: &[u8]) -> Option<String> {
        wrong_by(rgba, self.size, self.tolerance)
    }
}

/// The colours in the source picture: four in the upper half, from left to right, and four in
/// the lower half. They are the right answer for each decoder of each app.
pub const PATCHES: [[u8; 3]; 8] =
    [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255], [0, 0, 0], [128, 128, 128], [200, 120, 40], [40, 90, 200]];

/// The encoder, 8 bits for a colour and the rounding of the converters cost up to this much.
const TOLERANCE: u8 = 6;
/// OpenH264 with an HD source: `videoconvert` rounds one time more. With the wrong matrix, a
/// colour is wrong by 24 and more.
const FOLDER: u8 = 8;

const fn sample(name: &'static str, data: &'static [u8], size: (usize, usize), bt709: bool, full: bool) -> Sample {
    Sample { name, data, size, colours: Colours { bt709, full }, tolerance: TOLERANCE }
}

/// The first two are what a server before 1.6.0 and a board send. The two full range ones with
/// 640×480 do not come from a box: they are for the rule. The last ones are what a PC sends.
pub const COLOURS: [Sample; 11] = [
    sample("nvh264enc, BT.709", include_bytes!("samples/colours-nvenc-709.h264"), (1920, 1080), true, false),
    sample("x264enc, BT.709", include_bytes!("samples/colours-x264-709.h264"), (1920, 1080), true, false),
    sample("vah264enc, no colour data", include_bytes!("samples/colours-va-none.h264"), (1920, 1080), false, false),
    sample("openh264enc, no colour data", include_bytes!("samples/colours-openh264-none.h264"), (1280, 720), false, false),
    sample("x264enc, BT.601", include_bytes!("samples/colours-x264-601.h264"), (640, 480), false, false),
    sample("BT.709, full range", include_bytes!("samples/colours-x264-709-full.h264"), (640, 480), true, true),
    sample("BT.601, full range", include_bytes!("samples/colours-x264-601-full.h264"), (640, 480), false, true),
    sample("nvh264enc of a PC", include_bytes!("samples/colours-pc-nvenc.h264"), (1920, 1080), false, false),
    sample("vah264enc of a PC, named by the server", include_bytes!("samples/colours-pc-va.h264"), (1920, 1080), false, false),
    sample("openh264enc of a PC, the light stream", include_bytes!("samples/colours-pc-openh264-light.h264"), (1280, 720), false, false),
    sample("x264enc of a PC, a card with JPEG", include_bytes!("samples/colours-pc-x264-jpeg.h264"), (1920, 1080), false, true),
];

/// [`COLOURS`], and the streams in the folder `TAPKVM_TEST_COLOURS`, if it is set. The test
/// `real_encoders_name_the_colours_that_they_have` of the server makes them with the encoders of
/// a PC. The source is the same, and the stream says its size and colours.
pub fn all_colours() -> Vec<Sample> {
    let mut all: Vec<_> = COLOURS.into_iter().collect();
    let Some(dir) = std::env::var_os("TAPKVM_TEST_COLOURS") else { return all };
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("the folder of TAPKVM_TEST_COLOURS").map(|f| f.unwrap().path()).collect();
    files.sort();
    for f in files {
        let data: &'static [u8] = std::fs::read(&f).unwrap().leak();
        let i = crate::h264::info(data).unwrap_or_else(|| panic!("{}: no H.264", f.display()));
        let name = f.file_stem().unwrap().to_string_lossy().into_owned().leak();
        all.push(Sample { name, data, size: (i.width as usize, i.height as usize), colours: i.colours, tolerance: FOLDER });
    }
    assert!(all.len() > COLOURS.len(), "no stream in TAPKVM_TEST_COLOURS");
    all
}

/// 300 pictures of `vah264enc` on an AMD chip after one keyframe, 320×240: High profile with
/// picture order type 0. OpenH264 loses pictures of such a stream without `h264::low_delay`.
pub const AMD_300: &[u8] = include_bytes!("samples/amd-high-300.h264");

/// 90 pictures that the server of a PC with an AMD chip sends (`vah264enc`), 320×240. The test
/// `a_real_va_encoder_sends_what_an_old_app_plays` of the server makes them.
pub const VA_PC: &[u8] = include_bytes!("samples/va-pc.h264");

/// The access units of a sample. Each one starts with a delimiter.
pub fn access_units(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..data.len()).filter(|&i| data[i..].starts_with(&[0, 0, 0, 1, 9])).chain([data.len()]).collect();
    starts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}

/// The first patch of an RGBA picture that is wrong, in words.
pub fn wrong_patch(rgba: &[u8], size: (usize, usize)) -> Option<String> {
    wrong_by(rgba, size, TOLERANCE)
}

fn wrong_by(rgba: &[u8], (w, h): (usize, usize), tolerance: u8) -> Option<String> {
    if rgba.len() != w * h * 4 {
        return Some(format!("{} bytes for {w}×{h}", rgba.len()));
    }
    PATCHES.iter().enumerate().find_map(|(i, want)| {
        let (x, y) = ((i % 4 * 2 + 1) * w / 8, (i / 4 * 2 + 1) * h / 4);
        let got = &rgba[(y * w + x) * 4..][..4];
        let good = got[3] == 255 && got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= tolerance);
        (!good).then(|| format!("patch {i} is {got:?}, not {want:?}"))
    })
}
