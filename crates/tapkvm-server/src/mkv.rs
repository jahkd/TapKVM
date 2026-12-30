//! The Matroska writer of the recordings (G13). The apps use it too: `tapkvm_proto::mkv`.

pub use tapkvm_proto::mkv::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn au(key: bool) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, 0x09, 0xf0];
        if key {
            v.extend([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84]);
        } else {
            v.extend([0, 0, 1, 0x41, 0x9a, 0x01]);
        }
        v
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
        let mut w = MkvWriter::new(std::fs::File::create(&p).unwrap(), "test", &v, Some(2)).unwrap();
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
        // The picture ends at 297 ms, the sound at 200 ms: four packets of silence (D230).
        audio_bytes += 4 * 3;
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
