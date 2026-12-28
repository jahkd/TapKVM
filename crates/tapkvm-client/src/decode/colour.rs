//! NV12 pictures of the graphics chips to RGBA, with the colours of the software decoder.
//!
//! OpenH264's crate converts with limited-range BT.601, also when the stream names
//! another matrix. The picture must not change when the decoder does, so this file
//! uses the same numbers (the test compares each value).

/// `nv12` holds the `w × h` picture with no space between the rows. False: the sizes do not fit.
pub fn nv12_to_rgba(nv12: &[u8], (w, h): (usize, usize), rgba: &mut Vec<u8>) -> bool {
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || nv12.len() != w * h * 3 / 2 {
        return false;
    }
    rgba.resize(w * h * 4, 0);
    let (luma, chroma) = nv12.split_at(w * h);
    // Two rows of the picture use one row of colour. Large pictures use some cores.
    let threads = if w * h > 1920 * 1200 { std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) } else { 1 };
    let pairs = (h / 2).div_ceil(threads);
    std::thread::scope(|s| {
        let parts = luma.chunks(pairs * 2 * w).zip(chroma.chunks(pairs * w)).zip(rgba.chunks_mut(pairs * 2 * w * 4));
        for (n, ((y, uv), out)) in parts.enumerate() {
            if (n + 1) * pairs >= h / 2 {
                rows(y, uv, w, out);
            } else {
                s.spawn(move || rows(y, uv, w, out));
            }
        }
    });
    true
}

fn rows(y: &[u8], uv: &[u8], w: usize, out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has AVX2, asked above. The function itself is safe code.
        return unsafe { rows_avx2(y, uv, w, out) };
    }
    rows_any(y, uv, w, out);
}

/// The same code, compiled for processors with AVX2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn rows_avx2(y: &[u8], uv: &[u8], w: usize, out: &mut [u8]) {
    rows_any(y, uv, w, out);
}

/// The high half of a product, as the vector instructions make it.
#[inline(always)]
fn mul(a: i16, b: i16) -> i16 {
    ((a as i32 * b as i32) >> 16) as i16
}

#[inline(always)]
fn rows_any(y: &[u8], uv: &[u8], w: usize, out: &mut [u8]) {
    // What the colour adds to red, green and blue, for each pixel of a row, times 64.
    let (mut red, mut green, mut blue) = (vec![0i16; w], vec![0i16; w], vec![0i16; w]);
    for ((two_y, uv), two_out) in y.chunks(2 * w).zip(uv.chunks(w)).zip(out.chunks_mut(8 * w)) {
        for (((c, r), g), b) in
            uv.as_chunks::<2>().0.iter().zip(red.as_chunks_mut::<2>().0).zip(green.as_chunks_mut::<2>().0).zip(blue.as_chunks_mut::<2>().0)
        {
            let (u, v) = (c[0] as i16 - 128, c[1] as i16 - 128);
            // Factors: 1.5960, -0.8130, -0.3918 and 2.0172 (BT.601).
            *r = [v * 64 + mul(v << 7, 19531); 2];
            *g = [mul(v << 7, -26639) + mul(u << 7, -12837); 2];
            *b = [u * 128 + mul(u << 7, 564); 2];
        }
        for (y, out) in two_y.chunks(w).zip(two_out.chunks_mut(4 * w)) {
            for ((((y, r), g), b), out) in y.iter().zip(&red).zip(&green).zip(&blue).zip(out.as_chunks_mut::<4>().0) {
                // Factor 1.1644.
                let y = *y as i16 - 16;
                let y = y * 64 + mul(y << 7, 5387);
                let c = |a: i16| (y.saturating_add(a) >> 6).clamp(0, 255) as u8;
                *out = [c(*r), c(*g), c(*b), 255];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formula of the software decoder (openh264 crate, `yuv2rgb.rs`).
    fn reference(y: u8, u: u8, v: u8) -> [u8; 4] {
        let (y, u, v) = (255.0 / 219.0 * (y as f32 - 16.0), u as f32 - 128.0, v as f32 - 128.0);
        let k = 255.0 / 224.0;
        let r = y + k * 1.402 * v;
        let g = y - k * 1.402 * 0.299 / 0.587 * v - k * 1.772 * 0.114 / 0.587 * u;
        let b = y + k * 1.772 * u;
        [r, g, b, 255.0].map(|c| c.clamp(0.0, 255.0) as u8)
    }

    /// Each brightness with each colour: at most one step from the software decoder.
    #[test]
    fn the_colours_are_those_of_the_software_decoder() {
        let (w, h) = (512, 256);
        for v in (0..=255u8).step_by(5) {
            // The brightness changes with the row, blue with the column, red with the picture.
            let mut nv12: Vec<u8> = (0..w * h).map(|i| (i / w) as u8).collect();
            nv12.extend((0..w * h / 2).map(|i| if i % 2 == 0 { (i % w / 2) as u8 } else { v }));
            let mut out = vec![];
            assert!(nv12_to_rgba(&nv12, (w, h), &mut out));
            for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
                let want = reference((i / w) as u8, (i % w / 2) as u8, v);
                assert!(p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "{i} {v}: {p:?}, not {want:?}");
            }
        }
    }

    #[test]
    fn a_large_picture_is_whole_and_a_wrong_size_is_refused() {
        let (w, h) = (2562, 1442);
        let mut nv12: Vec<u8> = (0..w * h).map(|i| (i / w % 256) as u8).collect();
        nv12.resize(w * h * 3 / 2, 128);
        let mut out = vec![7; 10];
        assert!(nv12_to_rgba(&nv12, (w, h), &mut out));
        assert_eq!(out.len(), w * h * 4);
        for y in 0..h {
            let (got, want) = (&out[y * w * 4..][..4], reference((y % 256) as u8, 128, 128));
            assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "row {y}: {got:?}, not {want:?}");
        }
        for bad in [(w, h + 2), (w - 1, h), (0, 0), (w, 0)] {
            assert!(!nv12_to_rgba(&nv12, bad, &mut out), "{bad:?}");
        }
    }
}
