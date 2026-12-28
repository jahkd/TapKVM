//! The colours of a decoded picture, for each decoder of each app.
//!
//! The stream says how its colours were made: BT.601 or BT.709, limited or full range. A stream
//! that says nothing is BT.601 with limited range. The picture must not change when the decoder
//! does, so all decoders that give their pictures to an app use the code here.

/// How the colours of a stream were made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    /// BT.709, else BT.601.
    pub bt709: bool,
    /// 0 to 255, else 16 to 235.
    pub full: bool,
}

/// A decoded picture. The strides are the bytes from one row to the next.
pub struct Picture<'a> {
    pub size: (usize, usize),
    pub y: &'a [u8],
    pub y_stride: usize,
    pub chroma: Chroma<'a>,
}

/// Blue and red, at half the size.
#[derive(Clone, Copy)]
pub enum Chroma<'a> {
    /// In one plane, in turn (graphics chips).
    Nv12 { uv: &'a [u8], stride: usize },
    /// In two planes (OpenH264).
    I420 { u: &'a [u8], v: &'a [u8], u_stride: usize, v_stride: usize },
}

/// H.264 has no larger pictures. The limit keeps the products below in 32 bits.
const LARGEST: usize = 16384;
/// Pictures with more pixels than this use some cores.
const ONE_THREAD: usize = 1920 * 1200;

impl<'a> Picture<'a> {
    /// NV12 with no space between the rows. `None`: the bytes do not fit the size.
    pub fn nv12(data: &'a [u8], size: (usize, usize)) -> Option<Self> {
        let (w, h) = size;
        if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || w > LARGEST || h > LARGEST || data.len() != w * h * 3 / 2 {
            return None;
        }
        let (y, uv) = data.split_at(w * h);
        Some(Self { size, y, y_stride: w, chroma: Chroma::Nv12 { uv, stride: w } })
    }

    /// Are all the rows there?
    fn is_whole(&self) -> bool {
        let (w, h) = self.size;
        let holds = |len: usize, stride: usize, w: usize, h: usize| stride >= w && stride <= 1 << 20 && len >= stride * (h - 1) + w;
        if w == 0 || h == 0 || w > LARGEST || h > LARGEST || !holds(self.y.len(), self.y_stride, w, h) {
            return false;
        }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        match self.chroma {
            Chroma::Nv12 { uv, stride } => holds(uv.len(), stride, 2 * cw, ch),
            Chroma::I420 { u, v, u_stride, v_stride } => holds(u.len(), u_stride, cw, ch) && holds(v.len(), v_stride, cw, ch),
        }
    }

    /// The picture as RGBA, opaque. False: the sizes do not fit, and `rgba` stays as it is.
    pub fn to_rgba(&self, colours: Colours, rgba: &mut Vec<u8>) -> bool {
        if !self.is_whole() {
            return false;
        }
        let (w, h) = self.size;
        rgba.resize(w * h * 4, 0);
        let threads = if w * h > ONE_THREAD { std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) } else { 1 };
        // Two rows of the picture use one row of colour.
        let rows = h.div_ceil(2).div_ceil(threads) * 2;
        std::thread::scope(|s| {
            for (n, out) in rgba.chunks_mut(rows * w * 4).enumerate() {
                if (n + 1) * rows >= h {
                    self.rows(n * rows, colours, out);
                } else {
                    s.spawn(move || self.rows(n * rows, colours, out));
                }
            }
        });
        true
    }

    /// The rows from `first` on, as many as fit in `out`.
    fn rows(&self, first: usize, c: Colours, out: &mut [u8]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2, asked above. The function itself is safe code.
            return unsafe { self.rows_avx2(first, c, out) };
        }
        self.rows_any(first, c, out);
    }

    /// The same code, compiled for processors with AVX2.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn rows_avx2(&self, first: usize, c: Colours, out: &mut [u8]) {
        self.rows_any(first, c, out);
    }

    #[inline(always)]
    fn rows_any(&self, first: usize, c: Colours, out: &mut [u8]) {
        let f = Factors::of(c);
        let w = self.size.0;
        let cw = w.div_ceil(2);
        // What the colour adds to each pixel of a row. 16 pixels at a time: the last ones can be fewer.
        let mut colours = vec![[[0i16; 16]; 3]; w.div_ceil(16)];
        for (n, out) in out.chunks_mut(8 * w).enumerate() {
            let row = first / 2 + n;
            match self.chroma {
                Chroma::Nv12 { uv, stride } => {
                    for (colours, uv) in colours.iter_mut().zip(uv[row * stride..][..2 * cw].chunks(16)) {
                        let (mut u, mut v) = ([0; 8], [0; 8]);
                        for ((u, v), uv) in u.iter_mut().zip(&mut v).zip(uv.as_chunks::<2>().0) {
                            [*u, *v] = *uv;
                        }
                        *colours = f.chroma(&u, &v);
                    }
                }
                Chroma::I420 { u, v, u_stride, v_stride } => {
                    let (u, v) = (&u[row * u_stride..][..cw], &v[row * v_stride..][..cw]);
                    for ((colours, u), v) in colours.iter_mut().zip(u.chunks(8)).zip(v.chunks(8)) {
                        *colours = f.chroma(&whole(u), &whole(v));
                    }
                }
            }
            for (i, out) in out.chunks_mut(4 * w).enumerate() {
                let y = &self.y[(2 * row + i) * self.y_stride..][..w];
                for ((y, colours), out) in y.chunks(16).zip(&colours).zip(out.chunks_mut(64)) {
                    match out.as_mut_array::<64>() {
                        Some(out) => f.pixels(&whole(y), colours, out),
                        None => {
                            let mut all = [0; 64];
                            f.pixels(&whole(y), colours, &mut all);
                            out.copy_from_slice(&all[..out.len()]);
                        }
                    }
                }
            }
        }
    }
}

