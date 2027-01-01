//! # tapkvm-proto: the TapKVM wire protocol
//!
//! Shared by `tapkvm-server`, `tapkvm-client`, the web GUI (re-implemented in JS) and
//! the future iOS/Android apps. The full human-readable spec lives in
//! `docs/PROTOCOL.md`; keep both in sync and bump [`PROTOCOL_VERSION`] on any
//! breaking change.
//!
//! ## Transport
//! One WebSocket over TLS: `wss://<host>/api/stream`.
//! * **Text messages** carry JSON [`Control`] messages (both directions).
//! * **Binary messages** carry one media unit each: a 16-byte [`FrameHeader`]
//!   followed by the payload (one H.264 Annex-B access unit, or one Opus packet).

use serde::{Deserialize, Serialize};

pub mod report;
pub use report::StreamReport;

pub mod api;
pub mod audio_out;
pub mod h264;
pub mod mkv;
pub mod mouse;
pub mod record;
#[cfg(any(test, feature = "test-support"))]
pub mod samples;
pub mod yuv;

/// Bumped on any incompatible change to framing or control messages.
pub const PROTOCOL_VERSION: u8 = 1;

/// First two bytes of every binary frame.
pub const MAGIC: [u8; 2] = *b"XV";

/// Size of [`FrameHeader`] on the wire.
pub const HEADER_LEN: usize = 16;

/// mDNS service type advertised by the server.
pub const MDNS_SERVICE: &str = "_tapkvm._tcp.local.";

/// Kind of media carried in a binary frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MediaKind {
    /// One H.264 access unit in Annex-B format (start codes included).
    Video = 1,
    /// One Opus packet (48 kHz).
    Audio = 2,
}

impl MediaKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Video),
            2 => Some(Self::Audio),
            _ => None,
        }
    }
}

/// Bit flags in [`FrameHeader::flags`].
pub mod flags {
    /// Video: this access unit is an IDR (decoder can start here).
    pub const KEYFRAME: u8 = 0b0000_0001;
    /// Video: this access unit carries SPS/PPS.
    pub const HAS_CONFIG: u8 = 0b0000_0010;
    /// First frame after a pipeline restart / input recovery (decoder should reset).
    pub const DISCONTINUITY: u8 = 0b0000_0100;
}

/// 16-byte header in front of every binary media message.
///
/// ```text
/// offset size field
///  0     2    magic "XV"
///  2     1    protocol version
///  3     1    kind (1 = video, 2 = audio)
///  4     1    flags (see [`flags`])
///  5     1    reserved (0)
///  6     2    generation (u16 BE): increments on every pipeline restart
///  8     8    pts in microseconds (u64 BE), server monotonic clock shared by audio+video
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub kind: MediaKind,
    pub flags: u8,
    pub generation: u16,
    pub pts_us: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("frame shorter than header")]
    TooShort,
    #[error("bad magic")]
    BadMagic,
    #[error("unsupported protocol version {0}")]
    Version(u8),
    #[error("unknown media kind {0}")]
    Kind(u8),
}

impl FrameHeader {
    pub fn is_keyframe(&self) -> bool {
        self.flags & flags::KEYFRAME != 0
    }

    pub fn write_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&MAGIC);
        out.push(PROTOCOL_VERSION);
        out.push(self.kind as u8);
        out.push(self.flags);
        out.push(0);
        out.extend_from_slice(&self.generation.to_be_bytes());
        out.extend_from_slice(&self.pts_us.to_be_bytes());
    }

    /// Encode header + payload into one message buffer.
    pub fn encode(&self, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(HEADER_LEN + payload.len());
        self.write_to(&mut v);
        v.extend_from_slice(payload);
        v
    }

    /// Parse a binary message into header and payload slice.
    pub fn decode(buf: &[u8]) -> Result<(FrameHeader, &[u8]), FrameError> {
        if buf.len() < HEADER_LEN {
            return Err(FrameError::TooShort);
        }
        if buf[0..2] != MAGIC {
            return Err(FrameError::BadMagic);
        }
        if buf[2] != PROTOCOL_VERSION {
            return Err(FrameError::Version(buf[2]));
        }
        let kind = MediaKind::from_u8(buf[3]).ok_or(FrameError::Kind(buf[3]))?;
        let generation = u16::from_be_bytes([buf[6], buf[7]]);
        let pts_us = u64::from_be_bytes(buf[8..16].try_into().unwrap());
        Ok((FrameHeader { kind, flags: buf[4], generation, pts_us }, &buf[HEADER_LEN..]))
    }
}

