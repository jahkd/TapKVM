//! A decoded picture to RGBA, in the apps. The size and the strides can be anything: a graphics
//! driver in another process gives them. Never reads outside the planes, and both layouts of the
//! planes give the same picture.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tapkvm_proto::yuv::{Chroma, Colours, Picture};

fuzz_target!(|data: &[u8]| {
    let Some((head, data)) = data.split_first_chunk::<12>() else { return };
    let n = |i: usize| u16::from_le_bytes([head[i], head[i + 1]]) as usize;
    let colours = Colours { bt709: head[11] & 1 == 1, full: head[11] & 2 == 2 };
    let large = if head[11] & 4 == 4 { usize::MAX } else { 1 };
    let (at, more) = (n(8).min(data.len()), head[10] as usize);
    let (y, c) = data.split_at(at);
    let (u, v) = c.split_at(more.min(c.len()));
    let mut out = vec![];
    for chroma in [
        Chroma::Nv12 { uv: c, stride: n(4).saturating_mul(large) },
        Chroma::I420 { u, v, u_stride: n(4).saturating_mul(large), v_stride: n(6) },
    ] {
        let size = (n(0), n(2));
        if (Picture { size, y, y_stride: n(6), chroma }).to_rgba(colours, &mut out) {
            assert_eq!(out.len(), size.0 * size.1 * 4);
        }
    }
    // A small picture that always fits.
    let size = (2 * (1 + n(0) % 20), 2 * (1 + n(2) % 4));
    let len = size.0 * size.1;
    let Some(data) = data.get(..len * 3 / 2) else { return };
    let (y, uv) = data.split_at(len);
    let (u, v): (Vec<u8>, Vec<u8>) = uv.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).unzip();
    let chroma = Chroma::I420 { u: &u, v: &v, u_stride: size.0 / 2, v_stride: size.0 / 2 };
    let mut other = vec![];
    assert!(Picture { size, y, y_stride: size.0, chroma }.to_rgba(colours, &mut out));
    assert!(Picture::nv12(data, size).is_some_and(|p| p.to_rgba(colours, &mut other)));
    assert_eq!(out, other);
});
