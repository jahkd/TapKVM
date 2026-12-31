//! Golden tests for the boot-config writers (audit C2): one per method, each
//! run twice (the second run changes nothing) and keeping every line it does
//! not own.

use super::*;

fn inst(method: &str, overlays: &[&str], gpu_mem: u32) -> Install {
    Install { boot_config: method.into(), overlays: overlays.iter().map(|s| s.to_string()).collect(), gpu_mem, usb_section: String::new() }
}

fn opts() -> Options {
    Options { csi_port: "cam1".into(), usb_gadget: true, serial: vec![] }
}

/// Apply twice: the second run must change nothing.
fn twice(i: &Install, o: &Options, text: &str) -> Outcome {
    let a = apply(i, o, text).unwrap();
    let b = apply(i, o, &a.text).unwrap();
    assert_eq!(b.text, a.text, "a second run changed the file");
    assert!(b.changes.is_empty(), "a second run reported changes: {:?}", b.changes);
    a
}

#[test]
fn config_txt_matches_what_the_installer_wrote() {
    // The Zero 2 W profile's overlays, as the shell step applied them.
    let i = inst("rpi-config-txt", &["tc358743", "tc358743-audio", "dwc2,dr_mode=peripheral"], 128);
    let before = "# my settings\ndtparam=audio=on\n[cm4]\notg_mode=1\n\n[all]\ndtoverlay=vc4-kms-v3d\nmax_framebuffers=2";
    let a = twice(&i, &opts(), before);
    assert_eq!(
        a.text,
        "# my settings\ndtparam=audio=on\n[cm4]\notg_mode=1\n\n[all]\ndtoverlay=vc4-kms-v3d,cma-128\nmax_framebuffers=2\n\
         dtoverlay=tc358743\ndtoverlay=tc358743-audio\ndtoverlay=dwc2,dr_mode=peripheral\ngpu_mem=128\n"
    );
    assert_eq!(a.changes.len(), 5, "{:?}", a.changes);
}

#[test]
fn config_txt_opens_an_all_section_after_a_model_filter() {
    let i = inst("rpi-config-txt", &["tc358743"], 0);
    let a = twice(&i, &opts(), "arm_64bit=1\n[pi4]\narm_boost=1\n");
    assert_eq!(a.text, "arm_64bit=1\n[pi4]\narm_boost=1\n\n[all]\ndtoverlay=tc358743\n");
    // Nothing to add: no [all] section is opened.
    let i = inst("rpi-config-txt", &[], 0);
    assert_eq!(twice(&i, &opts(), "[pi4]\narm_boost=1\n").text, "[pi4]\narm_boost=1\n");
}

#[test]
fn config_txt_takes_the_pi5_port_the_gadget_choice_and_an_existing_gpu_mem() {
    let i = inst("rpi-config-txt", &["tc358743,cam1", "dwc2,dr_mode=peripheral"], 128);
    let o = Options { csi_port: "cam0".into(), usb_gadget: false, serial: vec![] };
    let a = twice(&i, &o, "gpu_mem=64\n");
    assert_eq!(a.text, "gpu_mem=64\ndtoverlay=tc358743,cam0\n");
    assert!(a.notes.iter().any(|c| c.contains("host port")), "{:?}", a.notes);
    assert!(apply(&i, &Options { csi_port: "cam9".into(), usb_gadget: true, serial: vec![] }, "").is_err());
}

#[test]
fn armbian_env_merges_into_the_overlays_line() {
    let i = inst("armbian-env", &["rk3588-uart7-m2", "usb0-device"], 0);
    let before = "verbosity=1\noverlay_prefix=rockchip-rk3588\noverlays=i2c1 usb0-device\nrootdev=UUID=abc\n";
    let a = twice(&i, &opts(), before);
    assert_eq!(a.text, "verbosity=1\noverlay_prefix=rockchip-rk3588\noverlays=i2c1 usb0-device rk3588-uart7-m2\nrootdev=UUID=abc\n");
    assert_eq!(a.changes.len(), 1);
    // No overlays line yet: one is added.
    assert_eq!(twice(&i, &opts(), "verbosity=1\n").text, "verbosity=1\noverlays=rk3588-uart7-m2 usb0-device\n");
}

