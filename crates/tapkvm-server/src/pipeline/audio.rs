//! The audio pipeline text (Opus in Ogg) and finding the HDMI receiver's
//! sound card.

/// Where audio comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSource {
    Alsa(String),
    TestTone,
}

/// `rate`: the samples a second of the source, if the sound card cannot tell it.
pub fn audio_args(src: &AudioSource, rate: Option<u32>, bitrate: u32) -> Vec<String> {
    let mut a: Vec<String> = vec!["-q".into()];
    let mut add = |s: &str| a.extend(s.split(' ').filter(|x| !x.is_empty()).map(String::from));
    match src {
        AudioSource::Alsa(dev) => add(&format!("alsasrc device={dev} buffer-time=200000 latency-time=20000 do-timestamp=true")),
        AudioSource::TestTone => add("audiotestsrc is-live=true wave=sine freq=440 volume=0.1"),
    }
    if let Some(rate) = rate {
        add(&format!("! audio/x-raw,rate={rate}"));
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

/// Is this the sound card of an HDMI receiver, by its name? C790 I2S, Rockchip vendor
/// "rockchip,hdmiin", mainline RK3588 "hdmirx" (D134).
pub fn is_receiver_card(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["tc358743", "hdmi-in", "hdmiin", "hdmirx", "c790"].iter().any(|x| n.contains(x))
}

fn find_card_in(cards: &str) -> Option<String> {
    for line in cards.lines() {
        if is_receiver_card(line) {
            // " 1 [tc358743       ]: simple-card - tc358743"
            let id = line.split('[').nth(1)?.split(']').next()?.trim();
            return Some(format!("hw:CARD={id},DEV=0"));
        }
    }
    None
}

/// The sound card of the capture card behind `video` (D134, D211). A USB card is
/// one USB device with a video and an audio interface. A PCIe card has its sound
/// in the same slot. Found by the shared device in sysfs.
pub fn usb_grabber_card(video: &str) -> Option<String> {
    #[cfg(unix)]
    let at = crate::netd_tools::host::path;
    #[cfg(not(unix))]
    let at = std::path::PathBuf::from;
    usb_grabber_card_in(video, &at("/sys/class/video4linux"), &at("/sys/class/sound"))
}

/// The slot of a PCI address: `0000:03:00.0` gives `0000:03:00.`. `None`: a USB interface or another device.
fn pci_slot(name: &str) -> Option<&str> {
    let dot = name.rfind('.')?;
    let shape: Vec<usize> = name[..dot].split(':').map(str::len).collect();
    (shape == [4, 2, 2] && name[dot + 1..].len() == 1).then(|| &name[..=dot])
}

pub fn usb_grabber_card_in(video: &str, v4l: &std::path::Path, sound: &std::path::Path) -> Option<String> {
    // A stable name (/dev/v4l/by-id/...) is a link to the /dev/videoN of today.
    let video = std::fs::canonicalize(video).unwrap_or_else(|_| video.into());
    let vdev = std::fs::canonicalize(v4l.join(video.file_name()?).join("device")).ok()?;
    let name = vdev.file_name()?.to_string_lossy().into_owned();
    // The interface directory ("1-1.2:1.0") sits inside its USB device's.
    if !name.contains(':') {
        return None; // neither a USB interface nor a PCI function
    }
    let parent = vdev.parent()?.to_path_buf();
    let slot = pci_slot(&name);
    let belongs = |dev: &std::path::Path| {
        let Some(first) = dev.strip_prefix(&parent).ok().and_then(|r| r.components().next()) else { return false };
        slot.is_none_or(|s| first.as_os_str().to_string_lossy().starts_with(s))
    };
    let mut cards: Vec<_> =
        std::fs::read_dir(sound).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("card")).collect();
    cards.sort_by_key(|e| e.file_name());
    for c in cards {
        let Ok(dev) = std::fs::canonicalize(c.path().join("device")) else { continue };
        if belongs(&dev) {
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
        // A stable name (/dev/v4l/by-id/...) is a link to the same device.
        let by_id = d.join("usb-MACROSILICON_USB_Video-video-index0");
        std::fs::write(d.join("video2"), "").unwrap();
        std::os::unix::fs::symlink("video2", &by_id).unwrap();
        assert_eq!(usb_grabber_card_in(by_id.to_str().unwrap(), &d.join("v4l"), &d.join("sound")).as_deref(), Some("hw:CARD=MS2109,DEV=0"));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(find_card_in(" 2 [hdmirx         ]: hdmirx - hdmirx\n").as_deref(), Some("hw:CARD=hdmirx,DEV=0"));
    }

    /// D211: the sound of a PCI card comes from the same slot, never from the microphone of the PC.
    #[test]
    fn a_pci_card_never_gets_the_sound_card_of_the_pc() {
        let d = crate::testtmp::dir("pci-pair");
        let bus = d.join("devices/pci0000:00");
        for p in ["0000:00:05.0", "0000:00:05.1", "0000:00:1b.0", "0000:00:1c.0/0000:03:00.0/sound"] {
            std::fs::create_dir_all(bus.join(p)).unwrap();
        }
        let link = |class: &str, name: &str, target: &str| {
            let at = d.join(class).join(name);
            std::fs::create_dir_all(&at).unwrap();
            std::os::unix::fs::symlink(bus.join(target), at.join("device")).unwrap();
            std::fs::write(at.join("id"), format!("{name}id\n")).unwrap();
        };
        link("v4l", "video0", "0000:00:05.0");
        link("v4l", "video1", "0000:00:1c.0/0000:03:00.0");
        link("sound", "card0", "0000:00:1b.0");
        let card = |v: &str| usb_grabber_card_in(v, &d.join("v4l"), &d.join("sound"));
        assert_eq!(card("/dev/video0"), None, "the only card is the one of the PC");
        link("sound", "card1", "0000:00:05.1");
        link("sound", "card2", "0000:00:1c.0/0000:03:00.0/sound");
        assert_eq!(card("/dev/video0").as_deref(), Some("hw:CARD=card1id,DEV=0"), "another function of the same slot");
        assert_eq!(card("/dev/video1").as_deref(), Some("hw:CARD=card2id,DEV=0"), "below the same function");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn audio_and_cards() {
        let a = audio_args(&AudioSource::Alsa("hw:CARD=tc358743,DEV=0".into()), None, 96000).join(" ");
        assert!(a.contains("alsasrc device=hw:CARD=tc358743,DEV=0"));
        assert!(a.contains("opusenc bitrate=96000"));
        let cards = " 0 [vc4hdmi        ]: vc4-hdmi - vc4-hdmi\n 1 [tc358743       ]: simple-card - tc358743\n";
        assert_eq!(find_card_in(cards).as_deref(), Some("hw:CARD=tc358743,DEV=0"));
        assert_eq!(find_card_in(" 0 [Headphones ]: bcm2835\n"), None);
    }
}
