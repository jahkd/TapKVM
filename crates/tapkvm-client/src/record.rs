//! Recording what the box sends (D144): the picture as raw H.264 (Annex B:
//! play with VLC or mpv, or remux with ffmpeg) and the sound as Ogg/Opus,
//! from the first keyframe on. The window's Record button feeds it the stream
//! it is already showing; the test client (`tapkvm-test-client record`) its own.

use crate::ogg::OggOpusWriter;
use anyhow::Context;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A recording in progress.
pub struct Recorder {
    video_path: PathBuf,
    audio_path: PathBuf,
    video: BufWriter<std::fs::File>,
    audio: Option<OggOpusWriter<BufWriter<std::fs::File>>>,
    have_key: bool,
    frames: u64,
    audio_packets: u64,
    started: Instant,
}

/// A finished recording.
#[derive(Debug, PartialEq)]
pub struct Saved {
    pub video: PathBuf,
    /// `None` when no sound came.
    pub audio: Option<PathBuf>,
    pub frames: u64,
    pub audio_packets: u64,
    pub seconds: f64,
}

impl Recorder {
    /// Start `<dir>/<name>.h264` (and `.ogg` for sound), creating `dir`;
    /// `<name>-2`, `-3`, … when a recording of that name is there already.
    pub fn start(dir: &Path, name: &str) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot record into {}", dir.display()))?;
        let mut stem = name.to_string();
        let mut n = 1;
        while dir.join(format!("{stem}.h264")).exists() || dir.join(format!("{stem}.ogg")).exists() {
            n += 1;
            stem = format!("{name}-{n}");
        }
        let video_path = dir.join(format!("{stem}.h264"));
        let audio_path = dir.join(format!("{stem}.ogg"));
        let create = |p: &Path| {
            std::fs::OpenOptions::new().write(true).create_new(true).open(p).with_context(|| format!("cannot record into {}", p.display()))
        };
        let video = BufWriter::new(create(&video_path)?);
        Ok(Recorder { video_path, audio_path, video, audio: None, have_key: false, frames: 0, audio_packets: 0, started: Instant::now() })
    }

    /// One picture frame; kept from the first keyframe on, and after a break
    /// in the stream (`discontinuity`) from the next one.
    pub fn video(&mut self, keyframe: bool, discontinuity: bool, data: &[u8]) -> std::io::Result<()> {
        if discontinuity {
            self.have_key = false;
        }
        if !self.have_key && !keyframe {
            return Ok(());
        }
        self.have_key = true;
        self.frames += 1;
        self.video.write_all(data)
    }

    /// One Opus packet; the sound file is made with the first.
    pub fn audio(&mut self, packet: &[u8]) -> std::io::Result<()> {
        if self.audio.is_none() {
            let f = std::fs::OpenOptions::new().write(true).create_new(true).open(&self.audio_path)?;
            self.audio = Some(OggOpusWriter::new(BufWriter::new(f), 2));
        }
        self.audio_packets += 1;
        self.audio.as_mut().map_or(Ok(()), |w| w.packet(packet))
    }

    /// Write out what is buffered and close the files.
    pub fn finish(mut self) -> anyhow::Result<Saved> {
        self.video.flush().with_context(|| format!("cannot write {}", self.video_path.display()))?;
        let audio = match self.audio.take() {
            Some(w) => {
                w.into_inner().flush().with_context(|| format!("cannot write {}", self.audio_path.display()))?;
                Some(self.audio_path.clone())
            }
            None => None,
        };
        Ok(Saved {
            video: self.video_path.clone(),
            audio,
            frames: self.frames,
            audio_packets: self.audio_packets,
            seconds: self.started.elapsed().as_secs_f64(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tapkvm-record-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_recording_starts_at_a_keyframe_and_keeps_picture_and_sound() {
        let d = dir("both");
        let mut r = Recorder::start(&d, "tapkvm-rec").unwrap();
        r.video(false, false, b"p0").unwrap(); // before the first keyframe: no use without it
        r.video(true, false, b"K1").unwrap();
        r.video(false, false, b"p1").unwrap();
        r.video(false, true, b"p2").unwrap(); // a break in the stream: wait for the next keyframe
        r.video(true, false, b"K2").unwrap();
        r.audio(&[0xfc, 1, 2]).unwrap();
        let saved = r.finish().unwrap();
        assert_eq!(saved.video, d.join("tapkvm-rec.h264"));
        assert_eq!(std::fs::read(&saved.video).unwrap(), b"K1p1K2");
        assert_eq!((saved.frames, saved.audio_packets), (3, 1));
        let audio = saved.audio.expect("sound was recorded");
        assert_eq!(audio, d.join("tapkvm-rec.ogg"));
        assert!(std::fs::read(&audio).unwrap().starts_with(b"OggS"), "an Ogg file");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_sound_leaves_no_sound_file_and_names_are_not_reused() {
        let d = dir("quiet");
        let mut r = Recorder::start(&d, "tapkvm-rec").unwrap();
        r.video(true, false, b"K").unwrap();
        let saved = r.finish().unwrap();
        assert_eq!(saved.audio, None);
        assert!(!d.join("tapkvm-rec.ogg").exists(), "no empty sound file");
        // A second recording with the same name doesn't overwrite the first.
        let r = Recorder::start(&d, "tapkvm-rec").unwrap();
        assert_eq!(r.finish().unwrap().video, d.join("tapkvm-rec-2.h264"));
        assert_eq!(std::fs::read(d.join("tapkvm-rec.h264")).unwrap(), b"K");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_named() {
        let d = dir("blocked");
        std::fs::write(&d, b"a file, not a folder").unwrap();
        let Err(e) = Recorder::start(&d, "tapkvm-rec") else { panic!("recorded into a file") };
        let e = format!("{e:#}");
        assert!(e.contains(&d.display().to_string()), "{e}");
        let _ = std::fs::remove_file(&d);
    }
}
