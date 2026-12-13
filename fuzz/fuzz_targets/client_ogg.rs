//! The viewer's Ogg/Opus writer (recordings and the sound pipe) against the
//! server's Ogg reader: any packets the viewer writes come back unchanged,
//! and nothing panics. Both are std only, compiled from their sources.
#![no_main]
use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../crates/tapkvm-client/src/ogg.rs"]
mod writer;

#[allow(dead_code)]
#[path = "../../crates/tapkvm-server/src/ogg.rs"]
mod reader;

fuzz_target!(|data: &[u8]| {
    let Some((&channels, mut rest)) = data.split_first() else { return };
    // Packets: a two-byte length, then that many bytes (sizes past one page too).
    let mut packets = vec![];
    while rest.len() >= 2 && packets.len() < 64 {
        let n = (u16::from_le_bytes([rest[0], rest[1]]) as usize).min(rest.len() - 2);
        packets.push(rest[2..2 + n].to_vec());
        rest = &rest[2 + n..];
    }
    let mut w = writer::OggOpusWriter::new(Vec::new(), channels);
    for p in &packets {
        w.packet(p).unwrap();
    }
    let bytes = w.into_inner();
    let got: Vec<Vec<u8>> = reader::OggParser::new()
        .push(&bytes)
        .into_iter()
        .filter_map(|e| if let reader::OggEvent::Packet(p) = e { Some(p) } else { None })
        .collect();
    // The reader recognises header packets by content (so it follows an
    // encoder restart mid-stream): an audio packet that starts with the
    // header magic is dropped by design (1 in 2^48 for real Opus, one 20 ms
    // frame). Found by this target; not a bug.
    let want: Vec<Vec<u8>> =
        packets.into_iter().filter(|p| !p.is_empty() && !p.starts_with(b"OpusHead") && !p.starts_with(b"OpusTags")).collect();
    assert_eq!(got, want);
});
