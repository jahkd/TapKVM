//! Saved servers (`<config dir>/tapkvm/client.toml`, e.g. `~/.config/tapkvm/client.toml`,
//! `%APPDATA%\tapkvm\client.toml`, `~/Library/Application Support/tapkvm/client.toml`).
//!
//! Each entry stores the address, the **pinned certificate fingerprint**
//! (trust-on-first-use, DECISIONS.md D4) and the device token from sign-in.
//! The file holds a bearer token, so it is written with mode 0600 on Unix.
//! Override the location with `TAPKVM_CLIENT_CONFIG`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Copy each field that differs between `from` and `to`. A new field that is not in the
/// list does not compile.
#[cfg_attr(not(feature = "gui"), allow(unused_macros))]
macro_rules! take_changes {
    ($self:ident, $from:ident, $to:ident: Self { $($f:ident),* }) => {{
        let Self { $($f: _),* } = $from;
        $(if $from.$f != $to.$f {
            $self.$f = $to.$f.clone();
        })*
    }};
}

/// A choice from a list. A newer version can have saved one that this version does not know:
/// that is the default here, and the rest of the file (servers, sign-ins) still reads.
fn known_or_default<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let v = toml::Value::deserialize(d)?;
    Ok(v.try_into().unwrap_or_default())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerEntry {
    /// Display name (defaults to the server's own name).
    pub name: String,
    /// `host` or `host:port` (default port 443).
    pub address: String,
    /// SHA-256 of the server certificate (lowercase hex, no colons).
    pub fingerprint: String,
    pub username: String,
    /// Device bearer token from `/api/login` or `/api/pair`.
    pub token: String,
    pub device_id: Option<i64>,
    /// How this server is watched and controlled (the profile, D124).
    /// Absent from files written before profiles existed: the defaults.
    #[serde(default, skip_serializing_if = "Profile::is_default")]
    pub profile: Profile,
    /// The box's Cloudflare tunnel hostname (D159), learned from its `/api/info`;
    /// used when the box does not answer on its own address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel: Option<String>,
    /// The other private addresses the box said it has (D192), and the ones where it was
    /// before: it is looked for there when it does not answer at `address`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub was: Vec<String>,
}

/// How the picture is fitted into the window.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// As large as fits, keeping the shape (black bars where needed).
    Fit,
    /// Fill the window, keeping the shape (the edges are cut off).
    Fill,
    /// Fill the window exactly (the shape changes). The default (D133).
    #[default]
    Stretch,
    /// One source pixel per screen pixel (sharpest; may not fit).
    Actual,
}

#[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
impl Scaling {
    pub const ALL: [(Scaling, &'static str); 4] = [
        (Scaling::Stretch, "Stretch to window"),
        (Scaling::Fit, "Fit to window"),
        (Scaling::Fill, "Fill window (crop)"),
        (Scaling::Actual, "Actual size (1:1)"),
    ];
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, l)| l)
    }
    /// Size of the picture on screen for a `w`×`h` source in an area of
    /// `aw`×`ah` points (`ppp` = screen pixels per point, for 1:1).
    pub fn size(self, w: f32, h: f32, aw: f32, ah: f32, ppp: f32) -> (f32, f32) {
        if w <= 0.0 || h <= 0.0 || aw <= 0.0 || ah <= 0.0 {
            return (0.0, 0.0);
        }
        match self {
            Scaling::Fit => {
                let k = (aw / w).min(ah / h);
                (w * k, h * k)
            }
            Scaling::Fill => {
                let k = (aw / w).max(ah / h);
                (w * k, h * k)
            }
            Scaling::Stretch => (aw, ah),
            Scaling::Actual => (w / ppp.max(0.1), h / ppp.max(0.1)),
        }
    }
}

/// The pointer shown over the picture while this app controls the source.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LocalCursor {
    /// A small cross: the source draws its own pointer underneath.
    #[default]
    Crosshair,
    Arrow,
    /// None: only the source's pointer is visible.
    Hidden,
}

#[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
impl LocalCursor {
    pub const ALL: [(LocalCursor, &'static str); 3] = [
        (LocalCursor::Crosshair, "Small cross"),
        (LocalCursor::Arrow, "Arrow"),
        (LocalCursor::Hidden, "Hidden (only the source's pointer)"),
    ];
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, l)| l)
    }
}

/// Per-server settings (D124). Everything here is about this app's side:
/// how it shows the picture, plays the sound and sends input. What the box
/// itself does (mouse type, picture quality, who may control) is set in the
/// box's admin page, not here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Profile {
    // ---- connection
    /// Use the unencrypted local-network video the box may offer (D62).
    /// Off = always TLS, whatever the box offers.
    pub allow_unencrypted_video: bool,
    /// Keep trying when the connection drops.
    pub reconnect: bool,
    // ---- picture
    #[serde(deserialize_with = "known_or_default")]
    pub scaling: Scaling,
    /// Smooth the picture when it is scaled (off = sharp pixels).
    pub smooth: bool,
    pub start_fullscreen: bool,
    pub show_stats: bool,
    // ---- sound
    pub audio: bool,
    /// This box can show and keep what this computer is and how the stream plays (D263). Only after
    /// the person allows it, for each box. In 1.7.1 there was one choice for all: it does not count.
    pub share_details: bool,
    /// This server's own volume and mute; `None` = the app-wide ones.
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    // ---- control
    /// Take keyboard and mouse as soon as the picture is there (if allowed).
    pub take_control_on_connect: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub cursor: LocalCursor,
    pub invert_scroll: bool,
    /// Wheel speed, 0.25–4 (1 = as the wheel reports).
    pub scroll_speed: f32,
    /// Ask before sending a power action or Ctrl+Alt+Del.
    pub confirm_power: bool,
    /// Free text for the owner: where the box is, what it is plugged into.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            allow_unencrypted_video: true,
            reconnect: true,
            scaling: Scaling::Stretch,
            smooth: true,
            start_fullscreen: false,
            show_stats: false,
            audio: true,
            share_details: false,
            volume: None,
            muted: None,
            take_control_on_connect: false,
            cursor: LocalCursor::Crosshair,
            invert_scroll: false,
            scroll_speed: 1.0,
            confirm_power: true,
            notes: String::new(),
        }
    }
}

impl Profile {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    /// Values a hand-edited file could hold, brought back into range.
    pub fn sanitized(mut self) -> Self {
        self.scroll_speed = if self.scroll_speed.is_finite() { self.scroll_speed.clamp(0.25, 4.0) } else { 1.0 };
        self.volume = self.volume.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        self.notes.truncate(self.notes.char_indices().nth(500).map_or(self.notes.len(), |(i, _)| i));
        self
    }
    /// Take over what the person changed from `from` to `to`. The rest can be newer here,
    /// from another window.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn take_changes(&mut self, from: &Self, to: &Self) {
        take_changes!(self, from, to: Self {
            allow_unencrypted_video, reconnect, scaling, smooth, start_fullscreen, show_stats, audio, share_details, volume, muted,
            take_control_on_connect, cursor, invert_scroll, scroll_speed, confirm_power, notes
        });
    }
}

