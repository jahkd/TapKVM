//! Audio/video sync for the GUI player (pure logic, unit-tested).
//!
//! Every media frame carries `pts_us`, the server's monotonic clock at the
//! moment the unit arrived from the encoder; audio and video share that clock
//! (docs/PROTOCOL.md). The player shows video as soon as it is decoded, so the
//! video is the master clock and audio follows it:
//!
//! * the **video clock** is the pts of the most recently displayed frame,
//!   advanced by the wall-clock time since it was shown (between frames);
//! * the **audio clock** is the pts of the sample currently leaving the
//!   speaker, estimated as *pts of the last enqueued packet + its duration −
//!   duration of the audio still queued*;
//! * if audio runs more than [`AHEAD_TOLERANCE_US`] ahead of the picture,
//!   silence is inserted ([`SyncAction::Pad`]); if it lags more than
//!   [`BEHIND_TOLERANCE_US`], queued samples are dropped ([`SyncAction::Drop`]).
//!   Inside that dead band nothing is touched, so steady playback is never
//!   disturbed. The band is asymmetric because sound that leads the picture is
//!   noticed sooner than sound that trails it.
//! * if no frame was shown for [`MAX_VIDEO_AGE_US`] (video stalled, frozen
//!   last picture), audio plays on arrival instead of chasing a stale clock.
//!
//! The player resets the clocks on DISCONTINUITY, generation change and pause.

/// Audio may lead the picture by this much before silence is inserted.
pub const AHEAD_TOLERANCE_US: i64 = 40_000;
/// Audio may trail the picture by this much before samples are dropped.
pub const BEHIND_TOLERANCE_US: i64 = 80_000;
/// Older video clock than this = video stalled; don't sync to it.
pub const MAX_VIDEO_AGE_US: u64 = 500_000;
/// The video clock is extrapolated at most this far past the last frame.
pub const MAX_EXTRAPOLATE_US: u64 = 100_000;
/// Largest silence inserted in one correction.
pub const MAX_PAD_US: i64 = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    /// In sync (inside the dead band) or nothing to sync to.
    Keep,
    /// Audio is late: drop this many queued frames (samples per channel).
    Drop(usize),
    /// Audio is early: insert this many frames of silence before the queue.
    Pad(usize),
}

fn us_to_frames(us: i64, rate: u32) -> usize {
    (us.max(0) as u128 * rate as u128 / 1_000_000) as usize
}

/// Duration of `frames` samples per channel at `rate` Hz, in microseconds.
pub fn frames_to_us(frames: usize, rate: u32) -> u64 {
    if rate == 0 { 0 } else { (frames as u128 * 1_000_000 / rate as u128) as u64 }
}

/// Pts of the sample now being played: the end of the last enqueued packet
/// minus whatever is still waiting in the output queue.
pub fn audio_playing_pts(last_packet_pts: u64, packet_duration_us: u64, queued_frames: usize, rate: u32) -> u64 {
    (last_packet_pts + packet_duration_us).saturating_sub(frames_to_us(queued_frames, rate))
}

/// Decide how to correct audio so it follows the displayed video.
///
/// * `audio_playing_pts` — from [`audio_playing_pts`];
/// * `video_shown_pts` — pts of the last displayed frame;
/// * `video_age_us` — wall-clock time since that frame was displayed;
/// * `rate` — output sample rate (frames per second).
pub fn sync_action(audio_playing_pts: u64, video_shown_pts: u64, video_age_us: u64, rate: u32) -> SyncAction {
    if video_age_us > MAX_VIDEO_AGE_US || rate == 0 {
        return SyncAction::Keep;
    }
    let video_now = video_shown_pts.saturating_add(video_age_us.min(MAX_EXTRAPOLATE_US));
    // > 0: audio is ahead of the picture (plays too early).
    let diff = audio_playing_pts as i128 - video_now as i128;
    let diff = diff.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
    if diff > AHEAD_TOLERANCE_US {
        SyncAction::Pad(us_to_frames(diff.min(MAX_PAD_US), rate))
    } else if diff < -BEHIND_TOLERANCE_US {
        SyncAction::Drop(us_to_frames(diff.saturating_neg(), rate))
    } else {
        SyncAction::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: u32 = 48_000;
    const T: u64 = 10_000_000_000; // arbitrary server clock origin

    #[test]
    fn dead_band_keeps() {
        assert_eq!(sync_action(T, T, 0, R), SyncAction::Keep);
        assert_eq!(sync_action(T + 40_000, T, 0, R), SyncAction::Keep, "40 ms ahead is tolerated");
        assert_eq!(sync_action(T - 80_000, T, 0, R), SyncAction::Keep, "80 ms behind is tolerated");
    }

    #[test]
    fn audio_ahead_pads_with_silence() {
        assert_eq!(sync_action(T + 100_000, T, 0, R), SyncAction::Pad(4_800));
        // capped per correction
        assert_eq!(sync_action(T + 2_000_000, T, 0, R), SyncAction::Pad(12_000));
    }

    #[test]
    fn audio_behind_drops() {
        assert_eq!(sync_action(T - 200_000, T, 0, R), SyncAction::Drop(9_600));
        assert_eq!(sync_action(T - 100_000, T, 0, 44_100), SyncAction::Drop(4_410));
    }

    #[test]
    fn video_clock_is_extrapolated_between_frames() {
        // Frame shown 30 ms ago: the picture is now at T+30 ms, so audio at T+60 ms is in band…
        assert_eq!(sync_action(T + 60_000, T, 30_000, R), SyncAction::Keep);
        // …and audio at T is only 30 ms behind.
        assert_eq!(sync_action(T - 60_000, T, 30_000, R), SyncAction::Drop(4_320));
        // Extrapolation is capped at 100 ms.
        assert_eq!(sync_action(T, T, 400_000, R), SyncAction::Drop(4_800));
    }

    #[test]
    fn stalled_video_is_ignored() {
        assert_eq!(sync_action(T - 5_000_000, T, MAX_VIDEO_AGE_US + 1, R), SyncAction::Keep);
        assert_eq!(sync_action(T, T, 0, 0), SyncAction::Keep);
    }

    #[test]
    fn playing_pts_estimate() {
        // 20 ms packet at T, 100 ms (4 800 frames) still queued → playing T − 80 ms.
        assert_eq!(audio_playing_pts(T, 20_000, 4_800, R), T - 80_000);
        assert_eq!(audio_playing_pts(T, 20_000, 0, R), T + 20_000);
        assert_eq!(audio_playing_pts(0, 0, 48_000, R), 0, "saturates");
        assert_eq!(frames_to_us(960, R), 20_000);
        assert_eq!(frames_to_us(5, 0), 0);
    }

    #[test]
    fn correction_converges_to_zero_offset() {
        // Applying the suggested correction to the queue brings the estimate into the band.
        let mut queued = 2_400usize; // 50 ms
        let video = T;
        let packet_pts = T + 300_000; // audio 300 ms ahead of the picture
        for _ in 0..5 {
            let a = audio_playing_pts(packet_pts, 20_000, queued, R);
            match sync_action(a, video, 0, R) {
                SyncAction::Pad(n) => queued += n,
                SyncAction::Drop(n) => queued -= n.min(queued),
                SyncAction::Keep => break,
            }
        }
        let a = audio_playing_pts(packet_pts, 20_000, queued, R);
        assert_eq!(sync_action(a, video, 0, R), SyncAction::Keep);
        assert!((a as i64 - video as i64).abs() <= AHEAD_TOLERANCE_US);
    }
}
