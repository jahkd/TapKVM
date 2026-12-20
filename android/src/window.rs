//! The picture into the screen's surface: each decoded frame (RGBA) is
//! copied into the window's buffer, row by row, because the buffer's rows
//! can be wider than the picture (its stride).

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

#[cfg(target_os = "android")]
pub use android::Window;

#[cfg(target_os = "android")]
mod android {
    use crate::live::Frame;
    use ndk::hardware_buffer_format::HardwareBufferFormat;
    use ndk::native_window::NativeWindow;
    use std::sync::{Arc, Mutex};

    /// The surface the viewer shows the picture on, while there is one.
    #[derive(Clone, Default)]
    pub struct Window(Arc<Mutex<Option<NativeWindow>>>);

    impl Window {
        pub fn set(&self, w: Option<NativeWindow>) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = w;
        }

        /// Draw one picture. The window scales the buffer to the view's size.
        pub fn draw(&self, f: &Frame) {
            let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let Some(win) = guard.as_ref() else { return };
            if win.set_buffers_geometry(f.w as i32, f.h as i32, Some(HardwareBufferFormat::R8G8B8A8_UNORM)).is_err() {
                return;
            }
            let Ok(mut buf) = win.lock(None) else { return };
            if buf.width() != f.w || buf.height() != f.h {
                return;
            }
            let stride = buf.stride();
            let len = stride * f.h * 4;
            // SAFETY: the locked buffer holds `stride` × `height` pixels of 4 bytes
            // (R8G8B8A8, set above), and stays locked while the guard lives.
            let dst = unsafe { std::slice::from_raw_parts_mut(buf.bits().cast::<u8>(), len) };
            super::copy_rows(&f.rgba, f.w, f.h, dst, stride);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::copy_rows;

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
}
