//! Recording the open stream on the phone (D227), with the recorder of the desktop client.
//! The file grows in a folder of the app. When it is complete, the screens copy it to
//! Movies/TapKVM. A file that the end of the app cut off is complete up to its last seconds.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;
use tapkvm_proto::record::{Recorder, Saved};
use tapkvm_proto::{FrameHeader, MediaKind, flags};

/// The recording of one stream. Each stream has its own, so that a stream that just ended
/// puts nothing into the recording of the next one.
#[derive(Default)]
pub struct Recording(Mutex<State>);

#[derive(Default)]
struct State {
    on: Option<(Recorder, Instant)>,
    generation: Option<u16>,
    /// The connection is new: wait for a keyframe.
    gap: bool,
    failed: Option<String>,
}

impl Recording {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn start(&self, dir: &Path, name: &str, sound: bool) -> Result<(), String> {
        let app = crate::app::get();
        let app = format!("tapkvm-{} {}", app.system.to_lowercase(), app.version);
        let r = Recorder::start(dir, name, &app, sound).map_err(|e| e.to_string())?;
        self.state().on = Some((r, Instant::now()));
        Ok(())
    }

    /// How long the recording runs, in seconds. `None` without one.
    pub fn seconds(&self) -> Option<u64> {
        self.state().on.as_ref().map(|(_, t)| t.elapsed().as_secs())
    }

    /// A new connection to the box.
    pub fn connected(&self) {
        self.state().gap = true;
    }

    /// A binary message of the stream. A failed write ends the recording.
    pub fn packet(&self, message: &[u8]) {
        let s = &mut *self.state();
        let Ok((h, data)) = FrameHeader::decode(message) else { return };
        let video = h.kind == MediaKind::Video;
        let mut gap = false;
        if video {
            gap = std::mem::take(&mut s.gap) || h.flags & flags::DISCONTINUITY != 0 || s.generation.is_some_and(|g| g != h.generation);
            s.generation = Some(h.generation);
        }
        let Some((r, _)) = &mut s.on else { return };
        let wrote = if video { r.video(h.is_keyframe(), gap, h.pts_us, data) } else { r.audio(h.pts_us, data) };
        if let Err(e) = wrote {
            log::warn!("tapkvm: the recording stopped: {e}");
            s.failed = Some(format!("The recording stopped: {e}."));
            let _ = s.on.take().map(|(r, _)| r.finish());
        }
    }

    /// Complete the file. `None` when nothing was recorded.
    pub fn finish(&self) -> Option<Result<Saved, String>> {
        let (r, _) = self.state().on.take()?;
        Some(r.finish().map_err(|e| e.to_string()))
    }

    /// Why the recording ended by itself: said once.
    pub fn failed(&self) -> Option<String> {
        self.state().failed.take()
    }
}

/// The files that grow, and the complete ones, in the folder of the app.
pub fn growing(folder: &Path) -> PathBuf {
    folder.join("now")
}

/// Move what is in [`growing`] to the complete files, and list those. Only while nothing is recorded.
pub fn complete(folder: &Path) -> Vec<PathBuf> {
    let files = |dir: &Path| -> Vec<PathBuf> {
        let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).collect();
        all.sort();
        all
    };
    let done = folder.join("done");
    if let Err(e) = std::fs::create_dir_all(&done) {
        log::warn!("tapkvm: no folder for recordings: {e}");
    }
    for f in files(&growing(folder)) {
        // The app ended before the first picture: nothing is in it.
        let empty = f.metadata().is_ok_and(|m| m.len() == 0);
        let r = match f.file_name() {
            Some(name) if !empty => std::fs::rename(&f, done.join(name)),
            _ => std::fs::remove_file(&f),
        };
        if let Err(e) = r {
            log::warn!("tapkvm: a recording stays where it is: {e}");
        }
    }
    files(&done)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tapkvm_proto::samples::COLOURS;

    pub fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tapkvm-mobile-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    pub fn picture(ms: u64, generation: u16) -> Vec<u8> {
        FrameHeader { kind: MediaKind::Video, flags: flags::KEYFRAME, generation, pts_us: ms * 1000 }.encode(COLOURS[4].data)
    }

    fn delta(ms: u64, generation: u16) -> Vec<u8> {
        FrameHeader { kind: MediaKind::Video, flags: 0, generation, pts_us: ms * 1000 }.encode(&[0, 0, 1, 0x41, 1])
    }

    fn sound(ms: u64) -> Vec<u8> {
        FrameHeader { kind: MediaKind::Audio, flags: 0, generation: 1, pts_us: ms * 1000 }.encode(&[0xfc, 0xff, 0xfe])
    }

    #[test]
    fn a_stream_is_recorded_with_its_sound() {
        let d = folder("whole");
        let r = Recording::default();
        r.packet(&picture(0, 1));
        assert_eq!((r.seconds(), r.finish().is_none()), (None, true), "nothing before the start");
        r.start(&growing(&d), "tapkvm-a", true).unwrap();
        assert_eq!(r.seconds(), Some(0));
        r.packet(&delta(10, 1));
        r.packet(&picture(20, 1));
        r.packet(&sound(25));
        r.packet(&delta(53, 1));
        // The encoder of the box started again, and then the phone lost the connection:
        // each time, a picture that refers to a lost one is left out.
        r.packet(&delta(86, 2));
        r.packet(&picture(120, 2));
        r.connected();
        r.packet(&delta(150, 2));
        r.packet(&picture(180, 2));
        r.packet(b"no message of a box");
        let saved = r.finish().unwrap().unwrap();
        assert_eq!((saved.frames, saved.audio_packets), (4, 1));
        assert_eq!(complete(&d), [d.join("done/tapkvm-a.mkv")]);
        assert_eq!(std::fs::read_dir(growing(&d)).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Android ended the app during a recording: the next start keeps what is there.
    #[test]
    fn a_recording_that_was_cut_off_is_kept() {
        let d = folder("cut");
        std::fs::create_dir_all(growing(&d)).unwrap();
        std::fs::write(growing(&d).join("tapkvm-b.mkv"), b"up to the last cluster").unwrap();
        std::fs::write(growing(&d).join("tapkvm-c.mkv"), b"").unwrap();
        assert_eq!(complete(&d), [d.join("done/tapkvm-b.mkv")], "not the empty one");
        assert_eq!(complete(&d).len(), 1, "until the screens copied it");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `/dev/full` is a disk without room.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_phone_ends_the_recording_and_says_why() {
        let d = folder("full");
        let r = Recording::default();
        r.start(&d, "tapkvm-d", false).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
        r.state().on.as_mut().unwrap().0.replace_file(file);
        r.packet(&picture(0, 1));
        assert_eq!(r.seconds(), None);
        let why = r.failed().unwrap();
        assert!(why.starts_with("The recording stopped: ") && why.contains("space"), "{why}");
        assert_eq!(r.failed(), None, "said once");
        let _ = std::fs::remove_dir_all(&d);
    }
}
