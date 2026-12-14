//! Minimal streaming Matroska writer for server-side recordings (G13).
//!
//! No re-encoding: H.264 access units (Annex-B → length-prefixed, with an
//! `avcC` built from SPS/PPS) and Opus packets are copied as they arrive, so a
//! recording costs almost no CPU on a Pi Zero W. Timestamps come from the
//! frame headers (server clock shared by audio and video), so A/V stay in
//! sync and input gaps are preserved.
//!
//! Layout: EBML header · Segment (unknown size, so it can be written live and
//! survives a power cut up to the last cluster) · Info · Tracks · Clusters.
//! A cluster starts at every video keyframe (and at least every 30 s); each
//! cluster is buffered in RAM and written with its exact size.

use std::io::Write;

/// Track numbers.
pub const VIDEO: u64 = 1;
pub const AUDIO: u64 = 2;

fn vint_size(n: u64) -> Vec<u8> {
    // Smallest EBML variable-size integer that can hold n (all-ones is reserved).
    for len in 1..=8u32 {
        let max = (1u64 << (7 * len)) - 2;
        if n <= max {
            let mut v = Vec::with_capacity(len as usize);
            let marked = n | (1u64 << (7 * len));
            for i in (0..len).rev() {
                v.push((marked >> (8 * i)) as u8);
            }
            return v;
        }
    }
    panic!("EBML size too large");
}

fn id_bytes(id: u32) -> Vec<u8> {
    let b = id.to_be_bytes();
    let skip = b.iter().position(|&x| x != 0).unwrap_or(3);
    b[skip..].to_vec()
}

/// An EBML element with binary payload.
pub fn el(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = id_bytes(id);
    v.extend(vint_size(payload.len() as u64));
    v.extend_from_slice(payload);
    v
}

fn el_uint(id: u32, n: u64) -> Vec<u8> {
    let b = n.to_be_bytes();
    let skip = b.iter().position(|&x| x != 0).unwrap_or(7);
    el(id, &b[skip..])
}

fn el_str(id: u32, s: &str) -> Vec<u8> {
    el(id, s.as_bytes())
}

fn el_f64(id: u32, f: f64) -> Vec<u8> {
    el(id, &f.to_be_bytes())
}