/// Light or dark.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// What decodes the video on this computer.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoDecoding {
    /// The app selects. It depends on the system (`decode::AUTOMATIC_USES_HARDWARE`).
    #[default]
    Automatic,
    /// The graphics chip if it works, else software.
    Hardware,
    Software,
}

/// App-wide settings (D124).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppPrefs {
    #[serde(deserialize_with = "known_or_default")]
    pub theme: Theme,
    /// Size of the app's own text and buttons, 0.75–2.
    pub ui_scale: f32,
    /// Where snapshots go; empty = the Pictures folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub snapshot_dir: String,
    /// Look for a newer version of this app on the box after connecting.
    pub check_updates: bool,
    /// Ask GitHub, before the box (1.0.15).
    pub update_from_github: bool,
    /// The GitHub repository (owner/name) to ask; empty = the one built in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub update_repo: String,
    /// Install an update found by itself where it can, else get the package
    /// (D170, 1.2.0). On for files from before it (`serde(default)`).
    pub install_updates: bool,
    /// Connect to the default server when the app starts.
    pub connect_on_start: bool,
    /// Ask before closing the window while controlling a source.
    pub confirm_close: bool,
    pub show_toolbar: bool,
    pub show_status_bar: bool,
    #[serde(deserialize_with = "known_or_default")]
    pub video_decoding: VideoDecoding,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            ui_scale: 1.0,
            snapshot_dir: String::new(),
            check_updates: true,
            update_from_github: true,
            update_repo: String::new(),
            install_updates: true,
            connect_on_start: false,
            confirm_close: true,
            show_toolbar: true,
            show_status_bar: true,
            video_decoding: VideoDecoding::Automatic,
        }
    }
}

impl AppPrefs {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn sanitized(mut self) -> Self {
        self.ui_scale = if self.ui_scale.is_finite() { self.ui_scale.clamp(0.75, 2.0) } else { 1.0 };
        self.update_repo = self.update_repo.trim().to_string();
        self
    }
    /// As [`Profile::take_changes`].
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn take_changes(&mut self, from: &Self, to: &Self) {
        take_changes!(self, from, to: Self {
            theme, ui_scale, snapshot_dir, check_updates, update_from_github, update_repo, install_updates,
            connect_on_start, confirm_close, show_toolbar, show_status_bar, video_decoding
        });
    }
}

impl ServerEntry {
    /// `host:port` with the default port filled in.
    pub fn host_port(&self) -> String {
        normalize_address(&self.address)
    }
}

/// Add `:443` if no port is given (IPv6 literals must be bracketed: `[fe80::1]:443`).
/// Shared with the Android app (`tapkvm_proto::normalize_address`).
pub fn normalize_address(a: &str) -> String {
    tapkvm_proto::normalize_address(a)
}

/// Changes of this window that could not be written, oldest first ([`ClientConfig::update`]).
#[derive(Clone, Default)]
struct Unsaved(Vec<Change>);
type Change = std::sync::Arc<dyn Fn(&mut ClientConfig) + Send + Sync>;

/// Only how many: a change can hold a sign-in.
impl std::fmt::Debug for Unsaved {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} unsaved", self.0.len())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    #[serde(default)]
    pub servers: Vec<ServerEntry>,
    /// Name of the server used when none is given.
    #[serde(default)]
    pub default: Option<String>,
    /// Name this device reports to servers (default: [`Self::default_device_name`]).
    #[serde(default)]
    pub device_name: Option<String>,
    /// A short random mark of this installation, made once: a box lists two devices with the
    /// same name as one, and then one alone cannot be revoked. `None` in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// GUI playback volume, 0.0–1.0 (files written before this existed load as 1.0).
    #[serde(default = "default_volume")]
    pub volume: f32,
    /// GUI audio muted.
    #[serde(default)]
    pub muted: bool,
    /// App-wide settings (D124).
    #[serde(default, skip_serializing_if = "AppPrefs::is_default")]
    pub app: AppPrefs,
    #[serde(skip)]
    unsaved: Unsaved,
}

fn default_volume() -> f32 {
    1.0
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            servers: vec![],
            default: None,
            device_name: None,
            install: None,
            volume: default_volume(),
            muted: false,
            app: AppPrefs::default(),
            unsaved: Unsaved::default(),
        }
    }
}

pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("TAPKVM_CLIENT_CONFIG") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("tapkvm").join("client.toml")
}

