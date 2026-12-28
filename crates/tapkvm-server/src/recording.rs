//! Server-side recording (G13): the live stream copied into Matroska files.
//!
//! * **Disks that wear out ask first.** A folder on the system disk when that is
//!   an SD card, eMMC or of unknown kind ([`crate::hwprofile::Disk::wears`]) is
//!   an accepted risk (`recording.wear`, `crate::risk`), asked once per folder.
//!   A USB drive, a network share or memory needs no question; memory is capped
//!   at [`RAM_LIMIT`] unless a larger cap was accepted (`recording.ram_cap`).
//! * Costs no encoder time: frames are copied from the hub (see `mkv.rs`).
//! * A new file starts on every pipeline restart (resolution/quality change),
//!   after `segment_minutes`, or when the source comes back after a loss.
//! * While nobody watches, the box makes at most 1080p30 (`quality.rs`). A recording ends that
//!   rest, and the first file begins with the better picture ([`is_ready`]).
//! * Stops on its own when the drive is nearly full (< 200 MB free, < 20 MB
//!   in memory) or the optional time limit is reached.

use crate::app::App;
use crate::mkv::{self, MkvWriter};
use serde::Serialize;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{FrameHeader, MediaKind};
use tokio::sync::Notify;
use tracing::{error, info, warn};

/// Maximum total size of recordings in the RAM runtime directory.
pub const RAM_LIMIT: u64 = 100 * 1024 * 1024;
const MIN_FREE: u64 = 200 * 1024 * 1024;
/// The same for memory: `/run` is only about 86 MB on a board with 512 MB.
const RAM_MIN_FREE: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize)]
pub struct RecStatus {
    pub active: bool,
    pub dir: Option<String>,
    pub file: Option<String>,
    pub files: u32,
    pub bytes: u64,
    pub started: Option<i64>,
    pub until: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct Recorder {
    pub status: Mutex<RecStatus>,
    stop: Notify,
    /// The cap for recordings in memory (bytes; 0 = [`RAM_LIMIT`]).
    ram_cap: std::sync::atomic::AtomicU64,
    /// Stop asked for the recording that is starting or running (a Stop that
    /// comes before the recording task waits for it is not lost).
    stop_asked: std::sync::atomic::AtomicBool,
}

/// How often the writer checks free space, the memory cap and the time limit.
const CHECK_EVERY: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_secs(5) };

