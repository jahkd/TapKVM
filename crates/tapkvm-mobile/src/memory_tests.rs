use super::*;
use tapkvm_proto::yuv::Colours;

/// A red picture of 4×4 with rows of 8 bytes and two more rows before the colours. The rest is green.
const SIZE: (usize, usize) = (4, 4);
const RED: (u8, u8, u8) = (81, 90, 240);

fn semi_planar() -> (Vec<u8>, Layout) {
    let mut d = vec![0u8; 8 * 6 + 8 * 3];
    for r in 0..4 {
        d[r * 8..r * 8 + 4].fill(RED.0);
    }
    for r in 0..2 {
        for x in 0..2 {
            let at = 48 + r * 8 + x * 2;
            (d[at], d[at + 1]) = (RED.1, RED.2);
        }
    }
    (d, Layout { size: SIZE, stride: 8, rows: 6, format: SEMI_PLANAR, ..Default::default() })
}

fn is_red(l: &Layout, d: &[u8]) -> bool {
    let mut rgba = Vec::new();
    l.picture(d).unwrap().to_rgba(Colours::default(), &mut rgba) && rgba.chunks(4).all(|p| p[0] > 240 && p[1] < 15 && p[2] < 15)
}

fn image_of(planes: [[u32; 5]; 3]) -> Vec<u8> {
    [1u32, 3, 4, 4, 8, 8].into_iter().chain(planes.into_iter().flatten()).flat_map(u32::to_ne_bytes).collect()
}

#[test]
fn only_the_known_decoder_starts_in_memory() {
    assert!(known("c2.mojo-legacy.avc.decoder"));
    for name in [
        "c2.mojo.avc.decoder",
        "c2.qti.avc.decoder",
        "c2.exynos.h264.decoder",
        "c2.mtk.avc.decoder",
        "OMX.qcom.video.decoder.avc",
        "c2.goldfish.h264.decoder",
        "VideoToolbox",
        "",
    ] {
        assert!(!known(name), "{name} starts on the surface");
    }
}

#[test]
fn the_colours_come_from_after_the_brightness() {
    let (d, l) = semi_planar();
    assert!(is_red(&l, &d));
    // The fault of the screen: the colours from the start of the picture.
    let wrong = Layout { rows: 0, ..l };
    assert!(!is_red(&wrong, &d));
}

#[test]
fn the_exact_place_of_android_wins() {
    let (d, l) = semi_planar();
    let l = Layout { rows: 4, format: FLEXIBLE, image: Some(image_of([[0, 1, 8, 1, 1], [48, 2, 8, 2, 2], [49, 2, 8, 2, 2]])), ..l };
    assert!(is_red(&l, &d));
    assert!(l.words().contains("colours at 48 and 49"), "{}", l.words());
}

#[test]
fn colours_in_two_planes_and_a_picture_inside_the_buffer() {
    // 8×6, the picture from (2, 2) on.
    let mut d = vec![0u8; 48 + 12 + 12];
    for r in 2..6 {
        d[r * 8 + 2..r * 8 + 6].fill(RED.0);
    }
    for r in 1..3 {
        d[48 + r * 4 + 1..48 + r * 4 + 3].fill(RED.1);
        d[60 + r * 4 + 1..60 + r * 4 + 3].fill(RED.2);
    }
    assert!(is_red(&Layout { size: SIZE, left: 2, top: 2, stride: 8, rows: 6, format: PLANAR, image: None }, &d));
}

#[test]
fn what_the_app_cannot_read_is_an_error_and_not_a_wrong_picture() {
    let (d, l) = semi_planar();
    let no = |l: Layout| l.picture(&d).err().unwrap();
    assert!(no(Layout { format: FLEXIBLE, ..l.clone() }).contains("0x7f420888"));
    assert!(no(Layout { left: 1, ..l.clone() }).contains("odd"));
    assert!(no(Layout { rows: 4000, ..l.clone() }).contains("72 bytes"));
    assert!(no(Layout { stride: usize::MAX, ..l.clone() }).contains("bytes"));
    // Red before blue, 10 bits, and a text that is too short.
    let swapped = image_of([[0, 1, 8, 1, 1], [49, 2, 8, 2, 2], [48, 2, 8, 2, 2]]);
    let mut deep = image_of([[0, 1, 8, 1, 1], [48, 2, 8, 2, 2], [49, 2, 8, 2, 2]]);
    deep[16] = 10;
    for image in [swapped, deep, vec![1, 0, 0]] {
        assert!(no(Layout { image: Some(image), ..l.clone() }).contains("cannot read"));
    }
    // A picture that ends too early.
    let mut rgba = Vec::new();
    assert!(!l.picture(&d[..59]).unwrap().to_rgba(Colours::default(), &mut rgba));
}

/// A picture with some colours, as RGBA, and what a screen with `f` shows of it.
fn scene(shift: usize) -> Vec<u8> {
    (0..320 * 180).flat_map(|i| [((i % 320 + shift) / 2) as u8, 90, (i / 320) as u8, 255]).collect()
}

fn screen(rgba: &[u8], f: impl Fn([u8; 3]) -> [u8; 3]) -> Vec<i32> {
    let cell = |n: usize| {
        let at = ((n / 32 * 10 + 5) * 320 + n % 32 * 10 + 5) * 4;
        let [r, g, b] = f([rgba[at], rgba[at + 1], rgba[at + 2]]);
        i32::from_be_bytes([255, r, g, b])
    };
    (0..32 * 18).map(cell).collect()
}

