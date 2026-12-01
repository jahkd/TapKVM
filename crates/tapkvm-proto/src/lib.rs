//! # tapkvm-proto — the TapKVM wire protocol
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

pub mod api;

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
///  6     2    generation (u16 BE) — increments on every pipeline restart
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
    /// Short gap (< 3 s) — clients hold the last frame and show "buffering".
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
    /// No audio hardware/clock (e.g. I2S wires not connected) — show "No audio".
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
    /// `/api/login`, `/api/pair` or the web session (`/api/session/token`).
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

    // ---- server -> client ----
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
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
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
    fn codec_string() {
        assert_eq!(avc_codec_string(&[0x67, 0x64, 0x00, 0x28]).unwrap(), "avc1.640028");
        assert!(avc_codec_string(&[0x67]).is_none());
    }
}
