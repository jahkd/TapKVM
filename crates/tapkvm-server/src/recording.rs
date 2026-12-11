//! Server-side recording (G13): the live stream copied into Matroska files.
//!
//! * **Never the SD card.** The directory must be on a different filesystem
//!   than `/` (a USB drive under `/media` or `/mnt`) or the RAM runtime dir
//!   (capped at [`RAM_LIMIT`]). Checked when recording starts.
//! * Costs no encoder time: frames are copied from the hub (see `mkv.rs`).
//! * A new file starts on every pipeline restart (resolution/quality change),
//!   after `segment_minutes`, or when the source comes back after a loss.
//! * Stops on its own when the drive is nearly full (< 200 MB free) or the
//!   optional time limit is reached.

use crate::app::App;
use crate::mkv::{self, MkvWriter};
use serde::Serialize;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tracing::{error, info, warn};
use tapkvm_proto::{FrameHeader, MediaKind};

/// Maximum total size of recordings in the RAM runtime directory.
pub const RAM_LIMIT: u64 = 100 * 1024 * 1024;
const MIN_FREE: u64 = 200 * 1024 * 1024;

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
}

/// Why a directory may not be used, if it may not.
pub fn check_dir(dir: &Path) -> Result<bool, String> {
    if !dir.is_absolute() || dir.to_string_lossy().contains("..") {
        return Err("use an absolute directory".into());
    }
    let meta = std::fs::metadata(dir).map_err(|e| format!("{}: {e} (is the drive mounted?)", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let ram = dir.starts_with(crate::app::runtime_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let root = std::fs::metadata("/").map_err(|e| e.to_string())?;
        // D97: an SSD or hard disk takes recordings; an SD card or eMMC would wear out.
        let wears = !matches!(crate::hwprofile::current().disk, crate::hwprofile::Disk::Ssd | crate::hwprofile::Disk::Rotating);
        if !ram && wears && meta.dev() == root.dev() && std::env::var_os("TAPKVM_RECORD_ALLOW_ROOTFS").is_none() {
            return Err(format!(
                "{} is on the system SD card or eMMC; recordings would wear it out. Use a USB drive, a network share or memory ({})",
                dir.display(),
                crate::app::runtime_dir().join("recordings").display()
            ));
        }
    }
    Ok(ram)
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
        self.stop.notify_waiters();
    }
}

/// Start recording into `dir`. Fails if already recording or the dir is unsuitable.
pub fn start(app: &Arc<App>, dir: PathBuf, max_minutes: Option<u32>, segment_minutes: u32) -> Result<(), String> {
    let ram = check_dir(&dir)?;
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
    }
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
        forward(Msg::Media(m), &mut gap);
    }
    let reason = loop {
        tokio::select! {
            _ = &mut stopped => break "stopped by admin",
            r = &mut done_rx => return r.unwrap_or(Err("recording thread ended unexpectedly".into())),
            r = rx.recv() => match r {
                Ok(m) => forward(Msg::Media(m), &mut gap),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("recording fell behind ({n} frames dropped); resuming at the next keyframe");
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
        Err(_) => Err(format!("the recording drive in {} is not responding; the last file may be incomplete", dir.display())),
    }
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
        if last_check.elapsed() >= Duration::from_secs(5) {
            last_check = Instant::now();
            if max.is_some_and(|m| started.elapsed() >= m) {
                finish(app, cur.take());
                return Ok("time limit reached");
            }
            let used = if ram { dir_usage(dir) } else { 0 };
            if free_bytes(dir).is_some_and(|f| f < MIN_FREE) || used > RAM_LIMIT {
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
    let name = file_name(&app.server_name);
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

    #[test]
    fn names_and_dirs() {
        let n = file_name("my box!");
        assert!(n.starts_with("tapkvm-mybox-20") && n.ends_with(".mkv") && !n.contains(':'), "{n}");
        let d = std::env::temp_dir().join(format!("tapkvm-rec-{}", std::process::id()));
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
}
