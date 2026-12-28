use super::*;

const ALL: [Colours; 4] = [
    Colours { bt709: false, full: false },
    Colours { bt709: true, full: false },
    Colours { bt709: false, full: true },
    Colours { bt709: true, full: true },
];

/// The equations of the standards (ITU-T H.264, E.2.1), with the numbers written out.
fn exact(c: Colours, y: u8, u: u8, v: u8) -> [f32; 3] {
    let (y, u, v) = (y as f32, u as f32 - 128.0, v as f32 - 128.0);
    let (y, k) = if c.full { (y, 1.0) } else { (255.0 / 219.0 * (y - 16.0), 255.0 / 224.0) };
    let (u, v) = (k * u, k * v);
    let rgb = if c.bt709 {
        [y + 1.5748 * v, y - 0.187324 * u - 0.468124 * v, y + 1.8556 * u]
    } else {
        [y + 1.402 * v, y - 0.344136 * u - 0.714136 * v, y + 1.772 * u]
    };
    rgb.map(|x| x.clamp(0.0, 255.0))
}

/// Each brightness with each colour, in both layouts: at most one step from the exact value.
#[test]
fn each_value_is_right_in_each_standard() {
    let (w, h) = (512, 256);
    for c in ALL {
        for red in (0..=255u8).step_by(15) {
            // The brightness changes with the row, blue with the column, red with the picture.
            let y: Vec<u8> = (0..w * h).map(|i| (i / w) as u8).collect();
            let u: Vec<u8> = (0..w * h / 4).map(|i| (i % (w / 2)) as u8).collect();
            let v = vec![red; w * h / 4];
            let uv: Vec<u8> = u.iter().zip(&v).flat_map(|(u, v)| [*u, *v]).collect();
            let planes = Chroma::I420 { u: &u, v: &v, u_stride: w / 2, v_stride: w / 2 };
            let (mut a, mut b) = (vec![], vec![]);
            assert!(Picture { size: (w, h), y: &y, y_stride: w, chroma: planes }.to_rgba(c, &mut a));
            assert!(Picture::nv12(&[y, uv].concat(), (w, h)).unwrap().to_rgba(c, &mut b));
            assert!(a == b, "the layout changes nothing");
            for (i, p) in a.as_chunks::<4>().0.iter().enumerate() {
                let want = exact(c, (i / w) as u8, (i % w / 2) as u8, red);
                assert!(
                    p[3] == 255 && p.iter().zip(want).all(|(a, b)| (*a as f32 - b).abs() <= 1.0),
                    "{c:?} {i} {red}: {p:?}, not {want:?}"
                );
            }
        }
    }
}

/// Values from the tables of the standards, by hand.
#[test]
fn pure_colours_come_back() {
    for (c, yuv, rgb) in [
        (ALL[0], [81, 90, 240], [255, 0, 0]),
        (ALL[1], [16, 128, 128], [0, 0, 0]),
        (ALL[1], [235, 128, 128], [255, 255, 255]),
        (ALL[1], [63, 102, 240], [255, 0, 0]),
        (ALL[1], [173, 42, 26], [0, 255, 0]),
        (ALL[1], [32, 240, 118], [0, 0, 255]),
        (ALL[2], [76, 85, 255], [255, 0, 0]),
        (ALL[3], [0, 128, 128], [0, 0, 0]),
        (ALL[3], [255, 128, 128], [255, 255, 255]),
        (ALL[3], [54, 99, 255], [255, 0, 0]),
    ] {
        let [y, u, v] = yuv;
        let mut out = vec![];
        assert!(Picture::nv12(&[y, y, y, y, u, v], (2, 2)).unwrap().to_rgba(c, &mut out));
        for p in out.as_chunks::<4>().0 {
            assert!(p[3] == 255 && p.iter().zip(rgb).all(|(a, b): (&u8, u8)| a.abs_diff(b) <= 2), "{c:?} {yuv:?}: {p:?}, not {rgb:?}");
        }
    }
}