/// To make a file that only this user can read.
fn private_file() -> std::fs::OpenOptions {
    let mut o = std::fs::OpenOptions::new();
    o.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// `p` with `end` after its name.
fn with_end(p: &Path, end: &str) -> PathBuf {
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(end);
    p.with_file_name(name)
}

/// Replace the file `p`. It can hold a sign-in token: created 0600, never readable by
/// others even for a moment. The temporary file has a name of its own, because another
/// window can write at the same moment.
pub fn write_private(p: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = with_end(p, &format!(".tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        let mut f = private_file().create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        // On the disk before the rename: a power cut never leaves an empty file.
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, p)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    #[cfg(unix)]
    if let Some(d) = p.parent().and_then(|d| std::fs::File::open(d).ok()) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Try to lock the file `p`, which is made for this only and stays. The lock is of the open
/// file: the system ends it when the program ends or dies, so no old lock stays.
/// `None`: another window has it.
pub fn try_lock(p: &Path) -> std::io::Result<Option<std::fs::File>> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = private_file().create(true).truncate(false).open(p)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// How long a save waits for another window. A save takes some milliseconds, more on a slow disk.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// The lock of the settings file `p`, held until the value is dropped.
fn lock_settings(p: &Path, wait: Duration) -> anyhow::Result<Option<std::fs::File>> {
    let lock = with_end(p, ".lock");
    let until = Instant::now() + wait;
    loop {
        match try_lock(&lock) {
            Ok(Some(f)) => return Ok(Some(f)),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(2)),
            Ok(None) => anyhow::bail!("another TapKVM window uses the settings file now. Try again."),
            // Some network folders have no locks: a save without one is better than none.
            Err(e) => {
                tracing::warn!("no lock for {}: {e}", p.display());
                return Ok(None);
            }
        }
    }
}

/// The files beside `p` whose name starts with the name of `p` and `middle`.
fn beside(p: &Path, middle: &str) -> Vec<PathBuf> {
    let start = with_end(p, middle).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let all = p.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let mut v: Vec<_> = all.filter(|e| e.file_name().to_string_lossy().starts_with(&start)).map(|e| e.path()).collect();
    v.sort();
    v
}

/// The settings files that did not read and were kept ([`ClientConfig::load_or_recover`]).
/// They can hold sign-ins.
#[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
pub fn damaged_copies(p: &Path) -> Vec<PathBuf> {
    beside(p, ".bad-")
}

/// Delete the temporary files that a program left when it was stopped in the middle of a
/// save: they can hold sign-ins.
fn remove_left_over(p: &Path) {
    for f in beside(p, ".tmp") {
        let age = std::fs::metadata(&f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(60)) {
            let _ = std::fs::remove_file(&f);
        }
    }
}

impl ClientConfig {
    #[allow(dead_code)] // the test client and the tests
    pub fn load() -> anyhow::Result<Self> {
        Self::load_from(&path())
    }

    /// The settings in `p`; missing is empty settings.
    pub fn load_from(p: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(p) {
            Ok(s) => Ok(toml::from_str::<Self>(&s).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?.sanitized()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", p.display())),
        }
    }

    /// The settings for the window. A file that does not read is never taken as
    /// empty settings that the next save writes over (1.2.0 audit): it is moved
    /// to `client.toml.bad-<seconds>`, and the second value says so in words.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn load_or_recover(p: &Path) -> (Self, Option<String>) {
        let (mut c, said) = Self::load_or_move(p);
        // Kept with the next save.
        c.install.get_or_insert_with(tapkvm_reach::device::new_mark);
        (c, said)
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    fn load_or_move(p: &Path) -> (Self, Option<String>) {
        if let Ok(c) = Self::load_from(p) {
            return (c, None);
        }
        // Again with the lock: another window can have replaced the file meanwhile.
        let _lock = lock_settings(p, LOCK_WAIT);
        let e = match Self::load_from(p) {
            Ok(c) => return (c, None),
            Err(e) => e,
        };
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "client.toml".into());
        let bad = p.with_file_name(format!("{name}.bad-{secs}"));
        let said = match std::fs::rename(p, &bad) {
            Ok(()) => format!(
                "The settings file could not be read ({e:#}). It is kept as {}. TapKVM starts with no saved servers. The kept file holds the sign-ins: delete it after you add the servers again.",
                bad.display()
            ),
            // Not moved: `save_to` refuses to write over it.
            Err(re) => format!(
                "The settings file could not be read ({e:#}) and could not be moved aside ({re}). Changes are not saved until the file is repaired or removed."
            ),
        };
        tracing::warn!("{said}");
        (Self::default(), Some(said))
    }

    /// Change the saved settings: `f` changes what is in the file now, not what this window
    /// read when it started, so the changes of other windows stay. The result is in `self`.
    /// If it is not saved, `self` has the change only for this window, and keeps it: `f` runs
    /// again on what the next call reads, until a save works.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn update<R>(&mut self, f: impl Fn(&mut Self) -> R + Send + Sync + 'static) -> (R, anyhow::Result<()>) {
        self.update_at(&path(), f)
    }

    /// [`Self::update`] of the file `p`.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn update_at<R>(&mut self, p: &Path, f: impl Fn(&mut Self) -> R + Send + Sync + 'static) -> (R, anyhow::Result<()>) {
        let (r, saved) = self.change_and_write(p, &f);
        match saved {
            Ok(()) => self.unsaved.0.clear(),
            Err(_) => self.unsaved.0.push(std::sync::Arc::new(move |c| _ = f(c))),
        }
        (r, saved)
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    fn change_and_write<R>(&mut self, p: &Path, f: &impl Fn(&mut Self) -> R) -> (R, anyhow::Result<()>) {
        let lock = lock_settings(p, LOCK_WAIT);
        let read = lock.and_then(|lock| Ok((lock, Self::load_there(p)?)));
        let (_lock, now) = match read {
            Ok(r) => r,
            Err(e) => return (f(self), Err(e)),
        };
        // No file: nothing is saved yet, or somebody removed it. The list here is then the only
        // one, and has the unsaved changes too.
        if let Some(mut now) = now {
            now.install = now.install.or_else(|| self.install.take());
            let unsaved = std::mem::take(&mut self.unsaved);
            unsaved.0.iter().for_each(|f| f(&mut now));
            now.unsaved = unsaved;
            *self = now;
        }
        let r = f(self);
        (r, self.write(p))
    }

    /// The settings in `p`, `None` without a file. The error is for a file that does not read.
    fn load_there(p: &Path) -> anyhow::Result<Option<Self>> {
        match p.try_exists() {
            Ok(false) => Ok(None),
            _ => Self::load_from(p)
                .map(Some)
                .map_err(|e| anyhow::anyhow!("not saved: the settings file does not read, and it is not replaced ({e:#})")),
        }
    }

    fn write(&self, p: &Path) -> anyhow::Result<()> {
        remove_left_over(p);
        write_private(p, toml::to_string_pretty(self)?.as_bytes())
    }

    /// Write all of these settings. This loses what another window saved: the window uses
    /// [`Self::update`].
    #[allow(dead_code)] // the test client and the tests
    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&path())
    }

    /// Write the settings to `p`, never over a file that does not read (it may
    /// hold the only copy of the saved servers).
    #[allow(dead_code)] // the test client and the tests
    pub fn save_to(&self, p: &Path) -> anyhow::Result<()> {
        let _lock = lock_settings(p, LOCK_WAIT)?;
        Self::load_there(p)?;
        self.write(p)
    }

    /// Out-of-range values from a hand-edited file, brought back into range.
    pub fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { 1.0 };
        self.app = self.app.sanitized();
        for s in &mut self.servers {
            s.profile = std::mem::take(&mut s.profile).sanitized();
        }
        self.check_default();
        self
    }

    /// No default when no server has its name: a later server with that name does not take
    /// the place of a forgotten one.
    pub fn check_default(&mut self) {
        self.default.take_if(|d| !self.servers.iter().any(|s| s.name == *d));
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    /// Rename a server (matched by address). Names are unique: `false` when
    /// another server has that name or it is empty. The default follows.
    pub fn rename(&mut self, address: &str, new: &str) -> bool {
        let new = new.trim();
        let hp = normalize_address(address);
        if new.is_empty() || self.servers.iter().any(|s| s.name == new && s.host_port() != hp) {
            return false;
        }
        let Some(s) = self.servers.iter_mut().find(|s| s.host_port() == hp) else { return false };
        let old = std::mem::replace(&mut s.name, new.to_string());
        if self.default.as_deref() == Some(old.as_str()) {
            self.default = Some(new.to_string());
        }
        true
    }

    /// Find by name, or by address, or the default / only server.
    pub fn find(&self, which: Option<&str>) -> Option<&ServerEntry> {
        match which {
            // A shortcut or a start entry can still name the address before the last change.
            Some(w) => {
                let hp = normalize_address(w);
                let now = self.servers.iter().find(|s| s.name == w || s.address == w || s.host_port() == hp);
                now.or_else(|| self.servers.iter().find(|s| s.was.contains(&hp)))
            }
            None => self.default.as_deref().and_then(|d| self.servers.iter().find(|s| s.name == d)).or(if self.servers.len() == 1 {
                self.servers.first()
            } else {
                None
            }),
        }
    }

    /// Insert or replace (matched by address).
    pub fn upsert(&mut self, e: ServerEntry) {
        let hp = e.host_port();
        // Signing in again (a new token) keeps the place in the list.
        match self.servers.iter().position(|s| s.host_port() == hp) {
            Some(i) => self.servers[i] = e.clone(),
            None => self.servers.push(e.clone()),
        }
        if self.default.is_none() {
            self.default = Some(e.name);
        }
    }

    /// Save a server after signing in. Signing in again to a saved server
    /// (a new token, another user) keeps the name the owner gave it, its
    /// profile and its certificate: only [`Self::accept_certificate`] (the
    /// warning of D41) changes a saved certificate.
    pub fn signed_in(&mut self, mut e: ServerEntry) -> ServerEntry {
        let hp = e.host_port();
        if let Some(old) = self.servers.iter().find(|s| s.host_port() == hp) {
            e.name = old.name.clone();
            e.profile = old.profile.clone();
            (e.also, e.was) = (old.also.clone(), old.was.clone());
            if crate::tls::normalize_fp(&old.fingerprint) != crate::tls::normalize_fp(&e.fingerprint) {
                tracing::warn!("signing in again did not change the saved certificate of {}", e.name);
                e.fingerprint = old.fingerprint.clone();
            }
        } else if self.servers.iter().any(|s| s.name == e.name) {
            // Two boxes with the same name: tell them apart by address.
            e.name = format!("{} ({})", e.name, e.address);
        }
        self.upsert(e.clone());
        e
    }

    /// The user accepted a box's new certificate on the warning (D41); `false`
    /// when no box is saved at that address.
    pub fn accept_certificate(&mut self, address: &str, fingerprint: &str) -> bool {
        let hp = normalize_address(address);
        match self.servers.iter_mut().find(|s| s.host_port() == hp) {
            Some(s) => {
                s.fingerprint = fingerprint.to_string();
                true
            }
            None => false,
        }
    }

    /// Record what a box said about its tunnel; `true` when that changed something.
    pub fn set_tunnel(&mut self, host_port: &str, tunnel: Option<String>) -> bool {
        match self.servers.iter_mut().find(|s| s.host_port() == host_port) {
            Some(s) if s.tunnel != tunnel => {
                s.tunnel = tunnel;
                true
            }
            _ => false,
        }
    }

    /// The box saved at `old` answers at `new` now (D192): only the address changes. `false`
    /// when nothing changed, also when another entry already has the new address.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn relocate(&mut self, old: &str, new: &str) -> bool {
        if old == new || self.servers.iter().any(|s| s.host_port() == new) {
            return false;
        }
        let Some(s) = self.servers.iter_mut().find(|s| s.host_port() == old) else { return false };
        s.address = new.to_string();
        s.was.retain(|a| a != new && a != old);
        s.was.insert(0, old.to_string());
        // The first address stays: a start entry or a shortcut can have it.
        if s.was.len() > 4 {
            s.was.remove(3);
        }
        true
    }

    /// Record the addresses a box says it has; `true` when that changed something.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn set_also(&mut self, host_port: &str, also: &[String]) -> bool {
        match self.servers.iter_mut().find(|s| s.host_port() == host_port) {
            Some(s) if s.also != also => {
                s.also = also.to_vec();
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, which: &str) -> bool {
        let before = self.servers.len();
        let hp = normalize_address(which);
        self.servers.retain(|s| s.name != which && s.host_port() != hp);
        self.check_default();
        self.servers.len() != before
    }

    pub fn device_name(&self) -> String {
        self.device_name.clone().unwrap_or_else(|| self.default_device_name())
    }

    /// The name that the person typed for this device; empty or the default one is the default.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn name_device(&mut self, typed: &str) {
        let d = typed.trim();
        self.device_name = (!d.is_empty() && d != self.default_device_name()).then(|| d.to_string());
    }

    /// The name of this computer and the mark of this installation, so that two computers with
    /// the same name are two devices on the box.
    pub fn default_device_name(&self) -> String {
        match &self.install {
            Some(m) => tapkvm_reach::device::marked(&hostname(), m),
            None => hostname(),
        }
    }
}