/// HDMI input state as seen by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputState {
    /// Frames are flowing normally.
    Locked,
    /// Short gap (< 3 s): clients hold the last frame and show "buffering".
    Unstable,
    /// No signal / cable unplugged / recovery in progress.
    Lost,
    /// Server is starting (or restarting) the pipeline.
    Starting,
}

/// Audio availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioState {
    /// Opus packets are flowing.
    Active,
    /// Source currently sends no audio, or audio is paused because video input is lost.
    Paused,
    /// No audio hardware/clock (e.g. I2S wires not connected): show "No audio".
    Unavailable,
    /// Disabled by the admin.
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoConfig {
    /// WebCodecs-style codec string, e.g. `avc1.640028`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Index into the quality ladder (0 = best).
    pub level: u8,
}

/// One level of the quality ladder, as shown to viewers (D125).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityLevel {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

impl QualityLevel {
    /// As the apps show it: `1280×720 at 60 fps, 6 Mbit/s`.
    pub fn words(&self) -> String {
        let mbit = self.bitrate_kbps as f32 / 1000.0;
        let rate = if self.bitrate_kbps.is_multiple_of(1000) { format!("{mbit:.0}") } else { format!("{mbit:.1}") };
        format!("{}×{} at {} fps, {rate} Mbit/s", self.width, self.height, self.fps)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioConfig {
    /// Always `opus` in protocol v1.
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u8,
}

/// JSON control messages (WebSocket text frames). Tagged by `"type"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Control {
    // ---- client -> server ----
    /// Must be the first message a client sends. `token` comes from
    /// `/api/login`, `/api/pair` or the web session (`/api/session/stream-token`).
    Auth {
        token: String,
    },
    /// Ask for a fresh keyframe (e.g. after a decoder error).
    RequestKeyframe,
    /// Client-side statistics (shown in the admin GUI).
    ClientStats {
        fps: f32,
        dropped: u32,
        buffer_ms: u32,
    },

    /// The largest picture that this viewer can play without a delay (D216), and
    /// how it decodes. Sent after `auth_ok`, and again when the decoder changes
    /// (hardware failed, software took over). It is a claim of the viewer: the
    /// server uses it only to select a stream, never for a permission. A viewer
    /// that sends nothing gets at most 1080p30 or 720p60. Ignored by older servers.
    DecoderInfo {
        /// A short name for the admin page, such as `vaapi` or `openh264`.
        #[serde(default)]
        decoder: String,
        hardware: bool,
        width: u32,
        height: u32,
        /// Frames a second at this size.
        fps: u32,
    },

    /// What runs on the device of this viewer, in words for a person (D259). Sent when the first
    /// picture shows, and again when one of the texts changes. Ignored by older servers.
    ClientInfo {
        /// The app and its version.
        #[serde(default)]
        app: String,
        /// The system, the model and the processor.
        #[serde(default)]
        system: String,
        /// What decodes now, and why it is not the video hardware.
        #[serde(default)]
        playing: String,
        /// The choice of the person, and what the video hardware can do.
        #[serde(default)]
        hardware: String,
        /// The person allowed the box to keep this and the stream reports for a time (D263). Without
        /// it, the box forgets them at the end of the connection, and also what it kept before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep: bool,
    },

    /// The stream of the last ten seconds as this viewer saw it (D262). Ignored by older servers.
    StreamReport(StreamReport),

    /// Remote keyboard/mouse (KVM, D44): ask to control the HDMI source through
    /// the server's USB keyboard/mouse. Admins only; one controller at a time,
    /// a new `kvm_take` takes over. Answered with `kvm_state`.
    KvmTake,
    /// Give control back (keys and buttons are released first).
    KvmRelease,
    /// Pointer position as a fraction of the video frame (0.0–1.0 from the
    /// top-left), pressed buttons (bit 0 left, 1 right, 2 middle,
    /// 3 back, 4 forward: the same bits as the DOM `buttons` property) and
    /// wheel steps (+ = up).
    KvmPointer {
        x: f32,
        y: f32,
        buttons: u8,
        #[serde(default)]
        wheel: i8,
    },
    /// A key by its DOM `KeyboardEvent.code` (layout-independent, e.g. `KeyA`,
    /// `Enter`, `ShiftLeft`).
    KvmKey {
        code: String,
        down: bool,
    },
    /// Release every key and button (window lost focus, etc.).
    KvmKeysUp,
    /// Move the pointer to a known corner again (relative mouse mode).
    KvmRehome,
    /// Direct mouse movement, like a real mouse (pointer lock in the browser,
    /// relative moves). `dx`/`dy` are pixels of the picture that this viewer
    /// gets (the last `config`). A viewer does not correct them for a smaller
    /// stream: only the server does that. Pressed buttons and wheel steps are
    /// as in `kvm_pointer`. The host's own
    /// pointer acceleration applies, so it feels like a plugged-in mouse.
    KvmMove {
        dx: i16,
        dy: i16,
        #[serde(default)]
        buttons: u8,
        #[serde(default)]
        wheel: i8,
    },
    /// Type this text on the source (D73): the server turns it into key
    /// presses in the layout the source is set to. Controller only; at most
    /// 4096 characters. Answered with `kvm_typed`.
    KvmText {
        text: String,
    },
    /// Play a saved macro by name (D73). Controller only. Answered with `kvm_typed`.
    KvmMacro {
        name: String,
    },

    /// Power control (D75): `wake` (Wake-on-LAN) or `press` (short press of
    /// the power button). Needs the `power.control` permission; the forced
    /// power-off and reset are only in the admin page. Ignored by older servers.
    Power {
        action: String,
    },

    /// Change what the box does for everyone watching, from a viewer (D125).
    /// `mouse_mode`: `absolute` or `relative`; only the connection that holds
    /// remote control may change it. `quality`: `auto`, or a level of the
    /// ladder (`0` = best); needs the `settings.manage` permission. Never
    /// accepted on the unencrypted link. Answered with `tune_result`.
    /// Ignored by older servers.
    Tune {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mouse_mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<String>,
    },

    // ---- server -> client ----
    /// What this connection may change with `tune`, and the current values
    /// (D125). Sent after sign-in and after every change. Ignored by older clients.
    TuneOptions {
        /// This account may choose the picture quality.
        quality: bool,
        /// This account may choose the mouse type while it holds control.
        mouse: bool,
        quality_auto: bool,
        /// The level in use (`0` = best).
        level: u8,
        /// The ladder: what each level sends.
        levels: Vec<QualityLevel>,
        /// `absolute` or `relative`.
        mouse_mode: String,
    },
    /// Answer to `tune`.
    TuneResult {
        ok: bool,
        message: String,
    },
    /// Answer to `power`.
    PowerResult {
        ok: bool,
        message: String,
    },
    /// Answer to `kvm_text` / `kvm_macro`: how much was queued for typing,
    /// which characters have no key in the source's layout (skipped), or why
    /// nothing was typed. Ignored by older clients.
    KvmTyped {
        typed: u32,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        skipped: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// KVM status for admin clients: whether remote control is available, who
    /// controls, and whether that is this connection. Ignored by older clients.
    KvmState {
        available: bool,
        /// Why not available / extra info (e.g. "USB cable not connected").
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        controller: Option<String>,
        you: bool,
        /// `absolute` or `relative`.
        mode: String,
        /// Names of the saved keyboard macros, for clients that run them with
        /// `kvm_macro` (G17). Absent from older servers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        macros: Vec<String>,
    },
    Hello {
        protocol: u8,
        server_name: String,
        server_version: String,
    },
    AuthOk {
        user: String,
        role: String,
        device_id: Option<i64>,
    },
    AuthError {
        reason: String,
    },
    /// Every private address (`ip:port`) where the box serves the apps now. Sent after
    /// `auth_ok` and when an address changes, over TLS only: the app finds the box there when
    /// its saved address no longer answers (D192). Older apps ignore it.
    Addresses {
        addresses: Vec<String>,
    },
    /// The box restarts in `seconds` after a system update (D197). Sent when the countdown
    /// starts, when it changes, and to an app that connects during it. No `seconds`: the
    /// restart was postponed or called off. Older apps ignore it.
    RestartNotice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reason: String,
        /// This user may send `postpone_restart`.
        #[serde(default)]
        can_postpone: bool,
    },
    /// App to box: not now (D197). The box checks the right again and answers everybody
    /// with a `restart_notice` without `seconds`.
    PostponeRestart,
    /// Stream parameters. Sent after auth and whenever they change.
    Config {
        video: Option<VideoConfig>,
        audio: Option<AudioConfig>,
    },
    Status {
        input: InputState,
        audio: AudioState,
        viewers: u32,
        level: u8,
        auto_quality: bool,
        /// Human-readable explanation when the input is not locked, e.g. a
        /// probable HDCP-protected source or an unsupported mode. Optional and
        /// ignored by older clients (added without a protocol bump).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
    },
    /// Server is closing the connection (revoked device, admin kick, shutdown).
    Kicked {
        reason: String,
    },

    // ---- both directions ----
    Ping {
        t: u64,
    },
    Pong {
        t: u64,
    },
}

impl Control {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("control serializes")
    }
    /// The `client_info` to send now, if it is not the one in `told` (D259). Without the consent of the
    /// person (`share`) only one empty message goes out for each connection: the person can have
    /// withdrawn the consent while there was none, and the box then deletes what it kept (D263).
    pub fn client_info(told: &mut Option<Self>, share: bool, now: impl FnOnce() -> Option<Self>) -> Option<Self> {
        let empty =
            Control::ClientInfo { app: String::new(), system: String::new(), playing: String::new(), hardware: String::new(), keep: false };
        let next = if share { now() } else { Some(empty) };
        if next.is_none() || next == *told {
            return None;
        }
        told.clone_from(&next);
        next
    }