/// The last part of a row can be shorter than the others: zeros in its place.
#[inline(always)]
fn whole<const N: usize>(part: &[u8]) -> [u8; N] {
    part.first_chunk().copied().unwrap_or_else(|| {
        let mut all = [0; N];
        all[..part.len()].copy_from_slice(part);
        all
    })
}

/// The high half of a product, as the vector instructions make it.
#[inline(always)]
fn mul(a: i16, b: i16) -> i16 {
    ((a as i32 * b as i32) >> 16) as i16
}

/// The numbers of one standard, in 1/32768. Whole parts are not in them: brightness and red have
/// 1 more, and blue has 2 more.
struct Factors {
    black: i16,
    gain: i16,
    r_v: i16,
    g_u: i16,
    g_v: i16,
    b_u: i16,
}

impl Factors {
    const fn of(c: Colours) -> Self {
        // How much of white is red and blue.
        let (kr, kb) = if c.bt709 { (0.2126, 0.0722) } else { (0.299, 0.114) };
        let (black, luma, chroma) = if c.full { (0, 1.0, 1.0) } else { (16, 255.0 / 219.0, 255.0 / 224.0) };
        let kg = 1.0 - kr - kb;
        let (r, b) = (2.0 * (1.0 - kr) * chroma, 2.0 * (1.0 - kb) * chroma);
        const fn part(x: f64) -> i16 {
            let x = x * 32768.0;
            (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i16
        }
        Self { black, gain: part(luma - 1.0), r_v: part(r - 1.0), g_u: part(-b * kb / kg), g_v: part(-r * kr / kg), b_u: part(b - 2.0) }
    }

    /// 16 pixels of one row. Plain loops over arrays: the compiler makes vector instructions of them.
    #[inline(always)]
    fn pixels(&self, y: &[u8; 16], [red, green, blue]: &[[i16; 16]; 3], out: &mut [u8; 64]) {
        let mut light = [0i16; 16];
        for i in 0..16 {
            let y = y[i] as i16 - self.black;
            // Half a step more: the nearest number, not the one below.
            light[i] = y * 64 + mul(y << 7, self.gain) + 32;
        }
        let byte = |light: i16, colour: i16| (light.saturating_add(colour) >> 6).clamp(0, 255) as u16;
        let (mut rg, mut ba) = ([0u16; 16], [0u16; 16]);
        for i in 0..16 {
            rg[i] = byte(light[i], red[i]) | byte(light[i], green[i]) << 8;
            ba[i] = byte(light[i], blue[i]) | 255 << 8;
        }
        for ((out, rg), ba) in out.as_chunks_mut::<4>().0.iter_mut().zip(rg).zip(ba) {
            let ([r, g], [b, a]) = (rg.to_le_bytes(), ba.to_le_bytes());
            *out = [r, g, b, a];
        }
    }

    /// 8 pairs of blue and red: what they add to the 16 pixels of a row, in red, green and blue.
    #[inline(always)]
    fn chroma(&self, u: &[u8; 8], v: &[u8; 8]) -> [[i16; 16]; 3] {
        let mut half = [[0i16; 8]; 3];
        for i in 0..8 {
            let (u, v) = (u[i] as i16 - 128, v[i] as i16 - 128);
            half[0][i] = v * 64 + mul(v << 7, self.r_v);
            half[1][i] = mul(v << 7, self.g_v) + mul(u << 7, self.g_u);
            half[2][i] = u * 128 + mul(u << 7, self.b_u);
        }
        let mut whole = [[0i16; 16]; 3];
        for (whole, half) in whole.iter_mut().zip(&half) {
            for i in 0..16 {
                whole[i] = half[i / 2];
            }
        }
        whole
    }
}

#[cfg(test)]
#[path = "yuv_tests.rs"]
mod tests;
