//! The audio pipeline text (Opus in Ogg) and finding the HDMI receiver's
//! sound card.

/// Where audio comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSource {
    Alsa(String),
    TestTone,
}

pub fn audio_args(src: &AudioSource, bitrate: u32) -> Vec<String> {
    let mut a: Vec<String> = vec!["-q".into()];
    let mut add = |s: &str| a.extend(s.split(' ').filter(|x| !x.is_empty()).map(String::from));
    match src {
        AudioSource::Alsa(dev) => add(&format!("alsasrc device={dev} buffer-time=200000 latency-time=20000 do-timestamp=true")),
        AudioSource::TestTone => add("audiotestsrc is-live=true wave=sine freq=440 volume=0.1"),
    }
    add(&format!(
        "! audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2 ! opusenc bitrate={bitrate} frame-size=20 ! oggmux max-delay=20000000 max-page-delay=20000000 ! fdsink fd=1 sync=false"
    ));
    a
}

/// Find the TC358743 I2S capture card in `/proc/asound/cards`.
pub fn find_hdmi_alsa_card() -> Option<String> {
    let cards = std::fs::read_to_string("/proc/asound/cards").ok()?;
    find_card_in(&cards)
}

fn find_card_in(cards: &str) -> Option<String> {
    for line in cards.lines() {
        let l = line.to_ascii_lowercase();
        if l.contains("tc358743") || l.contains("hdmi-in") || l.contains("hdmiin") || l.contains("c790") {
            // " 1 [tc358743       ]: simple-card - tc358743"
            let id = line.split('[').nth(1)?.split(']').next()?.trim();
            return Some(format!("hw:CARD={id},DEV=0"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_and_cards() {
        let a = audio_args(&AudioSource::Alsa("hw:CARD=tc358743,DEV=0".into()), 96000).join(" ");
        assert!(a.contains("alsasrc device=hw:CARD=tc358743,DEV=0"));
        assert!(a.contains("opusenc bitrate=96000"));
        let cards = " 0 [vc4hdmi        ]: vc4-hdmi - vc4-hdmi\n 1 [tc358743       ]: simple-card - tc358743\n";
        assert_eq!(find_card_in(cards).as_deref(), Some("hw:CARD=tc358743,DEV=0"));
        assert_eq!(find_card_in(" 0 [Headphones ]: bcm2835\n"), None);
    }
}