    /// Parse a message. Numbers too large for a 32-bit float (`1e39`) would
    /// become infinity; such messages are refused (found by the random-input test).
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        let c: Self = serde_json::from_str(s)?;
        let finite = match &c {
            Control::KvmPointer { x, y, .. } => x.is_finite() && y.is_finite(),
            Control::ClientStats { fps, .. } => fps.is_finite(),
            Control::StreamReport(r) => r.seconds.is_finite() && r.decode_ms.is_finite(),
            _ => true,
        };
        if !finite {
            return Err(serde::de::Error::custom("number out of range"));
        }
        Ok(c)
    }
}

/// A box's address as `host:port`, the way every client reads what a person
/// types or pastes: no `https://` or `wss://`, no trailing `/`, port 443 when
/// none is given, and an IPv6 address in brackets (`[fe80::1]:443`).
pub fn normalize_address(a: &str) -> String {
    let a = a.trim().trim_start_matches("https://").trim_start_matches("wss://").trim_end_matches('/');
    // A bare IPv6 literal (several ':' and no brackets) can't carry a port: bracket it.
    if !a.starts_with('[') && a.parse::<std::net::Ipv6Addr>().is_ok() {
        return format!("[{a}]:443");
    }
    let has_port = if a.starts_with('[') { a.contains("]:") } else { a.matches(':').count() == 1 };
    if has_port { a.to_string() } else { format!("{a}:443") }
}