/// Colours of zero: the dark parts of the fault. And colours that are too strong: its other parts.
fn green([_, g, _]: [u8; 3]) -> [u8; 3] {
    [0, g.saturating_add(135), 0]
}

#[test]
fn wrong_colours_count_when_two_pictures_have_them() {
    for fault in [green, |[r, _, b]: [u8; 3]| [r.max(200), 0, b.max(200)]] {
        let mut c = Check::default();
        assert!(!c.look(&screen(&scene(0), fault)), "nothing to compare with yet");
        c.right(&scene(0), (320, 180));
        assert!(!c.look(&screen(&scene(0), fault)));
        assert!(c.again, "it asks for a new picture");
        assert!(!c.look(&screen(&scene(0), fault)), "not two times with the same one");
        c.right(&scene(3), (320, 180));
        assert!(c.look(&screen(&scene(5), fault)));
    }
}

#[test]
fn right_colours_never_change_the_way() {
    // As the video hardware gives them: a little different, and the picture moves on.
    let near = |[r, g, b]: [u8; 3]| [r.saturating_add(6), g.saturating_sub(5), b.saturating_add(4)];
    let mut c = Check::default();
    for i in 0..20 {
        c.right(&scene(i), (320, 180));
        assert!(!c.look(&screen(&scene(i + 12), near)));
    }
    assert!(!c.again && !c.wanted(), "after some looks it costs nothing more");
    // Grey text on a dark picture, light or dark.
    let mut c = Check::default();
    c.right(&[20u8, 20, 20, 255].repeat(320 * 180), (320, 180));
    assert!(!c.look(&[-1; 32 * 18]) && !c.look(&[0; 32 * 18]) && !c.again);
}

#[test]
fn one_new_scene_is_no_fault() {
    let mut c = Check::default();
    c.right(&scene(0), (320, 180));
    // Another program opens between the two: far away, one time.
    assert!(!c.look(&screen(&scene(0), green)));
    c.right(&scene(0), (320, 180));
    assert!(!c.look(&screen(&scene(0), |p| p)));
    c.right(&scene(0), (320, 180));
    assert!(!c.look(&screen(&scene(0), green)), "the count starts again");
}

#[test]
fn a_look_of_another_size_or_a_tiny_picture_is_left_out() {
    let mut c = Check::default();
    c.right(&[0; 16 * 16 * 4], (16, 16));
    assert!(!c.look(&[0xFF_8700; 32 * 18]));
    c.right(&scene(0), (320, 180));
    assert!(!c.look(&[]) && !c.look(&[0xFF_8700; 9]) && !c.again);
}

/// The same picture in each order in which a graphics chip can have it.
#[test]
fn an_image_is_read_in_each_order_of_its_parts() {
    let (w, h, row) = (8usize, 6usize, 16usize);
    // The picture starts at (2, 2). Outside of it everything is 0.
    let bright: Vec<u8> =
        (0..(h + 2) * row).map(|i| if i % row >= 2 && i % row < 2 + w && i >= 2 * row { 100 + (i % 50) as u8 } else { 0 }).collect();
    let (blue, red) = (|x: usize, y: usize| (60 + 10 * x + y) as u8, |x: usize, y: usize| (190 - 10 * x - y) as u8);
    // `at`: the places of blue and red in a pair, or separate planes with step 1.
    let plane = |f: &dyn Fn(usize, usize) -> u8, pixel: usize| {
        let mut p = vec![0; 3 * row + 4 * pixel + 1];
        for (y, x) in (0..h / 2).flat_map(|y| (0..w / 2).map(move |x| (y, x))) {
            p[(1 + y) * row + (1 + x) * pixel] = f(x, y);
        }
        p.truncate((h / 2) * row + (w / 2) * pixel + 1); // no byte after the last pixel
        p
    };
    let mut pictures = vec![];
    for pixel in [1, 2] {
        let (u, v) = (plane(&blue, pixel), plane(&red, pixel));
        let part = |data, pixel| Part { data, pixel, row };
        let mut spare = Default::default();
        let p = from_parts([2, 2, w, h], [part(&bright, 1), part(&u, pixel), part(&v, pixel)], &mut spare).unwrap();
        let mut rgba = vec![];
        assert!(p.to_rgba(Default::default(), &mut rgba));
        pictures.push(rgba);
        let mut spare = Default::default();
        let cut = &u[..u.len() - 1];
        assert!(
            from_parts([2, 2, w, h], [part(&bright, 1), part(cut, pixel), part(&v, pixel)], &mut spare).is_err(),
            "one byte is missing"
        );
        assert!(from_parts([1, 2, w, h], [part(&bright, 1), part(&u, pixel), part(&v, pixel)], &mut spare).is_err(), "an odd place");
        assert!(from_parts([2, 2, w, h], [part(&bright, 1), part(&u, 0), part(&v, pixel)], &mut spare).is_err());
    }
    assert_eq!(pictures[0], pictures[1]);
    assert!(pictures[0].chunks(4).any(|p| p[0] > p[2] + 40), "the colours count");
}
