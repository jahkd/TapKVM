//! The colours of a picture decoded in software. The stream says how its
//! colours were made (BT.601 or BT.709, limited or full range), and video
//! hardware follows that. The software decoder follows it too, so that both
//! show the same colours. A stream that says nothing is BT.601 with the limited
//! range: a Raspberry Pi with a TC358743 sends that.

use crate::sps::Colours;
use openh264::decoder::DecodedYUV;
use openh264::formats::YUVSource;

/// The picture as RGBA, into `out` (width × height × 4 bytes).
pub fn to_rgba(yuv: &DecodedYUV, c: Colours, out: &mut [u8]) {
    if c == Colours::default() {
        // The converter of the crate is faster, and it knows only these colours.
        yuv.write_rgba8(out);
    } else {
        rows(yuv, c, out);
    }
}

fn rows(yuv: &DecodedYUV, c: Colours, out: &mut [u8]) {
    let (w, h) = yuv.dimensions();
    let (sy, su, sv) = yuv.strides();
    let half = w.div_ceil(2);
    for (y, out) in out.chunks_exact_mut(w * 4).take(h).enumerate() {
        let (u, v) = (y / 2 * su, y / 2 * sv);
        row(c, &yuv.y()[y * sy..][..w], &yuv.u()[u..][..half], &yuv.v()[v..][..half], out);
    }
}

/// One row: two pixels for each `u` and `v`. The factors are in 1/8192.
fn row(c: Colours, y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    let (black, gain, r_v, g_u, g_v, b_u) = match (c.bt709, c.full) {
        (false, false) => (16, 9539, 13075, 3209, 6660, 16525),
        (true, false) => (16, 9539, 14686, 1747, 4366, 17305),
        (false, true) => (0, 8192, 11485, 2819, 5850, 14516),
        (true, true) => (0, 8192, 12901, 1535, 3835, 15201),
    };
    for (((y, out), u), v) in y.chunks(2).zip(out.chunks_mut(8)).zip(u).zip(v) {
        let (u, v) = (i32::from(*u) - 128, i32::from(*v) - 128);
        let (r, g, b) = (r_v * v, -g_u * u - g_v * v, b_u * u);
        for (y, out) in y.iter().zip(out.as_chunks_mut::<4>().0) {
            let y = (i32::from(*y) - black) * gain + 4096;
            let byte = |n: i32| (n >> 13).clamp(0, 255) as u8;
            *out = [byte(y + r), byte(y + g), byte(y + b), 255];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One row of pixels for the plain values, as [`to_rgba`] makes it.
    fn pixel(c: Colours, y: u8, u: u8, v: u8) -> [u8; 3] {
        let mut out = [0u8; 8];
        row(c, &[y, y], &[u], &[v], &mut out);
        assert_eq!((out[3], out[7]), (255, 255));
        assert_eq!(out[..3], out[4..7]);
        [out[0], out[1], out[2]]
    }

    fn near(got: [u8; 3], want: [u8; 3], what: &str) {
        assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2), "{what}: {got:?}, not {want:?}");
    }

    /// Values from the matrices of BT.601 and BT.709 for pure colours.
    #[test]
    fn pure_colours_come_back() {
        let limited = Colours { bt709: true, full: false };
        near(pixel(limited, 16, 128, 128), [0, 0, 0], "black");
        near(pixel(limited, 235, 128, 128), [255, 255, 255], "white");
        near(pixel(limited, 63, 102, 240), [255, 0, 0], "red");
        near(pixel(limited, 173, 42, 26), [0, 255, 0], "green");
        near(pixel(limited, 32, 240, 118), [0, 0, 255], "blue");
        let full = Colours { bt709: true, full: true };
        near(pixel(full, 0, 128, 128), [0, 0, 0], "black, full range");
        near(pixel(full, 255, 128, 128), [255, 255, 255], "white, full range");
        near(pixel(full, 54, 99, 255), [255, 0, 0], "red, full range");
        near(pixel(Colours { bt709: false, full: true }, 76, 85, 255), [255, 0, 0], "red, BT.601, full range");
        near(pixel(Colours::default(), 81, 90, 240), [255, 0, 0], "red, BT.601");
    }

    /// Our own rows and the crate's converter agree on BT.601.
    #[test]
    fn a_whole_picture_is_as_the_crate_makes_it() {
        let (w, h) = (66, 50);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, (i % 83) as u8 * 3, 200, 255]).collect();
        let src = openh264::formats::RgbaSliceU8::new(&rgba, (w, h));
        let data = openh264::encoder::Encoder::new().unwrap().encode(&openh264::formats::YUVBuffer::from_rgb_source(src)).unwrap().to_vec();
        let mut dec = openh264::decoder::Decoder::new().unwrap();
        let yuv = dec.decode(&data).unwrap().expect("a picture");
        let (mut theirs, mut ours, mut other) = (vec![0; w * h * 4], vec![0; w * h * 4], vec![0; w * h * 4]);
        yuv.write_rgba8(&mut theirs);
        rows(&yuv, Colours::default(), &mut ours);
        assert!(ours.iter().zip(&theirs).all(|(a, b)| a.abs_diff(*b) <= 2));
        to_rgba(&yuv, Colours::default(), &mut other);
        assert!(other == theirs);
        to_rgba(&yuv, Colours { bt709: true, full: false }, &mut other);
        assert!(other.iter().zip(&theirs).any(|(a, b)| a.abs_diff(*b) > 8), "BT.709 is another picture");
    }
}