#[cfg(test)]
static FORCED_WEAR: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Tests: folders under `prefix` count as on a disk that wears out (the real
/// answer depends on the machine running the tests). Undone when dropped.
#[cfg(test)]
pub fn force_wear(prefix: &Path) -> ForcedWear {
    FORCED_WEAR.lock().unwrap().push(prefix.to_path_buf());
    ForcedWear(prefix.to_path_buf())
}
#[cfg(test)]
pub struct ForcedWear(PathBuf);
#[cfg(test)]
impl Drop for ForcedWear {
    fn drop(&mut self) {
        FORCED_WEAR.lock().unwrap().retain(|p| p != &self.0);
    }
}

/// `--simulate-disk-wear` (dev-tools builds only): every folder outside memory
/// counts as on a disk that wears out, so e2e can see the question.
static SIMULATED_WEAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "dev-tools")]
pub fn simulate_disk_wear() {
    SIMULATED_WEAR.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Why recording into `dir` wears out the system disk, if it does: the folder
/// (or, before it exists, its nearest existing parent) is on the same
/// filesystem as `/`, and that disk is one that wears ([`crate::hwprofile`]'s
/// rule, the same one that sets how often the database is saved). Memory
/// (the runtime folder) never does.
pub fn wear_risk(dir: &Path) -> Option<String> {
    let reason = |kind: &str| format!("{} is on the system disk ({kind}).", dir.display());
    #[cfg(test)]
    if FORCED_WEAR.lock().unwrap().iter().any(|p| dir.starts_with(p)) {
        return Some(reason("SD card"));
    }
    if dir.starts_with(crate::app::runtime_dir()) || !dir.is_absolute() {
        return None;
    }
    if SIMULATED_WEAR.load(std::sync::atomic::Ordering::Relaxed) {
        return Some(reason("simulated SD card"));
    }
    let disk = crate::hwprofile::current().disk;
    if !disk.wears() {
        return None;
    }
    crate::fsprobe::test_hang(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let existing = dir.ancestors().find(|a| a.exists())?;
        let (here, root) = (std::fs::metadata(existing).ok()?, std::fs::metadata("/").ok()?);
        (here.dev() == root.dev()).then(|| reason(disk.label()))
    }
    #[cfg(not(unix))]
    {
        let _ = disk;
        None
    }
}

/// Why a directory may not be used, if it may not; whether it is in memory.
/// (A disk that wears out is not a refusal here but a question: [`wear_risk`].)
pub fn check_dir(dir: &Path) -> Result<bool, String> {
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    check_dir_in(dir, &crate::storage_locations::MOUNT_BASES.map(Path::new), &mountinfo)
}

/// [`check_dir`] with the mount roots and mount table given (tests). A
/// folder on a share or drive that isn't mounted is refused first (P-B6).
pub fn check_dir_in(dir: &Path, bases: &[&Path], mountinfo: &str) -> Result<bool, String> {
    if !dir.is_absolute() || dir.to_string_lossy().contains("..") {
        return Err("use an absolute directory".into());
    }
    if let Some(why) = crate::storage_locations::not_mounted(dir, bases, mountinfo) {
        return Err(why);
    }
    crate::fsprobe::test_hang(dir);
    let meta = std::fs::metadata(dir).map_err(|e| format!("{}: {e} (is the drive mounted?)", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if !crate::writable::may_write(dir) {
        return Err(format!(
            "{} is not writable by the {} user (TapKVM's service account): choose another folder, or give that user write access (a network share exported with root squashing: all_squash,anonuid=<its uid>)",
            dir.display(),
            crate::config::SERVICE_USER
        ));
    }
    Ok(dir.starts_with(crate::app::runtime_dir()))
}

#[cfg(unix)]
fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs writes into the zeroed struct; c is a valid C string.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(not(unix))]
fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

fn dir_usage(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()?.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0)
}

fn file_name(server: &str) -> String {
    let ts = crate::events::fmt_ts(crate::events::now_ms()).replace([':', '.'], "-");
    let host: String = server.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("tapkvm-{host}-{ts}.mkv")
}

/// Recordings in `dir` (name, size, modified unix), newest first.
pub fn list(dir: &Path) -> Vec<(String, u64, i64)> {
    crate::fsprobe::test_hang(dir);
    let mut v: Vec<(String, u64, i64)> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let m = e.metadata().ok()?;
                    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
                    (n.starts_with("tapkvm-") && n.ends_with(".mkv") && m.is_file()).then_some((n, m.len(), t))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.cmp(&a.0)));
    v
}

/// A safe recording file name inside `dir` (no paths).
pub fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let ok = name.starts_with("tapkvm-")
        && name.ends_with(".mkv")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !name.contains("..");
    ok.then(|| dir.join(name)).filter(|p| p.is_file())
}