#[test]
fn extlinux_adds_fdtoverlays_to_every_entry() {
    let i = inst("extlinux", &["/boot/dtbo/rk3588-hdmirx.dtbo"], 0);
    let before = "default l0\nmenu title boot\n\nlabel l0\n\tmenu label Linux\n\tlinux /boot/vmlinuz\n\tfdtdir /boot/dtbs\n\tappend root=/dev/mmcblk0p2 rw\n\n\
                  label l0r\n    linux /boot/vmlinuz\n    fdt /boot/dtbs/rk3588.dtb\n    fdtoverlays /boot/dtbo/other.dtbo\n";
    let a = twice(&i, &opts(), before);
    assert_eq!(
        a.text,
        "default l0\nmenu title boot\n\nlabel l0\n\tmenu label Linux\n\tlinux /boot/vmlinuz\n\tfdtdir /boot/dtbs\n\tfdtoverlays /boot/dtbo/rk3588-hdmirx.dtbo\n\
         \tappend root=/dev/mmcblk0p2 rw\n\n\
         label l0r\n    linux /boot/vmlinuz\n    fdt /boot/dtbs/rk3588.dtb\n    fdtoverlays /boot/dtbo/other.dtbo /boot/dtbo/rk3588-hdmirx.dtbo\n"
    );
    assert_eq!(a.changes.len(), 2);
    assert!(apply(&i, &opts(), "menu title boot\n").is_err(), "a file with no entry is refused");
}

#[test]
fn nothing_to_do_and_unsafe_values() {
    // No overlays and no GPU memory: the file stays byte for byte.
    for m in ["rpi-config-txt", "armbian-env", "extlinux"] {
        let a = apply(&inst(m, &[], 0), &opts(), "keep\nthis").unwrap();
        assert_eq!((a.text.as_str(), a.changes.len()), ("keep\nthis", 0), "{m}");
    }
    assert!(apply(&inst("none", &["x"], 0), &opts(), "").is_err());
    assert!(apply(&inst("grub", &["x"], 0), &opts(), "").is_err());
    // A value that could start a new line or a shell word is refused.
    assert!(apply(&inst("armbian-env", &["a\nb"], 0), &opts(), "").is_err());
    assert!(apply(&inst("rpi-config-txt", &["x y"], 0), &opts(), "").is_err());
}

#[test]
fn every_profile_can_be_applied_to_a_sample_file() {
    let sample = |m: &str| match m {
        "rpi-config-txt" => "[all]\n".to_string(),
        "armbian-env" => "verbosity=1\n".to_string(),
        "extlinux" => "label l\n  linux /vmlinuz\n".to_string(),
        _ => String::new(),
    };
    for b in crate::board::all().iter().filter(|b| b.install.boot_config != "none") {
        let m = b.install.boot_config.as_str();
        assert!(METHODS.contains(&m), "{}: boot_config {m} has no writer", b.id);
        twice(&b.install, &opts(), &sample(m));
        assert!(!default_paths(m).is_empty(), "{m}");
    }
}

/// The boot settings of a real profile applied to `text`.
fn board(id: &str, text: &str) -> Outcome {
    apply(&crate::board::by_id(id).unwrap().install, &Options { csi_port: "cam1".into(), usb_gadget: true, serial: vec![] }, text).unwrap()
}

/// The lines a Raspberry Pi of these model filters reads.
fn read_by(models: &[&str], text: &str) -> Vec<String> {
    let mut on = true;
    let mut out = vec![];
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            Some(s) => on = s == "all" || models.contains(&s),
            None if on => out.push(l.to_string()),
            None => {}
        }
    }
    out
}

const DWC2: &str = "dtoverlay=dwc2,dr_mode=peripheral";

/// A card made on a Zero 2 W, in another Raspberry Pi: the capture board still works, and the
/// overlay that takes the USB port (and with it the Ethernet of a Pi 3) stays with the Zero.
#[test]
fn the_usb_overlay_stays_with_the_model_it_is_for() {
    for start in ["", "arm_64bit=1\n[cm4]\notg_mode=1\n\n[all]\n", "arm_64bit=1\n[pi5]\nfoo=1\n"] {
        let o = board("raspberrypi/zero-2-w", start);
        let zero = read_by(&["pi0", "pi0w"], &o.text);
        assert!(zero.iter().any(|l| l == DWC2), "{}", o.text);
        for other in [&["pi3"][..], &["pi4"], &["pi5"]] {
            let l = read_by(other, &o.text);
            assert!(!l.iter().any(|l| l.contains("dwc2")), "{other:?}: {}", o.text);
            assert!(l.iter().any(|l| l == "dtoverlay=tc358743"), "{other:?}: {}", o.text);
        }
        assert_eq!(o.text.lines().rev().find(|l| l.starts_with('[')), Some("[all]"), "lines added later are for every model");
        let again = board("raspberrypi/zero-2-w", &o.text);
        assert!(again.changes.is_empty() && again.text == o.text, "{:?}", again.changes);
    }
}