pub fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .or_else(mac_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "tapkvm-client".into())
}

/// The computer name of a Mac, which has no file or variable with it. Asked one time.
fn mac_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    if !cfg!(target_os = "macos") {
        return None;
    }
    NAME.get_or_init(|| {
        let out = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings file as the client 1.4.0 reads it: its fields and choices, from the tag
    /// v1.4.0. Do not change this for a new field: it shows what a step back reads.
    mod v1_4_0 {
        #![allow(dead_code)]
        use serde::Deserialize;
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Scaling {
            Fit,
            Fill,
            Stretch,
            Actual,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum LocalCursor {
            Crosshair,
            Arrow,
            Hidden,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Theme {
            System,
            Dark,
            Light,
        }
        #[derive(Deserialize)]
        pub struct Profile {
            pub allow_unencrypted_video: Option<bool>,
            pub reconnect: Option<bool>,
            pub scaling: Option<Scaling>,
            pub smooth: Option<bool>,
            pub start_fullscreen: Option<bool>,
            pub show_stats: Option<bool>,
            pub audio: Option<bool>,
            pub volume: Option<f32>,
            pub muted: Option<bool>,
            pub take_control_on_connect: Option<bool>,
            pub cursor: Option<LocalCursor>,
            pub invert_scroll: Option<bool>,
            pub scroll_speed: Option<f32>,
            pub confirm_power: Option<bool>,
            pub notes: Option<String>,
        }
        #[derive(Deserialize)]
        pub struct ServerEntry {
            pub name: String,
            pub address: String,
            pub fingerprint: String,
            pub username: String,
            pub token: String,
            pub device_id: Option<i64>,
            pub profile: Option<Profile>,
            pub tunnel: Option<String>,
            #[serde(default)]
            pub also: Vec<String>,
            #[serde(default)]
            pub was: Vec<String>,
        }
        #[derive(Deserialize)]
        pub struct AppPrefs {
            pub theme: Option<Theme>,
            pub ui_scale: Option<f32>,
            pub snapshot_dir: Option<String>,
            pub check_updates: Option<bool>,
            pub update_from_github: Option<bool>,
            pub update_repo: Option<String>,
            pub install_updates: Option<bool>,
            pub connect_on_start: Option<bool>,
            pub confirm_close: Option<bool>,
            pub show_toolbar: Option<bool>,
            pub show_status_bar: Option<bool>,
        }
        #[derive(Deserialize)]
        pub struct ClientConfig {
            pub servers: Vec<ServerEntry>,
            pub default: Option<String>,
            pub device_name: Option<String>,
            pub volume: Option<f32>,
            pub muted: Option<bool>,
            pub app: Option<AppPrefs>,
        }
    }

    /// Going back to the last release: it reads what this version wrote, with each setting in
    /// use and with each choice, and keeps the servers and their sign-ins.
    #[test]
    fn the_last_release_reads_the_settings_of_this_version() {
        for i in 0..4 {
            let profile = Profile {
                scaling: Scaling::ALL[i].0,
                cursor: LocalCursor::ALL[i % 3].0,
                volume: Some(0.5),
                muted: Some(true),
                scroll_speed: 2.0,
                notes: "rack 2".into(),
                ..Profile::default()
            };
            let c = ClientConfig {
                servers: vec![ServerEntry {
                    name: "rack".into(),
                    address: "192.0.2.5".into(),
                    fingerprint: "ab".repeat(32),
                    username: "ann".into(),
                    token: "tok".into(),
                    device_id: Some(7),
                    profile,
                    tunnel: Some("kvm.example.com".into()),
                    also: vec!["192.0.2.6:443".into()],
                    was: vec!["192.0.2.4:443".into()],
                }],
                default: Some("rack".into()),
                device_name: Some("desk".into()),
                install: Some("k3f9".into()),
                volume: 0.25,
                muted: true,
                app: AppPrefs {
                    theme: [Theme::Dark, Theme::Light, Theme::System][i % 3],
                    ui_scale: 1.5,
                    snapshot_dir: "/tmp/x".into(),
                    update_repo: "a/b".into(),
                    ..AppPrefs::default()
                },
                ..ClientConfig::default()
            };
            let text = toml::to_string_pretty(&c).unwrap();
            let old: v1_4_0::ClientConfig = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
            let s = &old.servers[0];
            assert_eq!((s.name.as_str(), s.token.as_str(), s.device_id), ("rack", "tok", Some(7)));
            assert_eq!((s.also.len(), s.was.len(), s.tunnel.as_deref()), (1, 1, Some("kvm.example.com")));
            assert_eq!((old.default.as_deref(), old.volume), (Some("rack"), Some(0.25)));
            assert!(old.app.is_some_and(|a| a.ui_scale == Some(1.5) && a.theme.is_some()));
            assert!(s.profile.as_ref().is_some_and(|p| p.scaling.is_some() && p.cursor.is_some() && p.scroll_speed == Some(2.0)));
        }
    }

    /// This version after a step back from a later one: a setting or a choice that it does not
    /// know never costs the saved servers, and the file is not set aside as damaged.
    #[test]
    fn settings_of_a_later_version_keep_the_servers() {
        let dir = std::env::temp_dir().join(format!("tapkvm-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("client.toml");
        let text = r#"
            default = "rack"
            volume = 0.5
            later_too = "x"
            [[servers]]
            name = "rack"
            address = "192.0.2.5"
            fingerprint = "ab"
            username = "ann"
            token = "tok"
            later = [1, 2]
            [servers.profile]
            scaling = "smart"
            cursor = { shape = "ring" }
            scroll_speed = 2.0
            later = true
            [app]
            theme = "contrast"
            ui_scale = 1.5
            [later]
            x = 1
        "#;
        std::fs::write(&p, text).unwrap();
        let (mut c, said) = ClientConfig::load_or_recover(&p);
        assert_eq!(said, None);
        assert_eq!((c.servers[0].token.as_str(), c.default.as_deref()), ("tok", Some("rack")));
        let pr = &c.servers[0].profile;
        assert_eq!((pr.scaling, pr.cursor, pr.scroll_speed), (Scaling::Stretch, LocalCursor::Crosshair, 2.0));
        assert_eq!((c.app.theme, c.app.ui_scale), (Theme::System, 1.5));
        // And it can save.
        c.update_at(&p, |c| c.muted = true).1.unwrap();
        let again = ClientConfig::load_from(&p).unwrap();
        assert!(again.muted && again.servers[0].token == "tok");
        assert!(damaged_copies(&p).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn addresses() {
        assert_eq!(normalize_address("pi.local"), "pi.local:443");
        assert_eq!(normalize_address("https://pi.local:8443/"), "pi.local:8443");
        assert_eq!(normalize_address("10.0.0.5"), "10.0.0.5:443");
        assert_eq!(normalize_address("[fe80::1]"), "[fe80::1]:443");
        assert_eq!(normalize_address("[fe80::1]:8443"), "[fe80::1]:8443");
        // Bare IPv6 literals (as typed by users or found via mDNS) get brackets.
        assert_eq!(normalize_address("fe80::1"), "[fe80::1]:443");
        assert_eq!(normalize_address("2001:db8::5"), "[2001:db8::5]:443");
        assert_eq!(normalize_address("  pi.local  "), "pi.local:443");
    }

    #[test]
    fn old_files_load_with_default_volume() {
        // A config written before volume/mute existed.
        let old = r#"
default = "pi"

[[servers]]
name = "pi"
address = "pi.local:443"
fingerprint = "ab"
username = "tv"
token = "t"
"#;
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert_eq!(c.servers.len(), 1);
        assert_eq!(c.volume, 1.0);
        assert!(!c.muted);
        assert_eq!(ClientConfig::default().volume, 1.0);
        // Round trip keeps the new fields.
        let c = ClientConfig { volume: 0.4, muted: true, ..c };
        let back: ClientConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!((back.volume, back.muted), (0.4, true));
        assert_eq!(back.servers, c.servers);
    }

    /// D170: a settings file from before 1.2.0 has no install_updates: it
    /// loads with it on, as a new one. Turned off, it is written and read back.
    #[test]
    fn old_files_install_updates_automatically() {
        let old = "[app]\ntheme = \"dark\"\ncheck_updates = true\nupdate_from_github = true\n";
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert!(c.app.install_updates, "on for a file without it");
        assert!(AppPrefs::default().install_updates, "on by default");
        let mut c = c;
        c.app.install_updates = false;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("install_updates = false"), "{text}");
        assert!(!toml::from_str::<ClientConfig>(&text).unwrap().app.install_updates);
    }

    #[test]
    fn files_without_profiles_load_and_default_profiles_are_not_written() {
        let old = "[[servers]]\nname = \"pi\"\naddress = \"pi.local:443\"\nfingerprint = \"ab\"\nusername = \"tv\"\ntoken = \"t\"\n";
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert!(c.servers[0].profile.is_default() && c.app.is_default());
        let p = &c.servers[0].profile;
        assert!(p.allow_unencrypted_video && p.reconnect && p.audio && p.smooth && p.confirm_power, "behaves as before profiles");
        assert_eq!((p.scaling, p.cursor, p.scroll_speed), (Scaling::Stretch, LocalCursor::Crosshair, 1.0), "stretched by default (D133)");
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(!text.contains("profile") && !text.contains("[app]"), "{text}");
        // Changed values are written and read back.
        let mut c = c;
        c.servers[0].profile = Profile {
            scaling: Scaling::Actual,
            allow_unencrypted_video: false,
            volume: Some(0.3),
            notes: "rack 2".into(),
            ..Default::default()
        };
        c.app.theme = Theme::Dark;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("scaling = \"actual\"") && text.contains("theme = \"dark\""), "{text}");
        let back: ClientConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.servers, c.servers);
        assert_eq!(back.app, c.app);
        // A field a newer version adds is ignored by this one, not an error.
        assert!(toml::from_str::<ClientConfig>(&format!("{text}\n[future]\nx = 1\n")).is_ok());
    }

    #[test]
    fn hand_edited_values_are_brought_into_range() {
        let text = "volume = 9.0\n[app]\nui_scale = 40.0\n[[servers]]\nname = \"a\"\naddress = \"a\"\nfingerprint = \"\"\nusername = \"\"\ntoken = \"\"\n[servers.profile]\nscroll_speed = 0.0\nvolume = -2.0\n";
        let c = toml::from_str::<ClientConfig>(text).unwrap().sanitized();
        assert_eq!((c.volume, c.app.ui_scale), (1.0, 2.0));
        assert_eq!((c.servers[0].profile.scroll_speed, c.servers[0].profile.volume), (0.25, Some(0.0)));
        let long = Profile { notes: "é".repeat(900), scroll_speed: f32::NAN, ..Default::default() }.sanitized();
        assert_eq!((long.notes.chars().count(), long.scroll_speed), (500, 1.0));
    }

    #[test]
    fn scaling_sizes() {
        // A 1920×1080 picture in a 1000×1000 area.
        let (w, h) = Scaling::Fit.size(1920.0, 1080.0, 1000.0, 1000.0, 1.0);
        assert!((w - 1000.0).abs() < 0.01 && (h - 562.5).abs() < 0.01, "{w}x{h}");
        assert_eq!(Scaling::Fill.size(1920.0, 1080.0, 1000.0, 1000.0, 1.0).1, 1000.0);
        assert_eq!(Scaling::Stretch.size(1920.0, 1080.0, 1000.0, 800.0, 1.0), (1000.0, 800.0));
        assert_eq!(
            Scaling::Actual.size(1920.0, 1080.0, 1000.0, 1000.0, 2.0),
            (960.0, 540.0),
            "one source pixel per screen pixel on a 2x display"
        );
        assert_eq!(Scaling::Fit.size(0.0, 0.0, 100.0, 100.0, 1.0), (0.0, 0.0));
        assert!(Scaling::ALL.iter().all(|(s, l)| s.label() == *l));
    }

    #[test]
    fn rename_keeps_names_unique_and_the_default() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), ..Default::default() });
        c.upsert(ServerEntry { name: "lab".into(), address: "10.0.0.9".into(), ..Default::default() });
        assert!(!c.rename("10.0.0.9", "pi"), "taken");
        assert!(!c.rename("10.0.0.9", "  "), "empty");
        assert!(!c.rename("nowhere", "x"));
        assert!(c.rename("pi.local:443", "Living room"));
        assert_eq!(c.default.as_deref(), Some("Living room"), "the default follows the rename");
        assert!(c.rename("pi.local", "Living room"), "its own name again is fine");
        // Signing in again keeps the position and replaces the entry.
        c.upsert(ServerEntry { name: "Living room".into(), address: "pi.local".into(), token: "new".into(), ..Default::default() });
        assert_eq!(c.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Living room", "lab"]);
        assert_eq!(c.servers[0].token, "new");
        // Signing in again keeps the owner's name and profile; a second box
        // with the same name is told apart.
        c.servers[0].profile.scaling = Scaling::Fill;
        let e =
            c.signed_in(ServerEntry { name: "tapkvm".into(), address: "pi.local:443".into(), token: "t3".into(), ..Default::default() });
        assert_eq!((e.name.as_str(), e.profile.scaling, c.servers[0].token.as_str()), ("Living room", Scaling::Fill, "t3"));
        let e = c.signed_in(ServerEntry { name: "lab".into(), address: "10.0.0.77".into(), ..Default::default() });
        assert_eq!(e.name, "lab (10.0.0.77)");
        assert_eq!(c.servers.len(), 3);
    }

    /// The router gave the box another address: the entry stays the same one, with its name,
    /// sign-in, profile and place as the default. Its old address still finds it.
    #[test]
    fn a_new_address_changes_nothing_else() {
        let mut c = ClientConfig::default();
        let box_ = ServerEntry {
            name: "Rack".into(),
            address: "192.168.1.20".into(),
            fingerprint: "aa".repeat(32),
            token: "t".into(),
            ..Default::default()
        };
        c.upsert(box_.clone());
        c.upsert(ServerEntry { name: "lab".into(), address: "192.168.1.30".into(), ..Default::default() });
        c.servers[0].profile.scaling = Scaling::Fill;
        assert!(c.relocate("192.168.1.20:443", "192.168.1.55:443"));
        let s = c.find(None).unwrap();
        assert_eq!(
            (s.name.as_str(), s.host_port().as_str(), s.token.as_str(), s.profile.scaling),
            ("Rack", "192.168.1.55:443", "t", Scaling::Fill)
        );
        assert_eq!(s.fingerprint, box_.fingerprint);
        assert_eq!(c.find(Some("192.168.1.20")).unwrap().name, "Rack", "a start entry with the old address");
        assert!(!c.relocate("192.168.1.20:443", "192.168.1.55:443"), "once");
        assert!(!c.relocate("192.168.1.55:443", "192.168.1.30:443"), "the address of another entry is not taken");
        // A box saved at the old address comes first, and signing in again keeps what is known.
        c.upsert(ServerEntry { name: "new".into(), address: "192.168.1.20".into(), ..Default::default() });
        assert_eq!(c.find(Some("192.168.1.20")).unwrap().name, "new");
        let e = c.signed_in(ServerEntry { token: "t2".into(), address: "192.168.1.55".into(), ..box_ });
        assert_eq!(e.was, ["192.168.1.20:443"]);
        for n in 60..70 {
            let now = c.find(Some("Rack")).unwrap().host_port();
            assert!(c.relocate(&now, &format!("192.168.1.{n}:443")));
        }
        assert_eq!(c.find(Some("Rack")).unwrap().was.len(), 4, "the list does not grow for ever");
        assert_eq!(c.find(Some("Rack")).unwrap().was[3], "192.168.1.20:443", "the first address stays: a start entry can have it");
        let back: ClientConfig = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.find(Some("Rack")).unwrap().was, c.find(Some("Rack")).unwrap().was);
    }

    #[test]
    fn find_and_upsert() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), ..Default::default() });
        c.upsert(ServerEntry { name: "lab".into(), address: "10.0.0.9:8443".into(), ..Default::default() });
        assert_eq!(c.find(None).unwrap().name, "pi", "first becomes default");
        assert_eq!(c.find(Some("10.0.0.9:8443")).unwrap().name, "lab");
        assert_eq!(c.find(Some("pi.local:443")).unwrap().name, "pi");
        c.upsert(ServerEntry { name: "pi2".into(), address: "pi.local:443".into(), ..Default::default() });
        assert_eq!(c.servers.len(), 2, "same address replaced");
        assert!(c.remove("lab"));
        assert!(!c.remove("lab"));
        // The window forgets by address: the default does not keep the name of a server that
        // is gone, and the next one becomes the default.
        assert!(c.remove("pi.local:443"));
        assert_eq!(c.default, None);
        c.upsert(ServerEntry { name: "new".into(), address: "10.0.0.7".into(), ..Default::default() });
        assert_eq!(c.default.as_deref(), Some("new"));
        // A file from an older version can have such a default.
        c.default = Some("gone".into());
        assert_eq!(c.sanitized().default, None);
    }

    fn entry(name: &str, address: &str) -> ServerEntry {
        ServerEntry { name: name.into(), address: address.into(), token: format!("token of {name}"), ..Default::default() }
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tapkvm-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Two windows: each one saved all that it read at its start, so a forgotten box came
    /// back with its token, and a new box or a preference of the other window was lost.
    #[test]
    fn a_window_keeps_what_another_window_saved() {
        let dir = folder("windows");
        let p = dir.join("client.toml");
        let mut first = ClientConfig::default();
        first.update_at(&p, |c| [entry("pi", "10.0.0.5"), entry("lab", "10.0.0.6")].map(|e| c.upsert(e))).1.unwrap();
        let mut a = ClientConfig::load_from(&p).unwrap();
        let mut b = ClientConfig::load_from(&p).unwrap();
        a.update_at(&p, |c| c.remove("10.0.0.6:443")).1.unwrap();
        a.update_at(&p, |c| c.app.install_updates = false).1.unwrap();
        a.update_at(&p, |c| c.signed_in(entry("new", "10.0.0.7"))).1.unwrap();
        b.update_at(&p, |c| c.app.show_toolbar = false).1.unwrap();
        // What the box said is kept only for a box that is still saved.
        assert!(!b.update_at(&p, |c| c.set_tunnel("10.0.0.6:443", Some("kvm.example.com".into()))).0);
        let now = ClientConfig::load_from(&p).unwrap();
        let names = |c: &ClientConfig| c.servers.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&now), ["pi", "new"]);
        assert_eq!(names(&b), names(&now), "the second window has the list of now");
        assert!(!now.app.install_updates && !now.app.show_toolbar, "both changes");
        assert!(!std::fs::read_to_string(&p).unwrap().contains("token of lab"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two saves at the same moment: every change is in the file, and the file is whole.
    #[test]
    fn two_windows_that_save_at_the_same_moment_lose_nothing() {
        let dir = folder("threads");
        let p = dir.join("client.toml");
        std::thread::scope(|t| {
            for w in 0..2 {
                let p = &p;
                t.spawn(move || {
                    let mut c = ClientConfig::default();
                    for i in 0..20 {
                        c.update_at(p, move |c| c.upsert(entry(&format!("{w}-{i}"), &format!("10.0.{w}.{i}")))).1.unwrap();
                        // A person is not faster than this, and the other window gets its turn.
                        std::thread::sleep(Duration::from_millis(5));
                    }
                });
            }
        });
        assert_eq!(ClientConfig::load_from(&p).unwrap().servers.len(), 40);
        assert!(beside(&p, ".tmp").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A change that could not be written stays in the window, also after the next change, and
    /// is written with the first save that works. What another window saved meanwhile stays too.
    #[test]
    fn a_change_that_was_not_saved_is_kept_until_a_save_works() {
        let dir = folder("unsaved");
        let good = dir.join("client.toml");
        let mut first = ClientConfig::default();
        first.update_at(&good, |c| [entry("pi", "10.0.0.5"), entry("lab", "10.0.0.6")].map(|e| c.upsert(e))).1.unwrap();
        let mut a = ClientConfig::load_from(&good).unwrap();
        let names = |c: &ClientConfig| c.servers.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        // This file can be read but not replaced, also by root: with its long name, the name of
        // the temporary file is longer than a file system takes.
        let p = dir.join("c".repeat(248));
        std::fs::rename(&good, &p).unwrap();
        let before = std::fs::read(&p).unwrap();
        assert!(a.update_at(&p, |c| c.signed_in(entry("new", "10.0.0.7"))).1.is_err());
        assert!(a.update_at(&p, |c| c.signed_in(ServerEntry { token: "again".into(), ..entry("pi", "10.0.0.5") })).1.is_err());
        assert!(a.update_at(&p, |c| c.muted = true).1.is_err());
        assert_eq!(names(&a), ["pi", "lab", "new"], "the box of the sign-in that was not saved");
        assert_eq!(a.servers[0].token, "again", "Reconnect uses the new sign-in");
        assert_eq!(std::fs::read(&p).unwrap(), before, "nothing is written yet");
        // Writing works again.
        std::fs::rename(&p, &good).unwrap();
        let p = good;
        // Another window forgets a box: it does not come back.
        let mut b = ClientConfig::load_from(&p).unwrap();
        b.update_at(&p, |c| c.remove("10.0.0.6:443")).1.unwrap();
        a.update_at(&p, |c| c.app.show_toolbar = false).1.unwrap();
        for c in [&a, &ClientConfig::load_from(&p).unwrap()] {
            assert_eq!(names(c), ["pi", "new"]);
            assert!(c.servers[0].token == "again" && c.muted && !c.app.show_toolbar);
        }
        // Written once: a change that another window makes later is not undone.
        b.update_at(&p, |c| c.muted = false).1.unwrap();
        a.update_at(&p, |c| c.app.show_status_bar = false).1.unwrap();
        assert!(!a.muted && !ClientConfig::load_from(&p).unwrap().muted);
        // A file that does not read for a moment: the same.
        std::fs::write(&p, "servers = 5").unwrap();
        assert!(a.update_at(&p, |c| c.volume = 0.25).1.is_err());
        ClientConfig::default().write(&p).unwrap();
        a.update_at(&p, |c| c.muted = true).1.unwrap();
        assert!(a.muted && ClientConfig::load_from(&p).unwrap().volume == 0.25);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A window that hangs with the lock: a save waits for a short time and says so. A window
    /// that died has no lock any more.
    #[test]
    fn a_lock_never_stops_the_saves_for_ever() {
        const NAME: &str = "config::tests::a_lock_never_stops_the_saves_for_ever";
        if let Some(p) = std::env::var_os("TAPKVM_TEST_HOLDS_LOCK") {
            // The second program: it takes the lock, says so, and does nothing until it is stopped.
            let _lock = lock_settings(Path::new(&p), Duration::ZERO).unwrap().unwrap();
            std::fs::write(with_end(Path::new(&p), ".held"), "").unwrap();
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        let dir = folder("dead");
        let p = dir.join("client.toml");
        let mut other = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME])
            .env("TAPKVM_TEST_HOLDS_LOCK", &p)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !with_end(&p, ".held").exists() {
            assert!(Instant::now() < until, "the second program has no lock");
            std::thread::sleep(Duration::from_millis(10));
        }
        let e = lock_settings(&p, Duration::from_millis(50)).unwrap_err().to_string();
        assert!(e.contains("another TapKVM window"), "{e}");
        other.kill().unwrap();
        other.wait().unwrap();
        ClientConfig::default().update_at(&p, |c| c.muted = true).1.unwrap();
        assert!(ClientConfig::load_from(&p).unwrap().muted, "the lock ended with its program");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only this user reads the settings, and a temporary file that a stopped program left
    /// is deleted: it can hold sign-ins.
    #[test]
    fn a_save_keeps_the_settings_private() {
        let dir = folder("private");
        let p = dir.join("client.toml");
        let (left, fresh) = (with_end(&p, ".tmp-1-1"), with_end(&p, ".tmp-2-2"));
        for f in [&left, &fresh] {
            std::fs::write(f, "token").unwrap();
        }
        let old = std::time::SystemTime::now() - Duration::from_secs(600);
        std::fs::File::options().write(true).open(&left).unwrap().set_modified(old).unwrap();
        ClientConfig::default().update_at(&p, |c| c.upsert(entry("pi", "10.0.0.5"))).1.unwrap();
        assert!(!left.exists() && fresh.exists(), "another program can still write the fresh one");
        #[cfg(unix)]
        for f in [p.clone(), with_end(&p, ".lock")] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600, "{}", f.display());
        }
        // A file that does not read is not replaced, and the change stays in this window.
        std::fs::write(&p, "servers = 5").unwrap();
        let mut c = ClientConfig::default();
        assert!(c.update_at(&p, |c| c.muted = true).1.is_err() && c.muted);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "servers = 5");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A box lists two devices with one name as one, and revokes them together. So two
    /// installations have different names, also on computers with the same name.
    #[test]
    fn each_installation_has_its_own_device_name() {
        let dir = folder("device");
        let start = |n: &str| ClientConfig::load_or_recover(&dir.join(n)).0;
        let mut a = start("a.toml");
        let names: std::collections::BTreeSet<_> = (0..8).map(|n| start(&format!("{n}.toml")).device_name()).collect();
        assert!(names.len() > 1, "{names:?}");
        assert!(names.iter().all(|n| n.starts_with(&hostname().chars().take(48).collect::<String>()) && n.chars().count() <= 64));
        // Kept with the first save, also when a window without the mark saves later.
        let p = dir.join("a.toml");
        a.update_at(&p, |_| ()).1.unwrap();
        ClientConfig::default().update_at(&p, |c| c.muted = true).1.unwrap();
        assert_eq!(start("a.toml").device_name(), a.device_name());
        // A name that the person chose stays as it is; the default one is not written down.
        a.name_device(" desk ");
        assert_eq!(a.device_name(), "desk");
        a.name_device(&a.default_device_name());
        assert_eq!(a.device_name, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_box_gets_device_details_only_after_a_consent() {
        let read = |t: &str| toml::from_str::<Profile>(t).unwrap();
        assert!(!Profile::default().share_details && !read("audio = true").share_details);
        assert!(read("share_details = true").share_details);
        // The choice of 1.7.1 for all boxes said that the box forgets: each box asks again (D263).
        let old = "[app]\nshare_details = true\n[[servers]]\nname = \"a\"\naddress = \"a\"\nfingerprint = \"\"\nusername = \"u\"\ntoken = \"t\"\n";
        assert!(!toml::from_str::<ClientConfig>(old).unwrap().servers[0].profile.share_details);
    }

    /// A file from before 1.6.0, and a value of a later version: Automatic.
    #[test]
    fn video_decoding_is_read_from_every_settings_file() {
        let read = |t: &str| toml::from_str::<AppPrefs>(t).unwrap();
        assert_eq!(read("theme = \"dark\"").video_decoding, VideoDecoding::Automatic);
        assert_eq!(read("video_decoding = \"software\"").video_decoding, VideoDecoding::Software);
        assert_eq!(read("video_decoding = \"automatic\"").video_decoding, VideoDecoding::Automatic);
        assert_eq!(read("video_decoding = \"hardware\"").video_decoding, VideoDecoding::Hardware);
        let later = read("video_decoding = \"quantum\"\ntheme = \"dark\"");
        assert_eq!((later.video_decoding, later.theme), (VideoDecoding::Automatic, Theme::Dark));
        let (was, now) = (AppPrefs::default(), AppPrefs { video_decoding: VideoDecoding::Software, ..Default::default() });
        let mut other = AppPrefs { theme: Theme::Light, ..Default::default() };
        other.take_changes(&was, &now);
        assert_eq!((other.video_decoding, other.theme), (VideoDecoding::Software, Theme::Light));
    }

    #[test]
    fn only_what_the_person_changed_is_taken_over() {
        let shown = AppPrefs::default();
        let mut now = AppPrefs { install_updates: false, ..shown.clone() };
        now.take_changes(&shown, &AppPrefs { theme: Theme::Dark, ..shown.clone() });
        assert_eq!(now, AppPrefs { install_updates: false, theme: Theme::Dark, ..shown });
        let shown = Profile::default();
        let mut now = Profile { smooth: false, ..Default::default() };
        now.take_changes(&shown, &Profile { volume: Some(0.5), ..Default::default() });
        assert_eq!(now, Profile { smooth: false, volume: Some(0.5), ..Default::default() });
    }

    /// 1.2.0 audit: signing in again never changes the certificate saved for a
    /// box. Only accepting the change on the warning (D41) does.
    #[test]
    fn signing_in_again_never_changes_a_saved_certificate() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), fingerprint: "aa".repeat(32), ..Default::default() });
        let e = c.signed_in(ServerEntry {
            name: "pi".into(),
            address: "pi.local:443".into(),
            fingerprint: "bb".repeat(32),
            token: "new".into(),
            ..Default::default()
        });
        assert_eq!(e.fingerprint, "aa".repeat(32), "the entry to play is pinned to the saved certificate");
        assert_eq!(c.servers[0].fingerprint, "aa".repeat(32), "the saved certificate stays");
        assert!(c.accept_certificate("pi.local", &"bb".repeat(32)));
        assert_eq!(c.servers[0].fingerprint, "bb".repeat(32), "accepted on the warning");
    }

    /// 1.2.0 audit: a file that does not read is moved aside (never taken as
    /// empty), and a save never replaces a file that does not read.
    #[test]
    fn a_settings_file_that_does_not_read_is_moved_aside_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("tapkvm-config-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("client.toml");
        // Missing: empty settings, nothing said.
        let (c, said) = ClientConfig::load_or_recover(&p);
        assert!(c.servers.is_empty() && said.is_none());
        std::fs::write(&p, "servers = 5").unwrap();
        // A save does not replace it.
        assert!(ClientConfig::default().save_to(&p).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "servers = 5");
        let (c, said) = ClientConfig::load_or_recover(&p);
        assert!(c.servers.is_empty());
        let said = said.expect("the window says so");
        assert!(said.contains("could not be read") && said.contains("client.toml.bad-"), "{said}");
        assert!(!p.exists(), "moved aside");
        assert!(said.contains("holds the sign-ins: delete it"), "{said}");
        let kept = damaged_copies(&p);
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), "servers = 5");
        // Now a save writes a new file.
        ClientConfig::default().save_to(&p).unwrap();
        assert!(ClientConfig::load_from(&p).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