/// A large picture is done in parts. Each row has its own brightness and colour.
#[test]
fn a_large_picture_and_an_odd_one_are_whole() {
    for (w, h) in [(2562usize, 1442usize), (2561, 1441), (1, 1), (3, 5)] {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        // Space after each row, with values that no pixel has.
        let plane = |w: usize, h: usize, space: usize, f: &dyn Fn(usize) -> u8| -> Vec<u8> {
            let mut all: Vec<u8> = (0..h).flat_map(|r| [vec![f(r); w], vec![9; space]].concat()).collect();
            all.truncate(all.len() - space);
            all
        };
        let (y, u, v) = (
            plane(w, h, 7, &|r| (r % 200) as u8 + 20),
            plane(cw, ch, 3, &|r| (r % 100) as u8 + 80),
            plane(cw, ch, 5, &|r| (r % 90) as u8 + 90),
        );
        let p = Picture { size: (w, h), y: &y, y_stride: w + 7, chroma: Chroma::I420 { u: &u, v: &v, u_stride: cw + 3, v_stride: cw + 5 } };
        let mut out = vec![7; 10];
        assert!(p.to_rgba(ALL[1], &mut out));
        assert_eq!(out.len(), w * h * 4);
        for r in 0..h {
            let want = exact(ALL[1], (r % 200) as u8 + 20, (r / 2 % 100) as u8 + 80, (r / 2 % 90) as u8 + 90);
            for x in [0, w - 1] {
                let got = &out[(r * w + x) * 4..][..3];
                assert!(
                    got.iter().zip(want).all(|(a, b)| (*a as f32 - b).abs() <= 1.0),
                    "{w}×{h}, row {r}, pixel {x}: {got:?}, not {want:?}"
                );
            }
        }
    }
}

/// The sizes come from the stream or from another process: nothing is read outside the planes.
#[test]
fn a_size_that_does_not_fit_is_refused() {
    let data = vec![0u8; 64 * 48 * 3 / 2];
    let mut out = vec![1, 2, 3];
    for bad in [(64, 50), (63, 48), (0, 0), (64, 0), (0, 48), (usize::MAX, 2), (1 << 40, 1 << 40), (32768, 2)] {
        assert!(Picture::nv12(&data, bad).is_none(), "{bad:?}");
    }
    assert!(Picture::nv12(&vec![0; 16386 * 2 * 3 / 2], (16386, 2)).is_none(), "larger than H.264 has");
    let (y, c) = data.split_at(64 * 48);
    let i420 = |u: usize, v: usize, stride| Chroma::I420 { u: &c[..u], v: &c[..v], u_stride: stride, v_stride: stride };
    let nv12 = |n: usize, stride| Chroma::Nv12 { uv: &c[..n], stride };
    let try_it =
        |size, y: &[u8], y_stride, chroma, out: &mut Vec<u8>| Picture { size, y, y_stride, chroma }.to_rgba(Colours::default(), out);
    for (size, y, stride, chroma) in [
        ((64, 48), &y[1..], 64, i420(768, 768, 32)),
        ((64, 48), y, 63, i420(768, 768, 32)),
        ((64, 48), y, 65, i420(768, 768, 32)),
        ((64, 48), y, usize::MAX, i420(768, 768, 32)),
        ((64, 48), y, 64, i420(767, 768, 32)),
        ((64, 48), y, 64, i420(768, 767, 32)),
        ((64, 48), y, 64, i420(768, 768, 31)),
        ((64, 48), y, 64, nv12(1535, 64)),
        ((64, 48), y, 64, nv12(1536, 63)),
        ((0, 48), y, 64, nv12(1536, 64)),
        ((64, 0), y, 64, nv12(1536, 64)),
        ((usize::MAX, usize::MAX), y, 64, nv12(1536, 64)),
    ] {
        assert!(!try_it(size, y, stride, chroma, &mut out), "{size:?} {} {stride}", y.len());
        assert_eq!(out, [1, 2, 3], "untouched");
    }
    assert!(try_it((64, 48), y, 64, i420(768, 768, 32), &mut out) && out.len() == 64 * 48 * 4);
}

/// Rows that end anywhere in a group of 16 pixels, with a colour of its own for each pair.
#[test]
fn each_width_is_right_in_both_layouts() {
    let h = 6;
    for w in (2..=66).step_by(2) {
        let plane = |n: usize, k: usize| (0..n).map(|i| (i * k % 251) as u8).collect::<Vec<_>>();
        let (y, u, v) = (plane(w * h, 7), plane(w * h / 4, 11), plane(w * h / 4, 13));
        let uv: Vec<u8> = u.iter().zip(&v).flat_map(|(u, v)| [*u, *v]).collect();
        let (mut a, mut b) = (vec![], vec![]);
        let planes = Chroma::I420 { u: &u, v: &v, u_stride: w / 2, v_stride: w / 2 };
        assert!(Picture { size: (w, h), y: &y, y_stride: w, chroma: planes }.to_rgba(ALL[1], &mut a));
        assert!(Picture::nv12(&[&y[..], &uv].concat(), (w, h)).unwrap().to_rgba(ALL[1], &mut b));
        assert!(a == b, "{w}");
        for (i, p) in a.as_chunks::<4>().0.iter().enumerate() {
            let c = i / w / 2 * (w / 2) + i % w / 2;
            let want = exact(ALL[1], y[i], u[c], v[c]);
            assert!(p.iter().zip(want).all(|(a, b)| (*a as f32 - b).abs() <= 1.0), "{w}, pixel {i}: {p:?}, not {want:?}");
        }
    }
}