/// A file from before: the line for every model moves under the filter, one time.
#[test]
fn an_older_usb_overlay_line_moves_under_its_model() {
    let old = "[all]\ndtoverlay=tc358743\ndtoverlay=tc358743-audio\ndtoverlay=dwc2,dr_mode=peripheral\ngpu_mem=128\nmine=1\n";
    let o = board("raspberrypi/zero-2-w", old);
    assert_eq!(o.text.matches(DWC2).count(), 1, "{}", o.text);
    assert!(read_by(&["pi0"], &o.text).contains(&DWC2.to_string()) && !read_by(&["pi3"], &o.text).contains(&DWC2.to_string()));
    assert!(read_by(&["pi3"], &o.text).contains(&"mine=1".to_string()), "the owner's lines stay");
    assert!(!o.changes.is_empty());
}

/// The same card then set up on a Pi 4: a line that only a Zero reads does not count.
#[test]
fn a_line_under_another_models_filter_does_not_count_as_present() {
    let zero = board("raspberrypi/zero-2-w", "").text;
    let both = board("raspberrypi/pi-4", &zero).text;
    for m in ["pi0", "pi4"] {
        assert!(read_by(&[m], &both).contains(&DWC2.to_string()), "{m}: {both}");
    }
    assert!(!read_by(&["pi3"], &both).contains(&DWC2.to_string()));
    let o = apply(
        &inst("rpi-config-txt", &["tc358743"], 0),
        &Options { csi_port: "cam1".into(), usb_gadget: true, serial: vec![] },
        "[pi4]\ndtoverlay=tc358743\n[all]\n",
    )
    .unwrap();
    assert!(read_by(&["pi3"], &o.text).contains(&"dtoverlay=tc358743".to_string()), "{}", o.text);
}

/// `--no-usb-gadget` on a card that has the overlay. Each update runs the installer with this
/// choice, and the owner can have added the line for a gadget of their own (Ethernet over
/// USB). It stays, and the installer says what it does.
#[test]
fn leaving_the_usb_port_a_host_port_keeps_the_owners_line() {
    let install = &crate::board::by_id("raspberrypi/zero-2-w").unwrap().install;
    let host = Options { csi_port: "cam1".into(), usb_gadget: false, serial: vec![] };
    let full = "[all]\ndtoverlay=tc358743\ndtoverlay=tc358743-audio\ngpu_mem=128\n";
    for had in [board("raspberrypi/zero-2-w", "").text, format!("{full}{DWC2}\nmine=1\n")] {
        let o = apply(install, &host, &had).unwrap();
        assert_eq!((o.text, o.changes), (had, vec![]));
        assert!(o.notes.iter().any(|n| n.contains(DWC2) && n.contains("Delete")), "{:?}", o.notes);
    }
    let o = apply(install, &host, full).unwrap();
    assert!(!o.notes.iter().any(|n| n.contains(DWC2)), "{:?}", o.notes);
}

/// A card from an older install, set up again in a board without this overlay. The owner can
/// also have added the line for this board, so it stays, and the installer says what it does.
#[test]
fn an_unfiltered_usb_overlay_on_another_board_is_reported() {
    let old = format!("[all]\ndtoverlay=tc358743\ndtoverlay=tc358743-audio\n{DWC2}\ngpu_mem=128\n");
    let o = board("raspberrypi/pi-3", &old);
    assert!(read_by(&["pi3"], &o.text).contains(&DWC2.to_string()));
    assert!(o.notes.iter().any(|n| n.contains(DWC2) && n.contains("USB")), "{:?}", o.notes);
    assert!(board("raspberrypi/pi-3", &board("raspberrypi/zero-2-w", &old).text).notes.is_empty(), "the filtered line is no problem");
}

/// Filters of different kinds add up until [all]: the overlay must not depend on the one
/// that the owner's file ends with.
#[test]
fn the_usb_overlay_does_not_depend_on_an_open_filter() {
    let full = "[all]\ndtoverlay=tc358743\ndtoverlay=tc358743-audio\ngpu_mem=128\n[gpio4=1]\nmine=1\n";
    let o = board("raspberrypi/zero-2-w", full);
    let at = |x: &str| o.text.lines().position(|l| l == x).unwrap();
    let between: Vec<_> = o.text.lines().skip(at("[gpio4=1]")).take_while(|l| *l != "[pi0]").collect();
    assert!(between.contains(&"[all]"), "{}", o.text);
    // A line that is there, but only with that condition, does not count.
    let o = board("raspberrypi/zero-2-w", &format!("{full}[pi0]\n{DWC2}\n[all]\n"));
    assert_eq!(o.text.matches(DWC2).count(), 2, "{}", o.text);
}

