//! Golden tests for the boot-config writers (audit C2): one per method, each
//! run twice (the second run changes nothing) and keeping every line it does
//! not own.

use super::*;

fn inst(method: &str, overlays: &[&str], gpu_mem: u32) -> Install {
    Install { boot_config: method.into(), overlays: overlays.iter().map(|s| s.to_string()).collect(), gpu_mem }
}

fn opts() -> Options {
    Options { csi_port: "cam1".into(), usb_gadget: true }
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
    // The Pi Zero W profile's overlays, as the shell step applied them.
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
    let o = Options { csi_port: "cam0".into(), usb_gadget: false };
    let a = twice(&i, &o, "gpu_mem=64\n");
    assert_eq!(a.text, "gpu_mem=64\ndtoverlay=tc358743,cam0\n");
    assert!(a.notes.iter().any(|c| c.contains("host port")), "{:?}", a.notes);
    assert!(apply(&i, &Options { csi_port: "cam9".into(), usb_gadget: true }, "").is_err());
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
