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
        // C790 I2S, Rockchip vendor "rockchip,hdmiin", mainline RK3588 "hdmirx" (D134).
        if l.contains("tc358743") || l.contains("hdmi-in") || l.contains("hdmiin") || l.contains("hdmirx") || l.contains("c790") {
            // " 1 [tc358743       ]: simple-card - tc358743"
            let id = line.split('[').nth(1)?.split(']').next()?.trim();
            return Some(format!("hw:CARD={id},DEV=0"));
        }
    }
    None
}

/// The sound card of the USB grabber behind `video` (D134): most USB HDMI
/// grabbers are one USB device with a video and an audio interface. Found by
/// the shared USB device in sysfs (`…/1-1.2:1.0` video, `…/1-1.2:1.2` sound).
pub fn usb_grabber_card(video: &str) -> Option<String> {
    usb_grabber_card_in(video, std::path::Path::new("/sys/class/video4linux"), std::path::Path::new("/sys/class/sound"))
}

pub fn usb_grabber_card_in(video: &str, v4l: &std::path::Path, sound: &std::path::Path) -> Option<String> {
    let name = std::path::Path::new(video).file_name()?.to_string_lossy().into_owned();
    let vdev = std::fs::canonicalize(v4l.join(&name).join("device")).ok()?;
    // The interface directory ("1-1.2:1.0") sits inside its USB device's.
    if !vdev.file_name()?.to_string_lossy().contains(':') {
        return None; // not a USB interface: not a USB grabber
    }
    let usb = vdev.parent()?.to_path_buf();
    let mut cards: Vec<_> =
        std::fs::read_dir(sound).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("card")).collect();
    cards.sort_by_key(|e| e.file_name());
    for c in cards {
        let Ok(dev) = std::fs::canonicalize(c.path().join("device")) else { continue };
        if dev.starts_with(&usb) && dev != usb {
            let id = std::fs::read_to_string(c.path().join("id")).ok()?;
            return Some(format!("hw:CARD={},DEV=0", id.trim()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usb_grabber_brings_its_own_sound_card() {
        let d = crate::testtmp::dir("uac-pair");
        let usb = d.join("devices/usb1/1-1/1-1.2");
        for p in ["1-1.2:1.0", "1-1.2:1.2", "../1-1.3/1-1.3:1.0"] {
            std::fs::create_dir_all(usb.join(p)).unwrap();
        }
        std::fs::create_dir_all(d.join("v4l/video2")).unwrap();
        std::os::unix::fs::symlink(usb.join("1-1.2:1.0"), d.join("v4l/video2/device")).unwrap();
        for (card, target, id) in [("card0", usb.join("../1-1.3/1-1.3:1.0"), "Webcam"), ("card1", usb.join("1-1.2:1.2"), "MS2109")] {
            std::fs::create_dir_all(d.join("sound").join(card)).unwrap();
            std::os::unix::fs::symlink(target, d.join("sound").join(card).join("device")).unwrap();
            std::fs::write(d.join("sound").join(card).join("id"), format!("{id}\n")).unwrap();
        }
        assert_eq!(usb_grabber_card_in("/dev/video2", &d.join("v4l"), &d.join("sound")).as_deref(), Some("hw:CARD=MS2109,DEV=0"));
        assert_eq!(usb_grabber_card_in("/dev/video9", &d.join("v4l"), &d.join("sound")), None);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(find_card_in(" 2 [hdmirx         ]: hdmirx - hdmirx\n").as_deref(), Some("hw:CARD=hdmirx,DEV=0"));
    }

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