/// Split Annex-B into NAL units (start codes removed).
pub fn nals(annexb: &[u8]) -> Vec<&[u8]> {
    let mut out = vec![];
    let mut i = 0;
    let mut start: Option<usize> = None;
    while i + 2 < annexb.len() {
        if annexb[i] == 0 && annexb[i + 1] == 0 && annexb[i + 2] == 1 {
            if let Some(s) = start {
                let mut end = i;
                while end > s && annexb[end - 1] == 0 {
                    end -= 1; // trailing zero of a 4-byte start code
                }
                if end > s {
                    out.push(&annexb[s..end]);
                }
            }
            i += 3;
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start
        && s < annexb.len()
    {
        out.push(&annexb[s..]);
    }
    out
}

/// `avcC` (AVCDecoderConfigurationRecord) from one SPS and one PPS.
pub fn avcc(sps: &[u8], pps: &[u8]) -> Option<Vec<u8>> {
    if sps.len() < 4 || pps.is_empty() || sps.len() > 0xffff || pps.len() > 0xffff {
        return None;
    }
    let mut v = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    v.extend((sps.len() as u16).to_be_bytes());
    v.extend_from_slice(sps);
    v.push(1);
    v.extend((pps.len() as u16).to_be_bytes());
    v.extend_from_slice(pps);
    Some(v)
}

/// SPS and PPS from an access unit, if it carries them.
pub fn parameter_sets(annexb: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut sps = None;
    let mut pps = None;
    for n in nals(annexb) {
        match n.first().map(|b| b & 0x1f) {
            Some(7) if sps.is_none() => sps = Some(n.to_vec()),
            Some(8) if pps.is_none() => pps = Some(n.to_vec()),
            _ => {}
        }
    }
    Some((sps?, pps?))
}

/// Annex-B access unit → 4-byte length-prefixed NALs (AUD dropped).
pub fn to_length_prefixed(annexb: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(annexb.len() + 16);
    for n in nals(annexb) {
        if n.first().map(|b| b & 0x1f) == Some(9) {
            continue;
        }
        v.extend((n.len() as u32).to_be_bytes());
        v.extend_from_slice(n);
    }
    v
}

/// Opus identification header used as the track's CodecPrivate.
pub fn opus_head(channels: u8) -> Vec<u8> {
    let mut v = b"OpusHead".to_vec();
    v.push(1);
    v.push(channels);
    v.extend(312u16.to_le_bytes()); // pre-skip (libopus encoder default)
    v.extend(48_000u32.to_le_bytes());
    v.extend(0i16.to_le_bytes());
    v.push(0); // mapping family 0 (mono/stereo)
    v
}

/// Duration of an Opus packet in microseconds, from its TOC byte (RFC 6716 §3.1).
pub fn opus_duration_us(pkt: &[u8]) -> u64 {
    let Some(&toc) = pkt.first() else { return 0 };
    let config = toc >> 3;
    let frame_us: u64 = match config {
        0..=11 => [10_000, 20_000, 40_000, 60_000][(config % 4) as usize],
        12..=15 => [10_000, 20_000][(config % 2) as usize],
        _ => [2_500, 5_000, 10_000, 20_000][(config % 4) as usize],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => pkt.get(1).map(|b| (b & 0x3f) as u64).unwrap_or(0),
    };
    frame_us * frames
}

pub struct VideoTrack {
    pub width: u32,
    pub height: u32,
    pub avcc: Vec<u8>,
}

pub struct MkvWriter<W: Write> {
    out: W,
    cluster: Vec<u8>,
    cluster_ts: Option<u64>,
    /// Bytes written so far (for size limits).
    pub written: u64,
    has_audio: bool,
    /// File offset of the Duration value (patched by [`MkvWriter::finish_seekable`]).
    duration_at: u64,
    last_ts: u64,
}

const CLUSTER_MAX_MS: u64 = 30_000;

impl<W: Write> MkvWriter<W> {
    /// Write the headers. `audio_channels` = None for a video-only file.
    pub fn new(mut out: W, video: &VideoTrack, audio_channels: Option<u8>) -> std::io::Result<Self> {
        let mut head = el(
            0x1A45DFA3,
            &[
                el_uint(0x4286, 1),
                el_uint(0x42F7, 1),
                el_uint(0x42F2, 4),
                el_uint(0x42F3, 8),
                el_str(0x4282, "matroska"),
                el_uint(0x4287, 4),
                el_uint(0x4285, 2),
            ]
            .concat(),
        );
        // Segment with "unknown" size (all ones, 8 bytes).
        head.extend(id_bytes(0x18538067));
        head.extend([0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        // Info; Duration (float, ms) is a placeholder patched when the file is closed.
        let info_body = [
            el_uint(0x2AD7B1, 1_000_000),
            el_f64(0x4489, 0.0),
            el_str(0x4D80, "tapkvm"),
            el_str(0x5741, concat!("tapkvm-server ", env!("CARGO_PKG_VERSION"))),
        ]
        .concat();
        let info = el(0x1549A966, &info_body);
        let dur_in_body = el_uint(0x2AD7B1, 1_000_000).len() + 3; // after TimestampScale, past ID (2) + size (1)
        let duration_at = (head.len() + (info.len() - info_body.len()) + dur_in_body) as u64;
        head.extend(info);
        let mut tracks = el(
            0xAE,
            &[
                el_uint(0xD7, VIDEO),
                el_uint(0x73C5, VIDEO),
                el_uint(0x83, 1),
                el_uint(0x9C, 0), // FlagLacing off
                el_str(0x86, "V_MPEG4/ISO/AVC"),
                el(0x63A2, &video.avcc),
                el(0xE0, &[el_uint(0xB0, video.width as u64), el_uint(0xBA, video.height as u64)].concat()),
            ]
            .concat(),
        );
        if let Some(ch) = audio_channels {
            tracks.extend(el(
                0xAE,
                &[
                    el_uint(0xD7, AUDIO),
                    el_uint(0x73C5, AUDIO),
                    el_uint(0x83, 2),
                    el_uint(0x9C, 0),
                    el_str(0x86, "A_OPUS"),
                    el(0x63A2, &opus_head(ch)),
                    el_uint(0x56AA, 6_500_000),  // CodecDelay: 312 samples @ 48 kHz in ns
                    el_uint(0x56BB, 80_000_000), // SeekPreRoll 80 ms
                    el(0xE1, &[el_f64(0xB5, 48_000.0), el_uint(0x9F, ch as u64)].concat()),
                ]
                .concat(),
            ));
        }
        head.extend(el(0x1654AE6B, &tracks));
        out.write_all(&head)?;
        out.flush()?;
        Ok(Self {
            out,
            cluster: vec![],
            cluster_ts: None,
            written: head.len() as u64,
            has_audio: audio_channels.is_some(),
            duration_at,
            last_ts: 0,
        })
    }

    fn flush_cluster(&mut self) -> std::io::Result<()> {
        if let Some(ts) = self.cluster_ts.take() {
            let mut body = el_uint(0xE7, ts);
            body.append(&mut self.cluster);
            let c = el(0x1F43B675, &body);
            self.out.write_all(&c)?;
            self.out.flush()?;
            self.written += c.len() as u64;
        }
        Ok(())
    }

    /// Add one frame. `ts_ms` = milliseconds since the start of the recording.
    pub fn frame(&mut self, track: u64, ts_ms: u64, keyframe: bool, data: &[u8]) -> std::io::Result<()> {
        if track == AUDIO && !self.has_audio {
            return Ok(());
        }
        let need_new = match self.cluster_ts {
            None => true,
            Some(c) => (track == VIDEO && keyframe) || ts_ms < c || ts_ms - c >= CLUSTER_MAX_MS,
        };
        if need_new {
            self.flush_cluster()?;
            self.cluster_ts = Some(ts_ms);
        }
        self.last_ts = self.last_ts.max(ts_ms);
        let rel = (ts_ms - self.cluster_ts.unwrap_or(ts_ms)) as i16;
        let mut b = vec![0x80 | track as u8];
        b.extend(rel.to_be_bytes());
        b.push(if keyframe || track == AUDIO { 0x80 } else { 0 });
        b.extend_from_slice(data);
        self.cluster.extend(el(0xA3, &b));
        Ok(())
    }

    /// Write the last cluster and return the output (non-seekable outputs).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn finish(mut self) -> std::io::Result<W> {
        self.flush_cluster()?;
        Ok(self.out)
    }
}

impl<W: Write + std::io::Seek> MkvWriter<W> {
    /// Like [`finish`](Self::finish), and also fill in the file's duration.
    pub fn finish_seekable(mut self) -> std::io::Result<W> {
        use std::io::SeekFrom;
        self.flush_cluster()?;
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(self.duration_at))?;
        self.out.write_all(&(self.last_ts as f64 + 20.0).to_be_bytes())?;
        self.out.seek(SeekFrom::Start(end))?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vints_and_ids() {
        assert_eq!(vint_size(0), vec![0x80]);
        assert_eq!(vint_size(126), vec![0xfe]);
        assert_eq!(vint_size(127), vec![0x40, 0x7f], "127 = all ones in 1 byte is reserved");
        assert_eq!(vint_size(300), vec![0x41, 0x2c]);
        assert_eq!(id_bytes(0x1A45DFA3), vec![0x1a, 0x45, 0xdf, 0xa3]);
        assert_eq!(id_bytes(0xA3), vec![0xa3]);
        assert_eq!(el_uint(0xD7, 1), vec![0xd7, 0x81, 0x01]);
        assert_eq!(el_uint(0xD7, 0), vec![0xd7, 0x81, 0x00]);
    }

    fn au(key: bool) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, 0x09, 0xf0];
        if key {
            v.extend([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84]);
        } else {
            v.extend([0, 0, 1, 0x41, 0x9a, 0x01]);
        }
        v
    }

    #[test]
    fn annexb_conversion() {
        let k = au(true);
        let n = nals(&k);
        assert_eq!(n.iter().map(|x| x[0] & 0x1f).collect::<Vec<_>>(), vec![9, 7, 8, 5]);
        let (sps, pps) = parameter_sets(&k).unwrap();
        assert_eq!(sps, vec![0x67, 0x64, 0x00, 0x28, 0xac]);
        let c = avcc(&sps, &pps).unwrap();
        assert_eq!(&c[..6], &[1, 0x64, 0x00, 0x28, 0xff, 0xe1]);
        let lp = to_length_prefixed(&k);
        assert_eq!(&lp[..4], &[0, 0, 0, 5], "AUD dropped, SPS first");
        assert_eq!(lp.len(), (4 + 5) + (4 + 4) + (4 + 3));
        assert!(parameter_sets(&au(false)).is_none());
        assert_eq!(opus_head(2).len(), 19);
        assert_eq!(opus_duration_us(&[0xfc]), 20_000, "CELT FB 20 ms, 1 frame");
        assert_eq!(opus_duration_us(&[0xfd]), 40_000, "2 frames");
        assert_eq!(opus_duration_us(&[0xff, 0x03]), 60_000, "code 3: 3 frames");
        assert_eq!(opus_duration_us(&[0x08]), 20_000, "SILK NB 20 ms");
        assert_eq!(opus_duration_us(&[]), 0);
    }

    #[test]
    fn file_structure() {
        let (sps, pps) = parameter_sets(&au(true)).unwrap();
        let v = VideoTrack { width: 1280, height: 720, avcc: avcc(&sps, &pps).unwrap() };
        let mut w = MkvWriter::new(std::io::Cursor::new(Vec::new()), &v, Some(2)).unwrap();
        w.frame(VIDEO, 0, true, &to_length_prefixed(&au(true))).unwrap();
        w.frame(AUDIO, 5, false, &[0xfc, 1, 2]).unwrap();
        w.frame(VIDEO, 33, false, &to_length_prefixed(&au(false))).unwrap();
        w.frame(VIDEO, 1000, true, &to_length_prefixed(&au(true))).unwrap();
        let out = w.finish_seekable().unwrap().into_inner();
        assert_eq!(&out[..4], &[0x1a, 0x45, 0xdf, 0xa3]);
        // Duration patched: 1000 ms + 20.
        let d = out.windows(3).position(|w| w == [0x44, 0x89, 0x88]).unwrap() + 3;
        assert_eq!(f64::from_be_bytes(out[d..d + 8].try_into().unwrap()), 1020.0);
        let find = |pat: &[u8]| out.windows(pat.len()).filter(|w| *w == pat).count();
        assert_eq!(find(&[0x1f, 0x43, 0xb6, 0x75]), 2, "a cluster per keyframe");
        assert_eq!(find(b"V_MPEG4/ISO/AVC"), 1);
        assert_eq!(find(b"A_OPUS"), 1);
        assert_eq!(find(b"OpusHead"), 1);
        // Video-only files ignore audio frames.
        let mut w = MkvWriter::new(Vec::new(), &v, None).unwrap();
        w.frame(AUDIO, 0, false, &[1]).unwrap();
        let out = w.finish().unwrap();
        assert_eq!(out.windows(4).filter(|w| *w == [0x1f, 0x43, 0xb6, 0x75]).count(), 0);
    }

    /// A real player stack accepts the file: GStreamer's Matroska reader (on
    /// every box: the installer installs GStreamer) finds both tracks with their
    /// formats and plays every byte of them to the end. Each track goes through
    /// a caps filter (a different format or size fails the pipeline) into a
    /// file whose size is checked; `gst-launch -v`'s caps printout is not used,
    /// because under load it can end before the audio branch's lines.
    #[test]
    fn gstreamer_accepts_headers() {
        let gst = crate::testtmp::need_tool("gst-launch-1.0");
        let (sps, pps) = parameter_sets(&au(true)).unwrap();
        let v = VideoTrack { width: 1280, height: 720, avcc: avcc(&sps, &pps).unwrap() };
        let p = crate::testtmp::dir("mkv.mkv");
        let (video_out, audio_out) = (p.with_extension("video"), p.with_extension("audio"));
        let mut w = MkvWriter::new(std::fs::File::create(&p).unwrap(), &v, Some(2)).unwrap();
        let (mut video_bytes, mut audio_bytes) = (0, 0);
        for i in 0..10 {
            let frame = to_length_prefixed(&au(i == 0));
            video_bytes += frame.len() as u64;
            w.frame(VIDEO, i * 33, i == 0, &frame).unwrap();
            let opus = [0xfc, 0xff, 0xfe];
            audio_bytes += opus.len() as u64;
            w.frame(AUDIO, i * 20, false, &opus).unwrap();
        }
        w.finish_seekable().unwrap();
        // A format that doesn't match stalls the pipeline instead of ending it:
        // a time limit turns that into a failure.
        let log = p.with_extension("log");
        let out = std::fs::File::create(&log).unwrap();
        let mut child = std::process::Command::new(gst)
            .arg("filesrc")
            .arg(format!("location={}", p.display()))
            .args(["!", "matroskademux", "name=d"])
            .args(["d.video_0", "!", "queue", "!", "video/x-h264,width=1280,height=720", "!", "filesink"])
            .arg(format!("location={}", video_out.display()))
            .args(["d.audio_0", "!", "queue", "!", "audio/x-opus", "!", "filesink"])
            .arg(format!("location={}", audio_out.display()))
            .stderr(out.try_clone().unwrap())
            .stdout(out)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let status = loop {
            if let Some(st) = child.try_wait().unwrap() {
                break Some(st);
            }
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let all = std::fs::read_to_string(&log).unwrap_or_default();
        let status = status.unwrap_or_else(|| panic!("gst-launch did not finish in 60 s (a track's format doesn't match): {all}"));
        assert!(status.success() && all.contains("EOS"), "gst-launch: {all}");
        let size = |f: &std::path::Path| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        assert_eq!(size(&video_out), video_bytes, "every video frame, as H.264 1280x720: {all}");
        assert_eq!(size(&audio_out), audio_bytes, "every audio frame, as Opus: {all}");
        for f in [&p, &video_out, &audio_out, &log] {
            let _ = std::fs::remove_file(f);
        }
    }
}
