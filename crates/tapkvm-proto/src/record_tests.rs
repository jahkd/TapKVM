use super::*;
use crate::samples::COLOURS;

/// A keyframe of 640×480 and one of 1280×720, from real encoders.
fn small() -> &'static [u8] {
    COLOURS[4].data
}
fn large() -> &'static [u8] {
    COLOURS[3].data
}
/// A packet of the box: longer than the silence of the writer (3 bytes).
const OPUS: [u8; 4] = [0xfc, 1, 2, 3];

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tapkvm-record-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn start(d: &Path, sound: bool) -> Recorder {
    Recorder::start(d, "tapkvm-rec", "test 1.0", sound).unwrap()
}

/// The blocks of a file of this writer: track, time in ms, keyframe, and the size of the data.
fn blocks(file: &Path) -> Vec<(u8, i64, bool, usize)> {
    let b = std::fs::read(file).unwrap();
    let size = |at: usize| {
        let len = b[at].leading_zeros() as usize + 1;
        let n = b[at + 1..at + len].iter().fold(u64::from(b[at]) & ((1 << (8 - len)) - 1), |n, x| n << 8 | u64::from(*x));
        (n as usize, at + len)
    };
    let mut at = b.windows(4).position(|w| w == [0x1f, 0x43, 0xb6, 0x75]).expect("a cluster");
    let (mut all, mut cluster) = (vec![], 0);
    while at < b.len() {
        let id = if b[at] == 0x1f { 4 } else { 1 };
        let (n, body) = size(at + id);
        match b[at] {
            0x1f => {
                at = body; // go into the cluster
                continue;
            }
            0xe7 => cluster = b[body..body + n].iter().fold(0, |n, x| n << 8 | i64::from(*x)),
            0xa3 => {
                let rel = i64::from(i16::from_be_bytes([b[body + 1], b[body + 2]]));
                all.push((b[body] & 0x7f, cluster + rel, b[body + 3] & 0x80 != 0, n - 4));
            }
            x => panic!("element {x:x} at {at}"),
        }
        at = body + n;
    }
    all
}

/// The blocks that the box sent: without the silence of the writer.
fn sent(file: &Path) -> Vec<(u8, i64, bool, usize)> {
    blocks(file).into_iter().filter(|b| b.0 == 1 || b.3 != 3).collect()
}

/// Track and time only, without the silence.
fn times(file: &Path) -> Vec<(u8, i64)> {
    sent(file).iter().map(|b| (b.0, b.1)).collect()
}

fn has(file: &Path, text: &str) -> bool {
    std::fs::read(file).unwrap().windows(text.len()).any(|w| w == text.as_bytes())
}

