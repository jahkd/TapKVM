//! Recording what the box sends (D144, D227): the picture and the sound in one Matroska file
//! (`.mkv`), as they arrive, from the first keyframe on. The desktop client and the Android app
//! give it the stream that they show.

use crate::mkv::{self, MkvWriter, VideoTrack};
use std::fs::File;
use std::io::{BufWriter, Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A recording in progress.
pub struct Recorder {
    dir: PathBuf,
    name: String,
    app: String,
    sound: bool,
    /// The files, the last one open.
    files: Vec<PathBuf>,
    out: Out,
    /// The parameter sets of the open file. Other ones need a new file.
    sets: Option<(Vec<u8>, Vec<u8>)>,
    /// Time in the open file = time of the box + this, in microseconds.
    offset: i64,
    /// The newest time in the open file.
    last: i64,
    audio_next: Option<u64>,
    have_key: bool,
    frames: u64,
    audio_packets: u64,
    started: Instant,
}

enum Out {
    /// Made, but empty until the first keyframe says what the picture is.
    Empty(File),
    Open(MkvWriter<BufWriter<File>>),
    /// A write failed.
    Closed,
}

/// A finished recording.
#[derive(Debug, PartialEq)]
pub struct Saved {
    /// More than one when the picture changed its size.
    pub files: Vec<PathBuf>,
    pub frames: u64,
    /// 0 when no sound came.
    pub audio_packets: u64,
    pub seconds: f64,
}

/// A jump of the time of the box by more than this is another clock: the box started again.
const JUMP_US: i64 = 60_000_000;
/// The time between the last picture of the old clock and the first of the new one.
const STEP_US: i64 = 40_000;

/// A time of the box, small enough for sums: a box can send any number.
fn usec(pts_us: u64) -> i64 {
    pts_us.min(1 << 60) as i64
}

fn named(p: &Path, e: Error) -> Error {
    Error::new(e.kind(), format!("cannot record into {}: {e}", p.display()))
}

impl Recorder {
    /// Start `<dir>/<name>.mkv`, creating `dir`; `<name>-2`, `-3`, … when that name is there
    /// already. `app` goes into the file as the program that made it. `sound`: the box sends sound.
    pub fn start(dir: &Path, name: &str, app: &str, sound: bool) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(|e| named(dir, e))?;
        let (path, file) = create(dir, name)?;
        Ok(Recorder {
            dir: dir.into(),
            name: name.into(),
            app: app.into(),
            sound,
            files: vec![path],
            out: Out::Empty(file),
            sets: None,
            offset: 0,
            last: 0,
            audio_next: None,
            have_key: false,
            frames: 0,
            audio_packets: 0,
            started: Instant::now(),
        })
    }

    /// The pictures and the packets of sound so far.
    pub fn counted(&self) -> (u64, u64) {
        (self.frames, self.audio_packets)
    }

    /// Write to `file` from now on: a test gives one that takes nothing.
    #[cfg(any(test, feature = "test-support"))]
    pub fn replace_file(&mut self, file: File) {
        self.out = Out::Empty(file);
    }

    /// The time in the file for a time of the box.
    fn time(&mut self, pts_us: u64) -> i64 {
        let pts = usec(pts_us);
        let ts = pts + self.offset;
        if (ts - self.last).abs() <= JUMP_US {
            return ts;
        }
        self.audio_next = None;
        self.offset = self.last + STEP_US - pts;
        self.last + STEP_US
    }

    /// One picture frame; kept from the first keyframe on, and after a break
    /// in the stream (`discontinuity`) from the next one.
    pub fn video(&mut self, keyframe: bool, discontinuity: bool, pts_us: u64, data: &[u8]) -> Result<()> {
        if discontinuity {
            self.have_key = false;
        }
        if !self.have_key && !keyframe {
            return Ok(());
        }
        if keyframe
            && let Some(sets) = mkv::parameter_sets(data)
            && self.sets.as_ref() != Some(&sets)
        {
            self.open(data, &sets, pts_us)?;
            self.sets = Some(sets);
        }
        if !matches!(self.out, Out::Open(_)) {
            return Ok(()); // no picture that a player can read yet
        }
        self.have_key = true;
        let ts = self.time(pts_us).max(0);
        let Out::Open(w) = &mut self.out else { return Ok(()) };
        w.frame(mkv::VIDEO, ts as u64 / 1000, keyframe, &mkv::to_length_prefixed(data))?;
        self.last = self.last.max(ts);
        self.frames += 1;
        Ok(())
    }

    /// Write the header, in a new file when this one has a picture of another size.
    fn open(&mut self, key: &[u8], sets: &(Vec<u8>, Vec<u8>), pts_us: u64) -> Result<()> {
        let bad = || Error::new(ErrorKind::InvalidData, "the picture of the box has no size");
        let info = crate::h264::info(key).ok_or_else(bad)?;
        let avcc = mkv::avcc(&sets.0, &sets.1).ok_or_else(bad)?;
        let file = match std::mem::replace(&mut self.out, Out::Closed) {
            Out::Empty(f) => f,
            Out::Open(w) => {
                w.finish_seekable()?;
                let (path, file) = create(&self.dir, &self.name)?;
                self.files.push(path);
                file
            }
            Out::Closed => return Err(Error::other("the recording is closed")),
        };
        let track = VideoTrack { width: info.width, height: info.height, avcc };
        self.out = Out::Open(MkvWriter::new(BufWriter::new(file), &self.app, &track, self.sound.then_some(2))?);
        (self.offset, self.last, self.audio_next) = (-usec(pts_us), 0, None);
        Ok(())
    }

    /// One Opus packet. Sound from before the first picture is not kept.
    pub fn audio(&mut self, pts_us: u64, packet: &[u8]) -> Result<()> {
        if !self.sound || !matches!(self.out, Out::Open(_)) {
            return Ok(());
        }
        let Ok(ts) = u64::try_from(self.time(pts_us)) else { return Ok(()) };
        let ts = mkv::audio_ts(&mut self.audio_next, ts, mkv::opus_duration_us(packet));
        let Out::Open(w) = &mut self.out else { return Ok(()) };
        w.frame(mkv::AUDIO, ts / 1000, true, packet)?;
        self.last = self.last.max(ts as i64);
        self.audio_packets += 1;
        Ok(())
    }

    /// Write out what is buffered and close the files. An error when no picture came: then no file stays.
    pub fn finish(self) -> Result<Saved> {
        let last = self.files.last().cloned().unwrap_or_default();
        match self.out {
            Out::Open(w) => {
                w.finish_seekable().map_err(|e| Error::new(e.kind(), format!("cannot write {}: {e}", last.display())))?;
            }
            Out::Empty(f) => {
                drop(f);
                let _ = std::fs::remove_file(&last);
                return Err(Error::other("No picture came from the box, so there is nothing to save."));
            }
            Out::Closed => {}
        }
        Ok(Saved {
            files: self.files,
            frames: self.frames,
            audio_packets: self.audio_packets,
            seconds: self.started.elapsed().as_secs_f64(),
        })
    }
}

/// Make `<dir>/<name>.mkv`, or the first free `<name>-2.mkv`, `-3`, …
fn create(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { format!("{name}.mkv") } else { format!("{name}-{n}.mkv") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 10_000 => n += 1,
            Err(e) => return Err(named(&path, e)),
        }
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
