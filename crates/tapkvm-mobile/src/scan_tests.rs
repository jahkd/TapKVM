//! QR codes drawn as a camera or a screenshot would show them, read back.

use super::*;

const LINK: &str = "tapkvm://pair?host=tapkvm.lan&code=123456&fp=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A `w`×`h` image with `text` as a QR code: `module` pixels a module, its top
/// left at (`x`, `y`), the quiet zone around it; `(dark, light)` its two greys.
fn draw(text: &str, w: usize, h: usize, x: usize, y: usize, module: usize, (dark, light): (u8, u8)) -> Gray {
    let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
    let n = code.width();
    let colors = code.to_colors();
    let mut px = vec![light; w * h];
    for (i, c) in colors.iter().enumerate() {
        if *c != qrcode::Color::Dark {
            continue;
        }
        let (mx, my) = (i % n, i / n);
        for yy in 0..module {
            for xx in 0..module {
                let (px_x, px_y) = (x + (mx + 4) * module + xx, y + (my + 4) * module + yy);
                if px_x < w && px_y < h {
                    px[px_y * w + px_x] = dark;
                }
            }
        }
    }
    Gray { w, h, px }
}

/// Uneven light and sensor noise, as a phone's camera sees a screen.
fn as_a_camera_sees_it(g: &mut Gray) {
    let mut x = 0x9e37_79b9u32;
    for (i, p) in g.px.iter_mut().enumerate() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let shade = (i % g.w) as f32 / g.w as f32 * 50.0;
        let noise = (x % 25) as f32 - 12.0;
        *p = (*p as f32 * 0.8 + 20.0 - shade + noise).clamp(0.0, 255.0) as u8;
    }
}

/// The admin page's code on a screen, filmed: uneven light, noise, off centre.
#[test]
fn a_pairing_code_on_a_screen_is_read() {
    let mut g = draw(LINK, 1280, 720, 400, 120, 6, (10, 245));
    as_a_camera_sees_it(&mut g);
    assert_eq!(codes(&g), [LINK]);
}

/// The phone held any way round: the image is turned to the sensor's angle.
#[test]
fn turned_images_are_read() {
    let g = draw(LINK, 640, 480, 100, 40, 4, (0, 255));
    for deg in [0, 90, 180, 270] {
        assert_eq!(codes(&g.rotated(deg)), [LINK], "{deg}°");
    }
    // The turn itself: a 3×2 image, clockwise.
    let t = Gray { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6] };
    assert_eq!(t.rotated(90), Gray { w: 2, h: 3, px: vec![4, 1, 5, 2, 6, 3] });
    assert_eq!(t.rotated(180), Gray { w: 3, h: 2, px: vec![6, 5, 4, 3, 2, 1] });
    assert_eq!(t.rotated(270), Gray { w: 2, h: 3, px: vec![3, 6, 2, 5, 1, 4] });
    assert_eq!(t.rotated(-90), t.rotated(270));
    assert_eq!(t.rotated(450), t.rotated(90));
}

/// The camera's luma plane: rows padded to the stride; a short buffer is refused, not read past.
#[test]
fn the_cameras_rows_are_read_with_their_padding() {
    let y = [1, 2, 3, 0, 0, 4, 5, 6, 0, 0];
    assert_eq!(Gray::from_luma(&y, 3, 2, 5), Some(Gray { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6] }));
    assert_eq!(Gray::from_luma(&y[..7], 3, 2, 5), None, "too short");
    assert_eq!(Gray::from_luma(&y, 3, 2, 2), None, "stride under the width");
    assert_eq!(Gray::from_luma(&[], 0, 0, 0), None, "empty");
}

/// A picture's colours become grey as the eye weighs them: a blue code on white is read.
#[test]
fn a_coloured_picture_is_read() {
    let argb = |r: u8, g: u8, b: u8| i32::from_be_bytes([0xff, r, g, b]);
    let px = [argb(255, 255, 255), argb(0, 0, 0), argb(255, 0, 0), argb(0, 255, 0), argb(0, 0, 255)];
    let g = Gray::from_argb(&px, 5, 1).unwrap();
    assert_eq!(g.px[..2], [255, 0]);
    assert!(g.px[3] > g.px[2] && g.px[2] > g.px[4], "green brightest, blue darkest: {:?}", g.px);
    assert_eq!(Gray::from_argb(&px, 3, 2), None, "fewer pixels than the size says");
    let q = draw(LINK, 500, 500, 60, 60, 4, (0, 255));
    let blue: Vec<i32> = q.px.iter().map(|&v| if v == 0 { argb(20, 60, 160) } else { argb(250, 250, 250) }).collect();
    assert_eq!(codes(&Gray::from_argb(&blue, 500, 500).unwrap()), [LINK]);
}

/// A photo from the phone's camera is large: read at a few smaller sizes, as
/// one size can miss a code whose modules fall between pixels.
#[test]
fn a_large_photo_is_read_at_smaller_sizes() {
    for module in [5, 9, 14, 17] {
        let g = draw(LINK, 3000, 2000, 700, 300, module, (0, 255));
        assert_eq!(read(&g), [LINK], "modules of {module} px");
    }
    let g = draw(LINK, 3000, 2000, 900, 400, 14, (0, 255));
    assert_eq!((g.smaller(1000).w, g.smaller(1000).h), (1000, 666));
    assert_eq!(g.smaller(5000), g, "never made larger");
    let t = Gray { w: 4, h: 2, px: vec![0, 100, 200, 255, 10, 20, 30, 40] };
    assert_eq!(t.smaller(2), Gray { w: 2, h: 1, px: vec![32, 131] }, "averaged");
    // A camera frame is read as it is first.
    let f = draw(LINK, 1280, 720, 300, 60, 6, (0, 255));
    assert_eq!(read(&f), [LINK]);
    assert!(read(&Gray { w: 1280, h: 720, px: vec![90; 1280 * 720] }).is_empty());
}

/// No code, no text; a picture of something else is not misread.
#[test]
fn without_a_code_nothing_is_read() {
    assert!(codes(&Gray { w: 320, h: 240, px: vec![200; 320 * 240] }).is_empty());
    let mut g = Gray { w: 320, h: 240, px: vec![128; 320 * 240] };
    as_a_camera_sees_it(&mut g);
    assert!(codes(&g).is_empty());
    assert!(codes(&Gray { w: 0, h: 0, px: vec![] }).is_empty());
}

/// What the Android glue hands the screens: the camera's view upright and small, and the codes.
#[test]
fn a_camera_frame_gives_the_view_and_the_codes() {
    let g = draw(LINK, 1280, 720, 300, 60, 6, (0, 255));
    // Rows padded to 1344 bytes, as camera buffers often are.
    let mut y = vec![0u8; 1344 * 720];
    for r in 0..720 {
        y[r * 1344..r * 1344 + 1280].copy_from_slice(&g.px[r * 1280..(r + 1) * 1280]);
    }
    let (view, found) = camera_frame(&y, 1280, 720, 1344, 90).unwrap();
    assert_eq!(found, [LINK]);
    assert_eq!((view.w, view.h), (270, 480), "turned upright, at most 480 px");
    assert!(camera_frame(&y[..1000], 1280, 720, 1344, 90).is_none(), "a short buffer is refused");
    let argb: Vec<i32> = g.px.iter().map(|&v| i32::from_be_bytes([0xff, v, v, v])).collect();
    assert_eq!(picture(&argb, 1280, 720), [LINK]);
    assert!(picture(&argb[..10], 1280, 720).is_empty());
}