#[test]
fn a_recording_starts_at_a_keyframe_and_keeps_picture_and_sound() {
    let d = dir("both");
    let mut r = start(&d, true);
    let t = 5_000_000_000; // the box runs for some time
    let delta = [0, 0, 1, 0x41, 0x9a, 1];
    r.video(false, false, t - 40_000, &delta).unwrap(); // before the first keyframe: no use without it
    r.audio(t - 30_000, &OPUS).unwrap();
    r.video(true, false, t, small()).unwrap();
    r.audio(t - 10_000, &OPUS).unwrap(); // sound from before the first picture
    r.audio(t + 10_000, &OPUS).unwrap();
    r.audio(t + 31_000, &OPUS).unwrap();
    r.video(false, false, t + 33_000, &delta).unwrap();
    r.video(false, true, t + 66_000, &delta).unwrap(); // a break in the stream: wait for the next keyframe
    r.video(true, false, t + 99_000, small()).unwrap();
    let saved = r.finish().unwrap();
    let file = d.join("tapkvm-rec.mkv");
    assert_eq!(saved.files, std::slice::from_ref(&file), "one file, with an extension that a system knows");
    assert_eq!((saved.frames, saved.audio_packets), (3, 2));
    let key = mkv::to_length_prefixed(small()).len();
    // The sound is laid end to end: 10 ms, then 30.
    assert_eq!(sent(&file), [(1, 0, true, key), (2, 10, true, 4), (2, 30, true, 4), (1, 33, false, 7), (1, 99, true, key)]);
    assert!(has(&file, "matroska") && has(&file, "A_OPUS") && has(&file, "test 1.0"));
    assert!(std::fs::read(&file).unwrap().windows(8).any(|w| w == [0xb0, 0x82, 2, 0x80, 0xba, 0x82, 1, 0xe0]), "640×480");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn no_sound_leaves_no_sound_file_and_names_are_not_reused() {
    let d = dir("quiet");
    let mut r = start(&d, false);
    r.video(true, false, 7, small()).unwrap();
    r.audio(8, &OPUS).unwrap();
    let saved = r.finish().unwrap();
    assert_eq!(saved.audio_packets, 0);
    assert!(!has(&saved.files[0], "A_OPUS"), "no empty sound track");
    let first = std::fs::read(&saved.files[0]).unwrap();
    // A second recording with the same name doesn't overwrite the first.
    let mut r = start(&d, false);
    r.video(true, false, 7, large()).unwrap();
    assert_eq!(r.finish().unwrap().files, [d.join("tapkvm-rec-2.mkv")]);
    assert_eq!(std::fs::read(d.join("tapkvm-rec.mkv")).unwrap(), first);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_folder_that_cannot_be_written_is_named() {
    let d = dir("blocked");
    std::fs::write(&d, b"a file, not a folder").unwrap();
    let Err(e) = Recorder::start(&d, "tapkvm-rec", "test", true) else { panic!("recorded into a file") };
    assert!(e.to_string().contains(&d.display().to_string()), "{e}");
    let _ = std::fs::remove_file(&d);
}

#[test]
fn without_a_picture_no_empty_file_stays() {
    let d = dir("nothing");
    let mut r = start(&d, true);
    r.audio(1, &OPUS).unwrap();
    r.video(false, false, 2, b"p").unwrap();
    r.video(true, false, 3, b"a keyframe that says no size").unwrap();
    let e = r.finish().unwrap_err();
    assert!(e.to_string().contains("No picture came"), "{e}");
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&d);
}

/// A player reads the size at the start of a file only.
#[test]
fn a_picture_of_another_size_goes_into_a_new_file() {
    let d = dir("size");
    let mut r = start(&d, true);
    r.video(true, false, 1_000_000, small()).unwrap();
    r.video(true, false, 2_000_000, small()).unwrap();
    r.video(true, true, 3_000_000, large()).unwrap();
    r.audio(3_020_000, &OPUS).unwrap();
    let saved = r.finish().unwrap();
    assert_eq!(saved.files, [d.join("tapkvm-rec.mkv"), d.join("tapkvm-rec-2.mkv")]);
    assert_eq!(times(&saved.files[0]), [(1, 0), (1, 1000)]);
    assert_eq!(times(&saved.files[1]), [(1, 0), (2, 20)]);
    let _ = std::fs::remove_dir_all(&d);
}

/// After a restart of the box its clock starts again: the recording goes on, not back.
#[test]
fn a_box_that_starts_again_continues_the_recording() {
    let d = dir("clock");
    let mut r = start(&d, true);
    r.video(true, false, 9_000_000_000, small()).unwrap();
    r.audio(9_000_010_000, &OPUS).unwrap();
    r.video(true, false, 9_001_000_000, small()).unwrap();
    r.video(true, true, 5_000, small()).unwrap();
    r.audio(15_000, &OPUS).unwrap();
    r.video(true, false, 1_005_000, small()).unwrap();
    // A lost connection: the same clock, and a gap that stays.
    r.video(true, true, 21_005_000, small()).unwrap();
    let saved = r.finish().unwrap();
    assert_eq!(times(&saved.files[0]), [(1, 0), (2, 10), (1, 1000), (1, 1040), (2, 1050), (1, 2040), (1, 22040)]);
    let _ = std::fs::remove_dir_all(&d);
}

/// What the box sends can be anything: no panic, and each file can be read.
#[test]
fn any_stream_is_recorded_without_a_panic() {
    let d = dir("any");
    let mut x = 3u64;
    let mut r = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for round in 0..40 {
        let mut rec = Recorder::start(&d, &format!("r{round}"), "test", round % 2 == 0).unwrap();
        for _ in 0..60 {
            let mut data = if r() % 3 == 0 { small().to_vec() } else { vec![0, 0, 1, 0x41, r() as u8] };
            for _ in 0..r() % 4 {
                let i = r() as usize % data.len();
                data[i] = r() as u8;
            }
            let pts = if r() % 8 == 0 { r() } else { 1_000_000 + r() % 5_000_000 };
            // A picture that no player can read ends the recording with a reason.
            let _ = rec.video(r() % 2 == 0, r() % 9 == 0, pts, &data);
            let _ = rec.audio(pts, &data[..r() as usize % data.len()]);
        }
        if let Ok(s) = rec.finish() {
            for f in s.files {
                assert!(blocks(&f).iter().all(|b| b.1 >= 0));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Players take the time from the sound. A sound track that starts late or has a hole makes the
/// player of Android go there at once: the pictures before it do not show.
#[test]
fn the_sound_track_has_no_holes_when_the_box_sends_no_sound() {
    let d = dir("holes");
    let mut r = start(&d, true);
    let delta = [0, 0, 1, 0x41, 0x9a, 1];
    // 20 s of picture. The sound: from 12 s to 13 s, and again from 15 s to 15.5 s.
    let mut sound = (600..650u64).chain(750..775).map(|n| n * 20_000).peekable();
    for i in 0..600u64 {
        let t = i * 33_333;
        r.video(i % 60 == 0, false, t, if i % 60 == 0 { small() } else { &delta }).unwrap();
        while let Some(a) = sound.next_if(|a| *a <= t) {
            r.audio(a, &[0xfc, 7, 7, 7, 7]).unwrap();
        }
    }
    let saved = r.finish().unwrap();
    assert_eq!((saved.frames, saved.audio_packets), (600, 75), "only the packets of the box count");
    let all = blocks(&saved.files[0]);
    let sound: Vec<_> = all.iter().filter(|b| b.0 == 2).collect();
    assert_eq!(sound[0].1, 0, "the sound starts with the picture");
    for w in sound.windows(2) {
        assert_eq!(w[1].1 - w[0].1, 20, "after {} ms", w[0].1);
    }
    let last = all.iter().filter(|b| b.0 == 1).map(|b| b.1).max().unwrap();
    let end = sound.last().unwrap().1 + 20;
    assert!((0..20).contains(&(last - end)), "the sound ends at {end}, with the picture at {last}");
    let real: Vec<i64> = sound.iter().filter(|b| b.3 == 5).map(|b| b.1).collect();
    assert_eq!(real, (600..650).chain(750..775).map(|n| n * 20).collect::<Vec<i64>>(), "each packet at its time");
    std::fs::remove_dir_all(d).unwrap();
}

/// Sound comes a moment after the picture of the same time. The silence must not take its place.
#[test]
fn late_sound_keeps_its_time() {
    let d = dir("late");
    let mut r = start(&d, true);
    for i in 0..100u64 {
        r.video(i == 0 || i == 50, false, i * 40_000, small()).unwrap();
        if i >= 20 {
            // 400 ms late, two packets for each picture
            r.audio((i - 10) * 40_000, &[0xfc, 7, 7, 7, 7]).unwrap();
            r.audio((i - 10) * 40_000 + 20_000, &[0xfc, 7, 7, 7, 7]).unwrap();
        }
    }
    let saved = r.finish().unwrap();
    let all = blocks(&saved.files[0]);
    let real: Vec<i64> = all.iter().filter(|b| b.0 == 2 && b.3 == 5).map(|b| b.1).collect();
    assert_eq!(real, (20..180).map(|n| n * 20).collect::<Vec<i64>>());
    let keys = all.iter().filter(|b| b.0 == 1 && b.2).count();
    assert_eq!(keys, 2);
    std::fs::remove_dir_all(d).unwrap();
}

/// A file without sound has no silence, and a time that makes no sense does not fill the disk.
#[test]
fn silence_only_where_it_belongs() {
    let d = dir("no-sound");
    let mut r = start(&d, false);
    r.video(true, false, 0, small()).unwrap();
    r.video(true, false, 5_000_000, small()).unwrap();
    let saved = r.finish().unwrap();
    assert_eq!(times(&saved.files[0]), [(1, 0), (1, 5000)]);
    std::fs::remove_dir_all(d).unwrap();

    let info = crate::h264::info(small()).unwrap();
    let (sps, pps) = mkv::parameter_sets(small()).unwrap();
    let track = VideoTrack { width: info.width, height: info.height, avcc: mkv::avcc(&sps, &pps).unwrap() };
    let mut w = MkvWriter::new(Vec::new(), "test", &track, Some(2)).unwrap();
    w.frame(mkv::VIDEO, 0, true, &[1]).unwrap();
    w.frame(mkv::VIDEO, 1 << 50, true, &[1]).unwrap();
    assert!(w.finish().unwrap().len() < 5_000);
}
