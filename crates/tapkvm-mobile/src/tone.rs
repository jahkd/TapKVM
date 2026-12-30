//! A tone in Opus for the tests of the engine and of the apps.

/// 20 packets of 20 ms: a tone of 1 kHz at half volume in stereo, made with GStreamer's opusenc.
pub fn tone() -> Vec<Vec<u8>> {
    let mut b = include_bytes!("fixtures/tone-1khz.opus-packets").as_slice();
    let mut all = vec![];
    while let [l, h, rest @ ..] = b {
        let (p, next) = rest.split_at(usize::from(u16::from_le_bytes([*l, *h])));
        all.push(p.to_vec());
        b = next;
    }
    all
}

/// The strength of `hz` in the left channel.
pub fn level(x: &[f32], hz: f32) -> f32 {
    let (mut s, mut c) = (0.0, 0.0);
    for (i, v) in x.chunks(2).map(|f| f[0]).enumerate() {
        let a = std::f32::consts::TAU * hz * i as f32 / 48_000.0;
        s += v * a.sin();
        c += v * a.cos();
    }
    2.0 * s.hypot(c) / (x.len() / 2) as f32
}