impl Recorder {
    /// Ask a running recording to stop (no effect when none runs).
    pub fn stop(&self) {
        if self.status.lock().unwrap().active {
            self.stop_asked.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.stop.notify_waiters();
    }
    /// The cap for recordings in memory, in bytes.
    pub fn ram_limit(&self) -> u64 {
        match self.ram_cap.load(std::sync::atomic::Ordering::Relaxed) {
            0 => RAM_LIMIT,
            n => n,
        }
    }
    /// Set the cap for the next recording (0: the default [`RAM_LIMIT`]).
    pub fn set_ram_limit(&self, bytes: u64) {
        self.ram_cap.store(bytes, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Start recording into `dir`. Fails if already recording or the dir is unsuitable.
pub fn start(app: &Arc<App>, dir: PathBuf, max_minutes: Option<u32>, segment_minutes: u32) -> Result<(), String> {
    let ram = check_dir(&dir)?;
    // Every way in (admin page, Home Assistant) needs the wear risk accepted.
    if let Some(why) = wear_risk(&dir)
        && !crate::risk::accepted(app, crate::risk::RECORDING_WEAR, Some(&dir.to_string_lossy()))
    {
        return Err(format!(
            "{why} Recordings would wear it out: accept that risk in the admin page first, or use a USB drive, a network share or memory."
        ));
    }
    {
        let mut st = app.recorder.status.lock().unwrap();
        if st.active {
            return Err("already recording".into());
        }
        let now = crate::db::unix_now();
        *st = RecStatus {
            active: true,
            dir: Some(dir.to_string_lossy().into_owned()),
            started: Some(now),
            until: max_minutes.map(|m| now + m as i64 * 60),
            ..Default::default()
        };
        app.recorder.stop_asked.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    // The supervisor looks at once whether the recording needs a better picture.
    app.hub.membership.notify_one();
    let app = app.clone();
    tokio::spawn(async move {
        let r = run(
            &app,
            &dir,
            ram,
            max_minutes.map(|m| Duration::from_secs(m as u64 * 60)),
            Duration::from_secs(segment_minutes.max(1) as u64 * 60),
        )
        .await;
        let mut st = app.recorder.status.lock().unwrap();
        st.active = false;
        st.file = None;
        match r {
            Ok(why) => info!("recording stopped: {why} ({} files, {} MB)", st.files, st.bytes / 1_000_000),
            Err(e) => {
                error!("recording stopped: {e}");
                st.last_error = Some(e);
            }
        }
    });
    Ok(())
}

struct Open {
    w: MkvWriter<BufWriter<std::fs::File>>,
    t0_us: u64,
    generation: u16,
    opened: Instant,
    /// Expected start of the next audio packet (µs since file start).
    audio_next_us: Option<u64>,
}

/// Audio timestamp: packets arrive in bursts (one Ogg page holds several), so
/// they are laid end to end by their durations; we resync to the arrival time
/// only after a real gap or drift (> 200 ms), e.g. when audio resumes.
pub fn audio_ts(next: &mut Option<u64>, arrival_us: u64, dur_us: u64) -> u64 {
    let ts = match *next {
        Some(n) if arrival_us.abs_diff(n) <= 200_000 => n,
        _ => arrival_us,
    };
    *next = Some(ts + dur_us.max(1000));
    ts
}

/// Messages from the async forwarder to the writer thread.
enum Msg {
    Media(Arc<crate::hub::Media>),
    /// Frames were dropped (writer too slow / viewer lag): restart at a keyframe.
    Gap,
    Stop(&'static str),
}

/// Frames buffered between the hub and the writer thread (~8 s of video).
const QUEUE: usize = 512;

/// The first file waits at most this long for the better picture after a rest.
const BEST_WAIT: Duration = Duration::from_secs(10);

/// Can the first file begin with a picture of this `generation`? Not if the video starts again
/// in a moment: that would be a file of some seconds, and then a second one.
fn is_ready(app: &App, generation: u16, now: Instant) -> bool {
    use crate::quality::Held;
    let level = {
        let q = app.quality.lock().unwrap();
        // The supervisor did not look yet.
        if q.held(now).is_some_and(|(why, wait)| why == Held::Rest && wait.is_zero()) {
            return false;
        }
        q.current()
    };
    let i = app.input.lock().unwrap();
    // The level changed and the old video still runs, or its last pictures are on the way.
    i.output.is_none_or(|o| o == (level.width, level.height, level.fps, level.bitrate_kbps) && i.generation == generation)
}

/// Async side: forwards hub frames to the writer thread without ever blocking
/// (a slow or stuck USB drive must not stall the tokio workers, which also
/// serve viewers and the input supervisor). Full queue → frames dropped.
async fn run(app: &Arc<App>, dir: &Path, ram: bool, max: Option<Duration>, segment: Duration) -> Result<&'static str, String> {
    let (gop, mut rx) = app.hub.subscribe();
    let (tx, wrx) = std::sync::mpsc::sync_channel::<Msg>(QUEUE);
    let (done_tx, mut done_rx) = tokio::sync::oneshot::channel();
    {
        let (app, dir) = (app.clone(), dir.to_path_buf());
        std::thread::Builder::new()
            .name("tapkvm-recorder".into())
            .spawn(move || {
                let _ = done_tx.send(writer(&app, &dir, ram, max, segment, wrx));
            })
            .map_err(|e| format!("cannot start the recording thread: {e}"))?;
    }
    let stopped = app.recorder.stop.notified();
    tokio::pin!(stopped);
    stopped.as_mut().enable(); // registered now, so a stop() before the first poll is not lost
    info!("recording to {}", dir.display());
    let mut gap = false;
    let mut wait_until = Some(Instant::now() + BEST_WAIT);
    let mut is_early = |m: &crate::hub::Media| {
        let Some(until) = wait_until else { return false };
        let (now, generation) = (Instant::now(), FrameHeader::decode(&m.msg).map_or(0, |(h, _)| h.generation));
        if now < until && !is_ready(app, generation, now) {
            return true;
        }
        wait_until = None;
        false
    };
    let forward = |m: Msg, gap: &mut bool| {
        use std::sync::mpsc::TrySendError;
        if *gap {
            match tx.try_send(Msg::Gap) {
                Ok(()) => *gap = false,
                Err(_) => return,
            }
        }
        if let Err(TrySendError::Full(_)) = tx.try_send(m) {
            *gap = true;
        }
    };
    for m in gop {
        if is_early(&m) {
            continue;
        }
        forward(Msg::Media(m), &mut gap);
    }
    let reason = loop {
        if app.recorder.stop_asked.load(std::sync::atomic::Ordering::SeqCst) {
            break "stopped by admin";
        }
        tokio::select! {
            _ = &mut stopped => break "stopped by admin",
            r = &mut done_rx => return r.unwrap_or(Err("recording thread ended unexpectedly".into())),
            r = rx.recv() => match r {
                Ok(m) if is_early(&m) => {}
                Ok(m) => forward(Msg::Media(m), &mut gap),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("recording fell behind ({n} frames dropped). Continuing at the next keyframe");
                    gap = true;
                }
                Err(_) => break "server shutting down",
            }
        }
    };
    // The queue may be full, so send the stop on the blocking pool, and give a
    // stuck drive (USB pulled, I/O hanging) at most 30 s before reporting it.
    let tx2 = tx.clone();
    drop(tx);
    let finish = async move {
        let _ = tokio::task::spawn_blocking(move || tx2.send(Msg::Stop(reason))).await;
        done_rx.await.unwrap_or(Err("recording thread ended unexpectedly".into()))
    };
    match tokio::time::timeout(Duration::from_secs(30), finish).await {
        Ok(r) => r,
        Err(_) => Err(format!("the recording drive in {} is not responding. The last file may be incomplete", dir.display())),
    }
}

/// Is there still room to record: `free` bytes on the drive, `used` by the
/// recordings in memory, which can use `limit`.
fn has_room(ram: bool, free: Option<u64>, used: u64, limit: u64) -> bool {
    let min_free = if ram { RAM_MIN_FREE } else { MIN_FREE };
    free.is_none_or(|f| f >= min_free) && used <= limit
}

/// Writer thread: owns the file, does all disk I/O.
fn writer(
    app: &App,
    dir: &Path,
    ram: bool,
    max: Option<Duration>,
    segment: Duration,
    rx: std::sync::mpsc::Receiver<Msg>,
) -> Result<&'static str, String> {
    use std::sync::mpsc::RecvTimeoutError;
    let started = Instant::now();
    let mut cur: Option<Open> = None;
    // Bytes in finished files of this session.
    let mut done = 0u64;
    let mut last_check = Instant::now();
    loop {
        if last_check.elapsed() >= CHECK_EVERY {
            last_check = Instant::now();
            if max.is_some_and(|m| started.elapsed() >= m) {
                finish(app, cur.take());
                return Ok("time limit reached");
            }
            let used = if ram { dir_usage(dir) } else { 0 };
            if !has_room(ram, free_bytes(dir), used, app.recorder.ram_limit()) {
                finish(app, cur.take());
                return Err(format!("not enough space in {}", dir.display()));
            }
        }
        let m = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Msg::Media(m)) => m,
            Ok(Msg::Gap) => {
                if let Some(o) = cur.as_mut() {
                    o.generation = u16::MAX; // fresh segment at the next keyframe
                }
                continue;
            }
            Ok(Msg::Stop(why)) => {
                finish(app, cur.take());
                return Ok(why);
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                finish(app, cur.take());
                return Ok("stopped");
            }
        };
        let Ok((h, payload)) = FrameHeader::decode(&m.msg) else { continue };
        let res: std::io::Result<()> = (|| {
            match h.kind {
                MediaKind::Video => {
                    let restart = cur.as_ref().is_some_and(|o| o.generation != h.generation || o.opened.elapsed() >= segment);
                    if (cur.is_none() || restart) && h.is_keyframe() {
                        done += finish(app, cur.take());
                        cur = open(app, dir, payload, &h)?;
                    } else if restart {
                        return Ok(()); // wait for a keyframe to start the next segment
                    }
                    if let Some(o) = cur.as_mut() {
                        let ts = h.pts_us.saturating_sub(o.t0_us) / 1000;
                        o.w.frame(mkv::VIDEO, ts, h.is_keyframe(), &mkv::to_length_prefixed(payload))?;
                    }
                }
                MediaKind::Audio => {
                    if let Some(o) = cur.as_mut()
                        && h.pts_us >= o.t0_us
                    {
                        let arrival = h.pts_us - o.t0_us;
                        let ts = audio_ts(&mut o.audio_next_us, arrival, mkv::opus_duration_us(payload));
                        o.w.frame(mkv::AUDIO, ts / 1000, true, payload)?;
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = res {
            finish(app, cur.take());
            return Err(format!("write failed: {e} (drive full or removed?)"));
        }
        if let Some(o) = &cur {
            app.recorder.status.lock().unwrap().bytes = done + o.w.written;
        }
    }
}

fn open(app: &App, dir: &Path, key_au: &[u8], h: &FrameHeader) -> std::io::Result<Option<Open>> {
    let Some((sps, pps)) = mkv::parameter_sets(key_au) else { return Ok(None) };
    let Some(avcc) = mkv::avcc(&sps, &pps) else { return Ok(None) };
    let vc = app.hub.video_config();
    let (width, height) = vc.as_ref().map(|v| (v.width, v.height)).unwrap_or((1920, 1080));
    let audio = app.hub.audio_config().map(|a| a.channels);
    let name = file_name(&app.server_name());
    let path = dir.join(&name);
    let f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    let w = MkvWriter::new(BufWriter::with_capacity(256 * 1024, f), &mkv::VideoTrack { width, height, avcc }, audio)?;
    {
        let mut st = app.recorder.status.lock().unwrap();
        st.file = Some(name.clone());
        st.files += 1;
    }
    info!("recording file {name} ({width}x{height}{})", if audio.is_some() { " + audio" } else { "" });
    Ok(Some(Open { w, t0_us: h.pts_us, generation: h.generation, opened: Instant::now(), audio_next_us: None }))
}

/// Close a file (last cluster, fsync). Returns its size.
fn finish(_app: &App, o: Option<Open>) -> u64 {
    let Some(o) = o else { return 0 };
    let written = o.w.written;
    if let Err(e) = o.w.finish_seekable().and_then(|b| b.into_inner().map_err(|e| e.into_error())).and_then(|f| f.sync_all()) {
        warn!("finishing recording file failed: {e}");
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_packets_in_a_burst_get_increasing_timestamps() {
        let mut n = None;
        // Three 20 ms packets arriving at the same instant, then one after a pause.
        assert_eq!(audio_ts(&mut n, 1_000_000, 20_000), 1_000_000);
        assert_eq!(audio_ts(&mut n, 1_000_000, 20_000), 1_020_000);
        assert_eq!(audio_ts(&mut n, 1_000_000, 20_000), 1_040_000);
        assert_eq!(audio_ts(&mut n, 1_150_000, 20_000), 1_060_000, "small jitter keeps the chain");
        assert_eq!(audio_ts(&mut n, 5_000_000, 20_000), 5_000_000, "gap: resync to arrival");
    }

    /// The steps from the rest to the best level: only a picture of the new video begins a file.
    #[tokio::test]
    async fn the_first_file_waits_for_the_end_of_the_rest() {
        use crate::quality::{Level, Sample};
        let (app, _rx) = crate::tests::test_app();
        let now = Instant::now();
        assert!(is_ready(&app, 7, now), "no video yet: nothing to wait for");
        let l = |fps, bitrate_kbps| Level { width: 1920, height: 1080, fps, bitrate_kbps };
        let runs = |l: Level, generation| {
            let mut i = app.input.lock().unwrap();
            (i.output, i.generation) = (Some((l.width, l.height, l.fps, l.bitrate_kbps)), generation);
        };
        let see = |s: Sample| {
            app.quality.lock().unwrap().evaluate(now, s);
        };
        app.quality.lock().unwrap().set_ladder(vec![l(60, 12_000), l(30, 6000)]);
        app.quality.lock().unwrap().cfg.idle_after = Duration::ZERO;
        see(Sample { idle: true, ..Default::default() });
        runs(l(30, 6000), 1);
        assert!(!is_ready(&app, 1, now), "the rest");
        see(Sample::default());
        assert!(!is_ready(&app, 1, now), "the old video still runs");
        runs(l(60, 12_000), 2);
        assert!(!is_ready(&app, 1, now), "a last picture of the old video");
        assert!(is_ready(&app, 2, now));
        // An old app watches: level 1 stays, so there is nothing to wait for.
        see(Sample { viewers: 1, weak: 1, ..Default::default() });
        runs(l(30, 6000), 3);
        assert!(is_ready(&app, 3, now));
    }

    /// `/run` is a fifth of the memory: about 86 MB with 512 MB. A recording
    /// in memory needs less free space than one on a drive.
    #[test]
    fn a_small_board_can_record_to_memory() {
        const MB: u64 = 1024 * 1024;
        assert!(has_room(true, Some(80 * MB), 5 * MB, RAM_LIMIT), "a board with 512 MB");
        assert!(!has_room(true, Some(10 * MB), 5 * MB, RAM_LIMIT), "/run is shared with the system");
        assert!(!has_room(true, Some(500 * MB), RAM_LIMIT + 1, RAM_LIMIT), "the cap");
        assert!(!has_room(false, Some(150 * MB), 0, RAM_LIMIT), "a drive keeps 200 MB");
        assert!(has_room(false, Some(250 * MB), 0, RAM_LIMIT));
        assert!(has_room(false, None, 0, RAM_LIMIT), "not known: go on");
    }

    #[test]
    fn names_and_dirs() {
        let n = file_name("my box!");
        assert!(n.starts_with("tapkvm-mybox-20") && n.ends_with(".mkv") && !n.contains(':'), "{n}");
        let d = crate::testtmp::dir("rec");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("tapkvm-a.mkv"), b"x").unwrap();
        assert!(file_in(&d, "tapkvm-a.mkv").is_some());
        assert!(file_in(&d, "../tapkvm-a.mkv").is_none());
        assert!(file_in(&d, "tapkvm-missing.mkv").is_none());
        assert!(file_in(&d, "passwd").is_none());
        assert_eq!(list(&d).len(), 1);
        assert!(check_dir(Path::new("relative")).is_err());
        assert!(check_dir(&d.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// P-B6: a folder under a share's or drive's mount point is refused while
    /// nothing is mounted there (an empty folder on the system disk), with the
    /// share's name, and the same folder is fine once something is mounted.
    #[test]
    fn a_folder_under_an_unmounted_share_is_refused() {
        let base = crate::testtmp::dir("rec-mnt");
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("nas/tapkvm/recordings");
        std::fs::create_dir_all(&dir).unwrap();
        let bases = [base.as_path()];
        let e = check_dir_in(&dir, &bases, "").unwrap_err();
        assert_eq!(e, "nas is not mounted");
        assert_eq!(check_dir_in(&base.join("gone/x"), &bases, "").unwrap_err(), "gone is not mounted", "no mount point at all");
        // Mounted (the mount table lists it): usable.
        let mi = format!("36 25 0:50 / {} rw - nfs4 nas:/export rw\n", base.join("nas").display());
        assert!(check_dir_in(&dir, &bases, &mi).is_ok());
        // A real mount point (its own file system) needs no table entry.
        assert!(!crate::storage_locations::is_mount_point(&base.join("nas"), ""));
        assert!(crate::storage_locations::is_mount_point(Path::new("/proc"), ""));
        // Folders outside the mount roots are not asked about.
        assert!(crate::storage_locations::not_mounted(&dir, &[Path::new("/mnt/tapkvm")], "").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Item 5: a folder the service can't write (an NFS export squashing root,
    /// a folder made by hand) is refused with who can't write, not found out
    /// by a recording that fails later. Root writes anywhere: the pure table
    /// in `writable.rs` covers that case.
    #[test]
    fn a_folder_the_service_cannot_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        if crate::config::is_root() {
            return;
        }
        let d = crate::testtmp::dir("rec-ro");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
        let e = check_dir(&d).unwrap_err();
        assert!(e.contains("not writable") && e.contains(crate::config::SERVICE_USER), "{e}");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_dir(&d).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
