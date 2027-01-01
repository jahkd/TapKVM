//! The rows of a picture in the memory of a graphics driver.

/// NV12 without the space that the driver leaves between and around the rows. `rows`: how
/// many rows of brightness are in `src`, before those of colour. `None`: the sizes do not fit.
pub fn packed(src: &[u8], pitch: usize, rows: usize, at: (usize, usize), size: (usize, usize)) -> Option<Vec<u8>> {
    let ((x, y), (w, h)) = (at, size);
    if w == 0 || h == 0 || [x, y, w, h].iter().any(|n| n % 2 != 0) || x.checked_add(w)? > pitch || y.checked_add(h)? > rows {
        return None;
    }
    let mut out = Vec::with_capacity(w.checked_mul(h)?.checked_mul(3)? / 2);
    let colour = rows.checked_add(y / 2)?;
    for row in (y..y + h).chain(colour..colour.checked_add(h / 2)?) {
        let from = row.checked_mul(pitch)?.checked_add(x)?;
        out.extend_from_slice(src.get(from..from.checked_add(w)?)?);
    }
    Some(out)
}
