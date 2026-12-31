//! A hardware decoder that gives its pictures in memory, not on the surface (D244).
//!
//! In the Android of FydeOS, the screen reads the colours of a picture from the wrong place: the
//! picture is sharp, but green and magenta. The app then takes the picture itself. Android says
//! where each part of it is. codec_sys.rs has the calls.

use tapkvm_proto::yuv::{Chroma, Picture};

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;

/// How the pictures of a hardware decoder come to the screen (D249).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The decoder puts them on the surface of the viewer. No copy.
    Surface,
    /// The decoder puts them on a surface of the app (ImageReader), and the app draws them. For
    /// the decoder this is as [`Way::Surface`], thus it works where that works.
    Images,
    /// The decoder gives them in memory, without a surface.
    Buffers,
}

impl Way {
    /// What to try when the colours of this way are wrong.
    pub fn next(self) -> Option<Self> {
        match self {
            Way::Surface => Some(Way::Images),
            Way::Images => Some(Way::Buffers),
            Way::Buffers => None,
        }
    }
    /// For the statistics.
    pub fn name(self) -> &'static str {
        match self {
            Way::Surface => "on the screen",
            Way::Images => "as images",
            Way::Buffers => "in memory",
        }
    }
}

/// One part of an image: its bytes, and the steps to the next pixel and the next row.
#[derive(Clone, Copy)]
pub struct Part<'a> {
    pub data: &'a [u8],
    pub pixel: usize,
    pub row: usize,
}

/// The picture in the parts of an image: brightness, blue, red. `place`: left, top, width and
/// height of the picture in it. `spare` holds the colours when they are mixed in memory.
pub fn from_parts<'a>(place: [usize; 4], [y, u, v]: [Part<'a>; 3], spare: &'a mut [Vec<u8>; 2]) -> Result<Picture<'a>, String> {
    let [left, top, w, h] = place;
    if y.pixel != 1 || !left.is_multiple_of(2) || !top.is_multiple_of(2) {
        return Err("an image of a kind that the app cannot read".into());
    }
    let short = |p: &Part| format!("an image of only {} bytes", p.data.len());
    let bright = y.data.get(top * y.row + left..).ok_or_else(|| short(&y))?;
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    for (p, out) in [u, v].iter().zip(spare.iter_mut()) {
        out.clear();
        for row in 0..ch {
            let from = (top / 2 + row) * p.row + left / 2 * p.pixel;
            // The last row ends at its last pixel: no byte must follow it.
            let line = p.data.get(from..).filter(|l| p.pixel > 0 && l.len() > (cw.max(1) - 1) * p.pixel).ok_or_else(|| short(p))?;
            out.extend(line.iter().step_by(p.pixel).take(cw));
        }
    }
    let [u, v] = &*spare;
    Ok(Picture { size: (w, h), y: bright, y_stride: y.row, chroma: Chroma::I420 { u, v, u_stride: cw, v_stride: cw } })
}

/// A decoder that is known for it starts with images. For all others, the app looks ([`Check`]).
pub fn known(decoder: &str) -> bool {
    decoder == "c2.mojo-legacy.avc.decoder"
}

/// The app looks at the screen in so many cells.
pub const CELLS: (usize, usize) = (32, 18);
/// How far the colour of a cell may be from the right one, on average. Video hardware and the
/// software give nearly the same; the fault is far above 100 on most of the picture.
const FAR: i32 = 40;

/// Compares the colours on the screen with those of the stream. Only the colours: the picture
/// itself can move between the two. A wrong answer costs only the way through memory.
#[derive(Default)]
pub struct Check {
    /// The colours of the last keyframe, decoded in software.
    right: Option<Vec<[i32; 2]>>,
    /// The last look was wrong, and a new keyframe must come before the next one.
    doubt: bool,
    looks: u32,
    /// Ask the box for a keyframe.
    pub again: bool,
}

/// Red and blue against green: 0 for grey, at each brightness.
fn colour(r: u8, g: u8, b: u8) -> [i32; 2] {
    [i32::from(r) - i32::from(g), i32::from(b) - i32::from(g)]
}

impl Check {
    const LOOKS: u32 = 8;

    /// A stream starts: look again.
    pub fn start(&mut self) {
        *self = Self::default();
    }

    /// Does it need the next keyframe?
    pub fn wanted(&self) -> bool {
        self.looks < Self::LOOKS
    }

    /// The right picture (RGBA): the average of each cell, as the screen gives it.
    pub fn right(&mut self, rgba: &[u8], (w, h): (usize, usize)) {
        let (cw, ch) = CELLS;
        if w < cw || h < ch || rgba.len() < w * h * 4 {
            return;
        }
        let cell = |n: usize| {
            let (x, y) = (n % cw, n / cw);
            let (mut sum, mut count) = ([0i32; 2], 0);
            for py in (y * h / ch..(y + 1) * h / ch).step_by(4) {
                for px in (x * w / cw..(x + 1) * w / cw).step_by(4) {
                    let p = &rgba[(py * w + px) * 4..];
                    let c = colour(p[0], p[1], p[2]);
                    (sum[0], sum[1], count) = (sum[0] + c[0], sum[1] + c[1], count + 1);
                }
            }
            sum.map(|s| s / count.max(1))
        };
        self.right = Some((0..cw * ch).map(cell).collect());
    }

