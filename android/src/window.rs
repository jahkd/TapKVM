//! The surface of the viewer, and what is on it. A picture decoded in software
//! (RGBA) is copied into the window's buffer, row by row, because the buffer's
//! rows can be wider than the picture (its stride). A hardware decoder puts
//! its pictures there itself (codec_sys.rs).

use crate::decoder::Place;

/// Copy `src` (`w` × `h` pixels, 4 bytes each, rows packed) into `dst`, whose rows
/// are `stride` pixels apart. Rows or pixels that do not fit are left out.
pub fn copy_rows(src: &[u8], w: usize, h: usize, dst: &mut [u8], stride: usize) {
    let row = w * 4;
    for y in 0..h {
        let (from, to) = (y * row, y * stride * 4);
        if from + row > src.len() || to + row > dst.len() || stride < w {
            break;
        }
        dst[to..to + row].copy_from_slice(&src[from..from + row]);
    }
}

/// Who put pictures on the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum User {
    #[default]
    Nobody,
    Software,
    Hardware,
}

/// What Android allows on the surface now. After the first software picture, a surface takes
/// only software pictures until it ends. After a hardware decoder is closed, it takes both.
#[derive(Debug, Default)]
pub struct Slot {
    there: bool,
    user: User,
    /// Software draws nothing on a surface that nobody used: the hardware takes it.
    kept: bool,
    /// How many times a new surface was necessary, and whether it was for this one.
    asked: u32,
    asked_here: bool,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl Slot {
    /// A surface came or went.
    pub fn changed(&mut self, there: bool) {
        (self.there, self.user, self.asked_here) = (there, User::Nobody, false);
    }

    pub fn place(&self) -> Place {
        match (self.there, self.user) {
            (false, _) => Place::None,
            (true, User::Software) => Place::Used,
            (true, _) => Place::Ready,
        }
    }

    pub fn keep(&mut self, on: bool) {
        self.kept = on;
    }

    /// Whether software draws now. If so, the surface is one for software from here on.
    pub fn software(&mut self) -> bool {
        let may = self.there
            && match self.user {
                User::Nobody => !self.kept,
                User::Software => true,
                User::Hardware => false,
            };
        if may {
            self.user = User::Software;
        }
        may
    }

    /// A hardware decoder has the surface, or let go of it.
    pub fn hardware(&mut self, on: bool) {
        self.user = if on { User::Hardware } else { User::Nobody };
    }

    /// This surface is of no use: ask for another one, once.
    pub fn ask(&mut self) {
        if self.there && !self.asked_here {
            self.asked = self.asked.wrapping_add(1);
            self.asked_here = true;
        }
    }

    pub fn asked(&self) -> u32 {
        self.asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_land_at_the_stride() {
        // 2×2 pixels into a buffer 3 pixels wide.
        let src: Vec<u8> = (0..16).collect();
        let mut dst = vec![0xAA; 3 * 2 * 4];
        copy_rows(&src, 2, 2, &mut dst, 3);
        assert_eq!(&dst[0..8], &src[0..8]);
        assert_eq!(&dst[8..12], &[0xAA; 4], "the gap at the row's end is left alone");
        assert_eq!(&dst[12..20], &src[8..16]);
    }

    #[test]
    fn a_short_buffer_or_stride_never_overflows() {
        let src = vec![1u8; 4 * 4 * 4];
        let mut small = vec![0u8; 4 * 4 * 2];
        copy_rows(&src, 4, 4, &mut small, 4);
        assert_eq!(small, vec![1u8; 32], "two rows fit, the rest are left out");
        let mut narrow = vec![0u8; 64];
        copy_rows(&src, 4, 4, &mut narrow, 2);
        assert_eq!(narrow, vec![0u8; 64], "a stride narrower than the picture copies nothing");
    }

    #[test]
    fn a_surface_that_software_used_is_not_for_hardware() {
        let mut s = Slot::default();
        assert!(!s.software(), "no surface");
        s.ask();
        assert_eq!((s.place(), s.asked()), (Place::None, 0));
        s.changed(true);
        assert_eq!(s.place(), Place::Ready);
        assert!(s.software() && s.software());
        assert_eq!(s.place(), Place::Used);
        s.ask();
        s.ask();
        assert_eq!(s.asked(), 1, "once for each surface");
        s.keep(true);
        assert!(s.software(), "the old surface shows the picture until the new one is there");
        s.changed(false);
        s.changed(true);
        assert!(!s.software(), "the new one is for the hardware");
        assert_eq!(s.place(), Place::Ready);
        s.hardware(true);
        assert_eq!(s.place(), Place::Ready, "a new stream takes it from the old one");
        s.keep(false);
        assert!(!s.software(), "not while the hardware has it");
        s.hardware(false);
        assert!(s.software(), "after the hardware is closed, software can draw");
        s.ask();
        assert_eq!(s.asked(), 2);
    }
}