/// Without the gadget from the start, nothing is added.
#[test]
fn leaving_the_usb_port_a_host_port_adds_no_section() {
    let o = apply(
        &crate::board::by_id("raspberrypi/zero-2-w").unwrap().install,
        &Options { csi_port: "cam1".into(), usb_gadget: false, serial: vec![] },
        "",
    )
    .unwrap();
    assert!(!o.text.contains("dwc2") && !o.text.contains("[pi0]"), "{}", o.text);
}

/// D195: the port of the header for a keyboard/mouse adapter. On a Pi with Bluetooth the good
/// UART belongs to that; the other one also makes the video core slower.
#[test]
fn the_serial_port_goes_to_the_adapter_only_when_asked() {
    for id in ["raspberrypi/pi-3", "raspberrypi/pi-4", "raspberrypi/pi-400", "raspberrypi/zero-2-w"] {
        let b = crate::board::by_id(id).unwrap();
        let plain = twice(&b.install, &opts(), "").text;
        assert!(!plain.contains("enable_uart") && !plain.contains("disable-bt"), "{id}: Bluetooth and the console stay");
        let o = Options { serial: b.serial.boot.clone(), ..opts() };
        let a = twice(&b.install, &o, "enable_uart=0\n[pi4]\narm_boost=1\n").text;
        // For every model, after the owner's older value: the last one counts.
        let all = &a[a.rfind("[all]").or(a.find("[all]")).unwrap()..];
        let first_all = &a[a.find("[all]").unwrap()..];
        assert!(first_all.contains("\nenable_uart=1\n") && first_all.contains("\ndtoverlay=disable-bt\n"), "{id}: {a} {all}");
    }
    // On a Pi 5 the header has a UART of its own, and /dev/serial0 is another connector.
    for id in ["raspberrypi/pi-5", "raspberrypi/pi-500"] {
        let b = crate::board::by_id(id).unwrap();
        assert_eq!(b.serial.uart, "/dev/ttyAMA0", "{id}");
        let a = twice(&b.install, &Options { serial: b.serial.boot.clone(), ..opts() }, "dtparam=uart0=off\n").text;
        assert!(a.rfind("dtparam=uart0=on") > a.rfind("dtparam=uart0=off") && !a.contains("disable-bt"), "{id}: {a}");
    }
    // A value cannot add a line of its own.
    let o = Options { serial: vec!["a=1\nb=2".into()], ..opts() };
    assert!(apply(&inst("rpi-config-txt", &[], 0), &o, "").is_err());
}

#[test]
fn the_console_leaves_the_serial_port() {
    let f = without_serial_console;
    let line = "console=serial0,115200 console=tty1 root=PARTUUID=ab-02 rootfstype=ext4 rootwait\n";
    assert_eq!(f(line).as_deref(), Some("console=tty1 root=PARTUUID=ab-02 rootfstype=ext4 rootwait\n"));
    assert_eq!(f("quiet console=ttyAMA0,115200 console=ttyS0 kgdboc=serial0,115200\n").as_deref(), Some("quiet\n"));
    assert_eq!(f("console=tty1 root=/dev/mmcblk0p2\n"), None, "nothing to change");
    // Never an empty command line: the board would not start.
    assert_eq!(f("console=serial0,115200\n"), None);
    // The firmware reads one line. A line that somebody kept below it must not become active.
    let two = "console=serial0,115200 root=PARTUUID=new-02 rootwait\r\n#console=tty1 root=PARTUUID=old-02";
    assert_eq!(f(two).as_deref(), Some("root=PARTUUID=new-02 rootwait\n#console=tty1 root=PARTUUID=old-02\n"));
    assert_eq!(f("root=/dev/sda2\n# console=serial0,115200\n"), None);
}

/// The last value counts, thus a later `enable_uart=0` of the owner wins over an older 1.
#[test]
fn a_later_value_does_not_hide_the_serial_port() {
    let b = crate::board::by_id("raspberrypi/pi-3").unwrap();
    let o = Options { serial: b.serial.boot.clone(), ..opts() };
    let text = twice(&b.install, &o, "[all]\nenable_uart=1\nenable_uart=0\n").text;
    let last = text.lines().rfind(|l| l.starts_with("enable_uart=")).unwrap();
    assert_eq!(last, "enable_uart=1", "{text}");
}

#[test]
fn the_command_line_file_is_the_one_that_the_firmware_reads() {
    assert_eq!(cmdline_file("arm_64bit=1\n"), "cmdline.txt");
    assert_eq!(cmdline_file("[all]\nos_prefix=current/\n"), "current/cmdline.txt");
    assert_eq!(cmdline_file("cmdline=other.txt\n#cmdline=no.txt\n[pi5]\nos_prefix=five/\n"), "other.txt");
}
