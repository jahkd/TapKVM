//! Where the screens may draw: the window minus the status bar, navigation
//! bar, display cut-out and on-screen keyboard.
//!
//! NativeActivity's content rect stopped being enough on Android 15: apps that
//! target SDK 35 or later always draw edge to edge there, and the content rect
//! is then the whole window, status bar included (the menu button sat on the
//! clock). The activity also reports the system's insets (`nativeInsets`), and
//! the safe area is the smaller of the two.

use std::sync::Mutex;

/// Left, top, right, bottom, in pixels, as the activity last reported them.
static INSETS: Mutex<Option<[i32; 4]>> = Mutex::new(None);

/// From the activity's insets listener (any thread).
pub fn set_insets(px: [i32; 4]) {
    *INSETS.lock().unwrap_or_else(|e| e.into_inner()) = Some(px);
}

pub fn insets() -> Option<[i32; 4]> {
    *INSETS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The safe area in pixels (left, top, right, bottom) for a window of
/// `width`×`height`: inside both the content rect and the insets.
pub fn area(width: i32, height: i32, content: [i32; 4], insets: Option<[i32; 4]>) -> [i32; 4] {
    let mut r = [content[0].max(0), content[1].max(0), content[2].min(width), content[3].min(height)];
    if let Some([l, t, rt, b]) = insets {
        r[0] = r[0].max(l.max(0));
        r[1] = r[1].max(t.max(0));
        r[2] = r[2].min(width - rt.max(0));
        r[3] = r[3].min(height - b.max(0));
    }
    // A keyboard taller than the window, or bad numbers, must not give a negative size.
    r[2] = r[2].max(r[0]);
    r[3] = r[3].max(r[1]);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Android 15+, edge to edge: the content rect is the whole window, and only
    /// the insets keep the screens off the status bar and the gesture bar.
    #[test]
    fn edge_to_edge_uses_the_insets() {
        assert_eq!(area(1080, 2400, [0, 0, 1080, 2400], Some([0, 120, 0, 63])), [0, 120, 1080, 2337]);
    }

    /// Android 13/14: the content rect already leaves the bars out; matching insets change nothing.
    #[test]
    fn a_content_rect_that_leaves_the_bars_out_is_kept() {
        assert_eq!(area(1080, 2400, [0, 63, 1080, 2274], Some([0, 63, 0, 126])), [0, 63, 1080, 2274]);
        assert_eq!(area(1080, 2400, [0, 63, 1080, 2274], None), [0, 63, 1080, 2274]);
    }

    /// Landscape with the cut-out on the left, and the keyboard open.
    #[test]
    fn cut_out_and_keyboard() {
        assert_eq!(area(2400, 1080, [0, 0, 2400, 1080], Some([96, 0, 0, 700])), [96, 0, 2400, 380]);
    }

    /// Nonsense never yields a negative size.
    #[test]
    fn never_negative() {
        let r = area(1080, 2400, [0, 0, 1080, 2400], Some([0, 2000, 0, 2000]));
        assert!(r[2] >= r[0] && r[3] >= r[1], "{r:?}");
    }
}
