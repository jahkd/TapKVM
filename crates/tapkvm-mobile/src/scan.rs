//! Reading QR codes from the camera or a picture: a grey image (the camera's
//! luma plane, or a picture's pixels), turned upright and made small enough to
//! read quickly, then decoded by `rqrr` (pure Rust; nothing leaves the phone).

/// A grey image, one byte a pixel, row after row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Gray {
    /// The camera's luma plane: `stride` bytes a row (rows may carry padding).
    pub fn from_luma(y: &[u8], w: usize, h: usize, stride: usize) -> Option<Gray> {
        if w == 0 || h == 0 || stride < w || y.len() < stride * (h - 1) + w {
            return None;
        }
        let px = (0..h).flat_map(|r| &y[r * stride..r * stride + w]).copied().collect();
        Some(Gray { w, h, px })
    }

    /// A picture's pixels as Android gives them (`0xAARRGGBB`), grey as the eye weighs colours.
    pub fn from_argb(argb: &[i32], w: usize, h: usize) -> Option<Gray> {
        if w == 0 || h == 0 || argb.len() < w * h {
            return None;
        }
        let px = argb[..w * h]
            .iter()
            .map(|&p| {
                let [_, r, g, b] = p.to_be_bytes();
                ((77 * r as u32 + 150 * g as u32 + 29 * b as u32) >> 8) as u8
            })
            .collect();
        Some(Gray { w, h, px })
    }

    /// Turned clockwise by 0, 90, 180 or 270 degrees (the camera sensor's angle).
    pub fn rotated(&self, degrees: i32) -> Gray {
        let (w, h) = (self.w, self.h);
        let at = |r: usize, c: usize| self.px[r * w + c];
        match degrees.rem_euclid(360) {
            90 => Gray { w: h, h: w, px: (0..w).flat_map(|r| (0..h).map(move |c| at(h - 1 - c, r))).collect() },
            180 => Gray { w, h, px: self.px.iter().rev().copied().collect() },
            270 => Gray { w: h, h: w, px: (0..w).flat_map(|r| (0..h).map(move |c| at(c, w - 1 - r))).collect() },
            _ => self.clone(),
        }
    }

    /// At most `max` pixels on its longer side (each one the average of the
    /// pixels it covers), for a quick read; never made larger.
    pub fn smaller(&self, max: usize) -> Gray {
        let long = self.w.max(self.h);
        if long <= max || max == 0 {
            return self.clone();
        }
        let (w, h) = ((self.w * max / long).max(1), (self.h * max / long).max(1));
        let mut px = Vec::with_capacity(w * h);
        for oy in 0..h {
            let (y0, y1) = (oy * self.h / h, ((oy + 1) * self.h / h).max(oy * self.h / h + 1));
            for ox in 0..w {
                let (x0, x1) = (ox * self.w / w, ((ox + 1) * self.w / w).max(ox * self.w / w + 1));
                let sum: u32 = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y, x))).map(|(y, x)| self.px[y * self.w + x] as u32).sum();
                px.push((sum / ((y1 - y0) * (x1 - x0)) as u32) as u8);
            }
        }
        Gray { w, h, px }
    }
}

/// The sizes an image is read at, largest first: one size can miss a code whose
/// modules fall between pixels, another then reads it.
const SIZES: [usize; 4] = [1600, 1200, 900, 640];

/// The QR codes in a camera frame or a picture, read at the first size that finds one.
pub fn read(g: &Gray) -> Vec<String> {
    let long = g.w.max(g.h);
    let mut tried = Vec::new();
    for max in SIZES {
        let size = max.min(long);
        if tried.contains(&size) {
            continue;
        }
        tried.push(size);
        let found = codes(&g.smaller(size));
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// The text of every QR code in the image, at its size.
pub fn codes(g: &Gray) -> Vec<String> {
    if g.w == 0 || g.h == 0 || g.px.len() < g.w * g.h {
        return Vec::new();
    }
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(g.w, g.h, |x, y| g.px[y * g.w + x]);
    let mut out: Vec<String> = Vec::new();
    for grid in img.detect_grids() {
        if let Ok((_, text)) = grid.decode()
            && !out.contains(&text)
        {
            out.push(text);
        }
    }
    out
}

/// A camera frame (its luma plane): the view to show, upright and at most 480
/// pixels, and the codes read in it (QR codes read the same way round).
pub fn camera_frame(y: &[u8], w: usize, h: usize, stride: usize, rotation: i32) -> Option<(Gray, Vec<String>)> {
    let g = Gray::from_luma(y, w, h, stride)?;
    let found = read(&g);
    Some((g.smaller(480).rotated(rotation), found))
}

/// A picture chosen or shared to TapKVM (Android's pixels): the codes in it.
pub fn picture(argb: &[i32], w: usize, h: usize) -> Vec<String> {
    Gray::from_argb(argb, w, h).map(|g| read(&g)).unwrap_or_default()
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