    /// The screen now. True: its colours are wrong, seen two times with two pictures.
    pub fn look(&mut self, screen: &[i32]) -> bool {
        let Some(right) = self.right.as_ref().filter(|r| r.len() == screen.len()) else { return false };
        if self.looks >= Self::LOOKS {
            return false;
        }
        self.looks += 1;
        let far = |(r, s): (&[i32; 2], &i32)| {
            let [_, red, green, blue] = s.to_be_bytes();
            let c = colour(red, green, blue);
            ((r[0] - c[0]).abs() + (r[1] - c[1]).abs()) / 2
        };
        let wrong = right.iter().zip(screen).map(far).sum::<i32>() / right.len() as i32 > FAR;
        if !wrong {
            self.doubt = false;
            return false;
        }
        self.right = None;
        if !self.doubt {
            (self.doubt, self.again) = (true, true);
            return false;
        }
        // The other way gets all its looks.
        self.start();
        self.again = true;
        true
    }
}

/// Each app can read this format of colours (`COLOR_FormatYUV420Flexible`): ask for it.
pub const FLEXIBLE: i32 = 0x7f42_0888;
const PLANAR: i32 = 19;
const SEMI_PLANAR: i32 = 21;

/// What Android says about the pictures in memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The part of the buffer that is the picture.
    pub size: (usize, usize),
    pub left: usize,
    pub top: usize,
    /// The bytes from one row to the next, and the rows from the brightness to the colours.
    pub stride: usize,
    pub rows: usize,
    pub format: i32,
    /// `image-data`: the exact place of each part (`MediaImage2` of Android), when there is one.
    pub image: Option<Vec<u8>>,
}

/// One part of a picture: its first byte, and the steps to the next pixel and the next row.
#[derive(Clone, Copy)]
struct Plane {
    at: usize,
    pixel: usize,
    row: usize,
}

impl Layout {
    /// For the statistics: enough to see why colours are wrong.
    pub fn words(&self) -> String {
        let place = match self.planes() {
            Ok([_, u, v]) => format!("colours at {} and {}", u.at, v.at),
            Err(e) => e,
        };
        format!("in memory, format {:#x}, rows of {} bytes, {place}", self.format, self.stride)
    }

    /// Brightness, blue and red.
    fn planes(&self) -> Result<[Plane; 3], String> {
        if let Some(i) = &self.image {
            return image(i).ok_or_else(|| "a picture of a kind that the app cannot read".into());
        }
        let (stride, y) = (self.stride, self.stride.saturating_mul(self.rows));
        let half = stride.div_ceil(2);
        match self.format {
            SEMI_PLANAR => Ok([
                Plane { at: 0, pixel: 1, row: stride },
                Plane { at: y, pixel: 2, row: stride },
                Plane { at: y.saturating_add(1), pixel: 2, row: stride },
            ]),
            PLANAR => {
                let v = y.saturating_add(half.saturating_mul(self.rows.div_ceil(2)));
                Ok([Plane { at: 0, pixel: 1, row: stride }, Plane { at: y, pixel: 1, row: half }, Plane { at: v, pixel: 1, row: half }])
            }
            f => Err(format!("colours in the unknown format {f:#x}")),
        }
    }

    /// The picture in `data`, or why the app cannot read it.
    pub fn picture<'a>(&self, data: &'a [u8]) -> Result<Picture<'a>, String> {
        let [y, u, v] = self.planes()?;
        // The colours have half the size: a picture starts at an even place.
        if !self.left.is_multiple_of(2) || !self.top.is_multiple_of(2) {
            return Err("a picture at an odd place".into());
        }
        let from = |p: Plane, x: usize, row: usize| {
            let at = row.checked_mul(p.row)?.checked_add(x.checked_mul(p.pixel)?)?.checked_add(p.at)?;
            data.get(at..)
        };
        let short = || format!("a picture of only {} bytes", data.len());
        let (x, row) = (self.left / 2, self.top / 2);
        let bright = from(y, self.left, self.top).ok_or_else(short)?;
        let blue = from(u, x, row).ok_or_else(short)?;
        let chroma = match (y.pixel, u.pixel, v.pixel) {
            (1, 2, 2) if v.at == u.at + 1 && u.row == v.row => Chroma::Nv12 { uv: blue, stride: u.row },
            (1, 1, 1) => Chroma::I420 { u: blue, v: from(v, x, row).ok_or_else(short)?, u_stride: u.row, v_stride: v.row },
            _ => return Err("a picture of a kind that the app cannot read".into()),
        };
        Ok(Picture { size: self.size, y: bright, y_stride: y.row, chroma })
    }
}

/// `MediaImage2`: type, planes, width, height, bits, bits in memory, then for each plane its
/// offset, the two steps, and how much smaller it is across and down. Null: not YUV 4:2:0 with 8 bits.
fn image(data: &[u8]) -> Option<[Plane; 3]> {
    let n = |i: usize| Some(u32::from_ne_bytes(data.get(i * 4..i * 4 + 4)?.try_into().ok()?) as usize);
    if (n(0)?, n(1)?, n(4)?, n(5)?) != (1, 3, 8, 8) {
        return None;
    }
    let plane = |p: usize, smaller: usize| {
        let i = 6 + p * 5;
        let step = |i: usize| i32::try_from(n(i)?).ok().and_then(|s| usize::try_from(s).ok());
        ((n(i + 3)?, n(i + 4)?) == (smaller, smaller)).then_some(Plane { at: n(i)?, pixel: step(i + 1)?, row: step(i + 2)? })
    };
    Some([plane(0, 1)?, plane(1, 2)?, plane(2, 2)?])
}