/// Build a WebCodecs `avc1.PPCCLL` codec string from an SPS NAL (without start code).
pub fn avc_codec_string(sps: &[u8]) -> Option<String> {
    // sps[0] = NAL header, [1] = profile_idc, [2] = constraint flags, [3] = level_idc
    if sps.len() < 4 {
        return None;
    }
    Some(format!("avc1.{:02x}{:02x}{:02x}", sps[1], sps[2], sps[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let h = FrameHeader {
            kind: MediaKind::Video,
            flags: flags::KEYFRAME | flags::HAS_CONFIG,
            generation: 513,
            pts_us: 0x0102_0304_0506_0708,
        };
        let msg = h.encode(b"payload");
        assert_eq!(msg.len(), HEADER_LEN + 7);
        let (h2, p) = FrameHeader::decode(&msg).unwrap();
        assert_eq!(h, h2);
        assert_eq!(p, b"payload");
        assert!(h2.is_keyframe());
    }

    #[test]
    fn header_errors() {
        assert_eq!(FrameHeader::decode(b"XV"), Err(FrameError::TooShort));
        let mut m = FrameHeader { kind: MediaKind::Audio, flags: 0, generation: 0, pts_us: 0 }.encode(&[]);
        m[0] = b'Z';
        assert_eq!(FrameHeader::decode(&m), Err(FrameError::BadMagic));
        m[0] = b'X';
        m[3] = 9;
        assert_eq!(FrameHeader::decode(&m), Err(FrameError::Kind(9)));
        m[3] = 1;
        m[2] = 99;
        assert_eq!(FrameHeader::decode(&m), Err(FrameError::Version(99)));
    }

    #[test]
    fn control_json_shape() {
        let c = Control::Auth { token: "abc".into() };
        assert_eq!(c.to_json(), r#"{"type":"auth","token":"abc"}"#);
        let s = Control::Status {
            input: InputState::Lost,
            audio: AudioState::Unavailable,
            viewers: 2,
            level: 1,
            auto_quality: true,
            hint: None,
        };
        assert!(!serde_json::to_string(&s).unwrap().contains("hint"), "absent hint is not serialised");
        let old = r#"{"type":"status","input":"lost","audio":"active","viewers":1,"level":0,"auto_quality":true}"#;
        assert!(
            matches!(serde_json::from_str::<Control>(old), Ok(Control::Status { hint: None, .. })),
            "older servers' status still parses"
        );
        assert_eq!(Control::from_json(&s.to_json()).unwrap(), s);
    }

    #[test]
    fn device_details_need_the_consent_of_the_person() {
        let info = |playing: &str| Control::ClientInfo {
            app: "a".into(),
            system: "s".into(),
            playing: playing.into(),
            hardware: "h".into(),
            keep: true,
        };
        const NOTHING: &str = r#"{"type":"client_info","app":"","system":"","playing":"","hardware":""}"#;
        let mut told = None;
        // The box can have reports from before the withdrawal: each connection tells it (D263).
        let first = Control::client_info(&mut told, false, || panic!("not even collected")).unwrap();
        assert_eq!(first.to_json(), NOTHING, "no data, only the withdrawal");
        assert_eq!(Control::client_info(&mut told, false, || panic!("not even collected")), None, "once");
        let mut told = None;
        assert_eq!(Control::client_info(&mut told, true, || None), None, "no picture yet");
        assert_eq!(Control::client_info(&mut told, true, || Some(info("x"))), Some(info("x")));
        assert_eq!(Control::client_info(&mut told, true, || Some(info("x"))), None, "once");
        assert_eq!(Control::client_info(&mut told, true, || Some(info("y"))), Some(info("y")), "after a change");
        let forget = Control::client_info(&mut told, false, || None).unwrap();
        assert_eq!(forget.to_json(), NOTHING);
        assert_eq!(Control::client_info(&mut told, false, || None), None, "once");
        assert_eq!(Control::client_info(&mut told, true, || Some(info("y"))), Some(info("y")), "allowed again");
    }

    #[test]
    fn client_info_message() {
        let c =
            Control::ClientInfo { app: "TapKVM 1".into(), system: "Linux".into(), playing: "a".into(), hardware: "b".into(), keep: false };
        assert_eq!(
            c.to_json(),
            r#"{"type":"client_info","app":"TapKVM 1","system":"Linux","playing":"a","hardware":"b"}"#,
            "as 1.7.1 sends it"
        );
        assert_eq!(Control::from_json(&c.to_json()).unwrap(), c);
        let kept = r#"{"type":"client_info","app":"a","keep":true}"#;
        assert!(matches!(Control::from_json(kept).unwrap(), Control::ClientInfo { keep: true, .. }));
        assert!(Control::from_json(r#"{"type":"client_info"}"#).is_ok(), "an app can leave out what it does not know");
    }

    #[test]
    fn decoder_info_message() {
        let c = Control::DecoderInfo { decoder: "vaapi".into(), hardware: true, width: 3840, height: 2160, fps: 30 };
        assert_eq!(c.to_json(), r#"{"type":"decoder_info","decoder":"vaapi","hardware":true,"width":3840,"height":2160,"fps":30}"#);
        assert_eq!(Control::from_json(&c.to_json()).unwrap(), c);
        assert!(Control::from_json(r#"{"type":"decoder_info","hardware":true}"#).is_err(), "a size is necessary");
        assert!(Control::from_json(r#"{"type":"decoder_info","decoder":"x","hardware":true,"width":-1,"height":1,"fps":1}"#).is_err());
    }

    #[test]
    fn tune_messages() {
        let t = Control::Tune { mouse_mode: Some("relative".into()), quality: None };
        assert_eq!(t.to_json(), r#"{"type":"tune","mouse_mode":"relative"}"#);
        assert_eq!(
            Control::from_json(r#"{"type":"tune","quality":"auto"}"#).unwrap(),
            Control::Tune { mouse_mode: None, quality: Some("auto".into()) }
        );
        assert_eq!(Control::from_json(r#"{"type":"tune"}"#).unwrap(), Control::Tune { mouse_mode: None, quality: None });
        let o = Control::TuneOptions {
            quality: true,
            mouse: false,
            quality_auto: true,
            level: 1,
            levels: vec![QualityLevel { width: 1280, height: 720, fps: 60, bitrate_kbps: 6000 }],
            mouse_mode: "absolute".into(),
        };
        assert_eq!(Control::from_json(&o.to_json()).unwrap(), o);
        // A client or server that doesn't know these fails to parse them and skips them.
        assert!(Control::from_json(r#"{"type":"from_the_future"}"#).is_err());
    }

    #[test]
    fn codec_string() {
        assert_eq!(avc_codec_string(&[0x67, 0x64, 0x00, 0x28]).unwrap(), "avc1.640028");
        assert!(avc_codec_string(&[0x67]).is_none());
    }
}

/// Deterministic random-input tests (a fuzz test without the fuzzer) on stable Rust: thousands of
/// random and mutated-valid inputs, asserting no panic plus round-trip invariants.
/// Coverage-guided fuzzing of the same entry points lives in `fuzz/` (docs/TESTING.md).
#[cfg(test)]
mod robustness_tests {
    use super::*;

    /// xorshift64*: tiny, deterministic, no dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn bytes(&mut self, max: usize) -> Vec<u8> {
            let n = self.below(max + 1);
            (0..n).map(|_| self.next() as u8).collect()
        }
    }

    #[test]
    fn frame_header_decode_never_panics_and_roundtrips() {
        let mut rng = Rng(0x5856_5221_0000_0001);
        for i in 0..20_000 {
            let mut buf = rng.bytes(40);
            // Half the inputs start from a valid header so the deeper checks are reached.
            if i % 2 == 0 && buf.len() >= HEADER_LEN {
                buf[0..2].copy_from_slice(&MAGIC);
                buf[2] = PROTOCOL_VERSION;
                if i % 4 == 0 {
                    buf[3] = 1 + (buf[3] & 1);
                }
            }
            match FrameHeader::decode(&buf) {
                Ok((h, payload)) => {
                    assert_eq!(payload.len(), buf.len() - HEADER_LEN);
                    let again = h.encode(payload);
                    // Byte 5 is reserved and written as 0; everything else round-trips.
                    assert_eq!(again[..5], buf[..5]);
                    assert_eq!(again[6..], buf[6..]);
                    assert_eq!(FrameHeader::decode(&again).unwrap().0, h);
                }
                Err(FrameError::TooShort) => assert!(buf.len() < HEADER_LEN),
                Err(FrameError::BadMagic) => assert_ne!(buf[0..2], MAGIC),
                Err(FrameError::Version(v)) => assert_ne!(v, PROTOCOL_VERSION),
                Err(FrameError::Kind(k)) => assert!(MediaKind::from_u8(k).is_none()),
            }
        }
    }

    fn sample_controls(rng: &mut Rng) -> Vec<Control> {
        let s = |rng: &mut Rng| -> String {
            // Mix of ASCII, escapes and multi-byte UTF-8.
            const POOL: &[&str] = &["a", "Z", "0", " ", "\"", "\\", "/", "\n", "\u{0}", "é", "€", "😀", "{", "}"];
            (0..rng.below(12)).map(|_| POOL[rng.below(POOL.len())]).collect()
        };
        let f = |rng: &mut Rng| (rng.next() % 100_000) as f32 / 7.0;
        vec![
            Control::Auth { token: s(rng) },
            Control::RequestKeyframe,
            Control::ClientStats { fps: f(rng), dropped: rng.next() as u32, buffer_ms: rng.next() as u32 },
            Control::DecoderInfo {
                decoder: s(rng),
                hardware: rng.below(2) == 0,
                width: rng.next() as u32,
                height: rng.next() as u32,
                fps: rng.next() as u32,
            },
            Control::StreamReport(StreamReport {
                seconds: f(rng),
                kbps: rng.next() as u32,
                received: rng.next() as u32,
                shown: rng.next() as u32,
                longest_gap_ms: rng.next() as u32,
                ..Default::default()
            }),
            Control::Hello { protocol: rng.next() as u8, server_name: s(rng), server_version: s(rng) },
            Control::AuthOk { user: s(rng), role: s(rng), device_id: (rng.below(2) == 0).then(|| rng.next() as i64) },
            Control::AuthError { reason: s(rng) },
            Control::Addresses { addresses: vec![s(rng), "192.0.2.7:443".into()] },
            Control::RestartNotice {
                seconds: (rng.below(2) == 0).then(|| rng.next() as u32),
                reason: s(rng),
                can_postpone: rng.below(2) == 0,
            },
            Control::PostponeRestart,
            Control::Config {
                video: Some(VideoConfig {
                    codec: s(rng),
                    width: rng.next() as u32,
                    height: rng.next() as u32,
                    fps: rng.next() as u32,
                    bitrate_kbps: rng.next() as u32,
                    level: rng.next() as u8,
                }),
                audio: Some(AudioConfig { codec: s(rng), sample_rate: rng.next() as u32, channels: rng.next() as u8 }),
            },
            Control::Config { video: None, audio: None },
            Control::Status {
                input: [InputState::Locked, InputState::Unstable, InputState::Lost, InputState::Starting][rng.below(4)],
                audio: [AudioState::Active, AudioState::Paused, AudioState::Unavailable, AudioState::Disabled][rng.below(4)],
                viewers: rng.next() as u32,
                level: rng.next() as u8,
                auto_quality: rng.below(2) == 0,
                hint: (rng.below(2) == 0).then(|| s(rng)),
            },
            Control::Kicked { reason: s(rng) },
            Control::Ping { t: rng.next() },
            Control::Pong { t: rng.next() },
            Control::KvmTake,
            Control::KvmRelease,
            Control::KvmKeysUp,
            Control::KvmRehome,
            Control::KvmMove { dx: -300, dy: 45, buttons: 1, wheel: 0 },
            Control::KvmPointer { x: (rng.next() % 1001) as f32 / 1000.0, y: 0.25, buttons: rng.next() as u8 & 7, wheel: -1 },
            Control::KvmKey { code: "KeyA".into(), down: rng.next().is_multiple_of(2) },
            Control::KvmText { text: "pa$$ wörd\n".into() },
            Control::KvmMacro { name: "Open menu".into() },
            Control::Power { action: "wake".into() },
            Control::PowerResult { ok: false, message: "the power button is not wired up".into() },
            Control::KvmTyped { typed: 9, skipped: "ö".into(), error: None },
            Control::KvmTyped { typed: 0, skipped: String::new(), error: Some("take control first".into()) },
            Control::KvmState {
                available: true,
                note: None,
                controller: Some("admin".into()),
                you: true,
                mode: "absolute".into(),
                macros: vec!["Open menu".into()],
            },
            Control::KvmState {
                available: false,
                note: Some("USB not connected".into()),
                controller: None,
                you: false,
                mode: "relative".into(),
                macros: vec![],
            },
        ]
    }

    #[test]
    fn control_json_roundtrips_and_mutations_never_panic() {
        let mut rng = Rng(0x0dd_c0ffee);
        for _ in 0..150 {
            for c in sample_controls(&mut rng) {
                let json = c.to_json();
                assert_eq!(Control::from_json(&json).unwrap(), c, "{json}");
                // Mutate the valid JSON: byte flips, truncation, splices, duplicated spans.
                let b = json.into_bytes();
                for _ in 0..8 {
                    let mut m = b.clone();
                    match rng.below(4) {
                        0 if !m.is_empty() => {
                            let i = rng.below(m.len());
                            m[i] = rng.next() as u8;
                        }
                        1 => m.truncate(rng.below(m.len() + 1)),
                        2 => {
                            let i = rng.below(m.len() + 1);
                            let ins = rng.bytes(6);
                            m.splice(i..i, ins);
                        }
                        _ if m.len() > 2 => {
                            let a = rng.below(m.len());
                            let e = (a + rng.below(16)).min(m.len());
                            let span = m[a..e].to_vec();
                            m.splice(a..a, span);
                        }
                        _ => {}
                    }
                    if let Ok(text) = std::str::from_utf8(&m)
                        && let Ok(parsed) = Control::from_json(text)
                    {
                        // Whatever parses must serialise and parse back to itself
                        // (non-finite floats cannot appear: JSON has no NaN/inf).
                        assert_eq!(Control::from_json(&parsed.to_json()).unwrap(), parsed);
                    }
                }
            }
        }
        // Plain random text.
        for _ in 0..5_000 {
            let raw = rng.bytes(64);
            let _ = Control::from_json(&String::from_utf8_lossy(&raw));
        }
        // Hostile shapes.
        let deep = "[".repeat(10_000);
        assert!(Control::from_json(&deep).is_err(), "deep nesting is rejected, not a stack overflow");
        for s in [r#"{"type":"ping","t":-1}"#, r#"{"type":"ping","t":1e400}"#, r#"{"type":"nope"}"#, r#"{"t":1}"#, "null", ""] {
            assert!(Control::from_json(s).is_err(), "{s}");
        }
    }

    #[test]
    fn codec_string_never_panics() {
        let mut rng = Rng(7);
        for _ in 0..5_000 {
            let sps = rng.bytes(8);
            let r = avc_codec_string(&sps);
            assert_eq!(r.is_some(), sps.len() >= 4);
            if let Some(s) = r {
                assert_eq!(s.len(), 11);
            }
        }
    }
}
