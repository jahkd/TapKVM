//! Kernel modules and package updates for the System page (DECISIONS.md D67).
//!
//! * **Modules:** list what's loaded (`/proc/modules`, readable without root)
//!   and what TapKVM loads at boot (`/etc/modules-load.d/tapkvm-admin.conf`); load or
//!   unload one through the root helper, optionally at every boot. Modules TapKVM
//!   itself depends on can't be unloaded from the page (it would cut the HDMI
//!   input, the remote keyboard/mouse or Wi-Fi — and with it the page).
//! * **Packages:** the helper lists available updates read-only (no list
//!   refresh). Installing and upgrading run in the web terminal (D66), like
//!   Proxmox, so the person sees the package manager's output and answers its
//!   questions; this module only builds the command line.

use serde::Serialize;

/// Boot-time module list written by the helper (one name per line).
pub const PERSIST_FILE: &str = "/etc/modules-load.d/tapkvm-admin.conf";

/// Modules TapKVM needs on every board: refused for unloading. A trailing `*`
/// matches a family by prefix; other entries match the whole name (dashes
/// count as underscores). Board-specific modules (capture bridge, encoder,
/// Wi-Fi driver, USB gadget) come from `boards/*/*/board.toml` through
/// [`crate::board::protected_modules`]; [`protected_list`] is both together.
pub const COMMON_PROTECTED: &[&str] = &[
    // The V4L2 core every capture path uses.
    "videodev",
    "mc",
    "v4l2*",
    "videobuf2*",
    // USB gadget plumbing.
    "configfs",
    // Wi-Fi stack.
    "cfg80211",
    "mac80211",
    "rfkill",
    // The sound core (HDMI audio).
    "snd",
    "snd_soc*",
    "snd_pcm",
    "snd_timer",
    "snd_compress",
];

/// Everything that can't be unloaded: the common list plus every board
/// profile's modules (all boards, so a wrong detection can't shorten it).
pub fn protected_list() -> Vec<&'static str> {
    let mut v: Vec<&str> = COMMON_PROTECTED.iter().copied().chain(crate::board::protected_modules()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Module {
    pub name: String,
    pub size: u64,
    /// How many other modules use it.
    pub used_by: u32,
    pub protected: bool,
}

pub fn valid_name(n: &str) -> bool {
    // No leading `-`: the name is passed to `modprobe`, where it would be read
    // as an option (the helper also passes `--` first).
    !n.is_empty() && !n.starts_with('-') && n.len() <= 64 && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

pub fn protected(n: &str) -> bool {
    let n = n.replace('-', "_");
    protected_list().iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => n.starts_with(prefix),
        None => n == *p,
    })
}

/// Parse `/proc/modules` (`name size refcount users state address`).
pub fn parse_proc(text: &str) -> Vec<Module> {
    let mut v: Vec<Module> = text
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 3).then(|| Module {
                name: f[0].to_string(),
                size: f[1].parse().unwrap_or(0),
                used_by: f[2].parse().unwrap_or(0),
                protected: protected(f[0]),
            })
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn loaded() -> Vec<Module> {
    parse_proc(&std::fs::read_to_string("/proc/modules").unwrap_or_default())
}

/// Names in the boot list (comments and blanks skipped).
pub fn parse_persist(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

pub fn persisted() -> Vec<String> {
    parse_persist(&std::fs::read_to_string(PERSIST_FILE).unwrap_or_default())
}

#[cfg(unix)]
/// The boot list after adding or removing `name`.
pub fn persist_text(current: &[String], name: &str, on: bool) -> String {
    let mut names: Vec<String> = current.iter().filter(|n| n.as_str() != name).cloned().collect();
    if on {
        names.push(name.into());
    }
    let mut s = String::from(
        "# Kernel modules loaded at boot, managed from the TapKVM admin page (System → Terminal & packages → Kernel modules).\n",
    );
    for n in names {
        s.push_str(&n);
        s.push('\n');
    }
    s
}

/// The package manager's commands for the web terminal: (refresh + upgrade
/// everything, install). `sudo` unless the terminal runs as root.
pub fn package_commands(pm: &str, root: bool) -> Option<(String, String)> {
    let s = if root { "" } else { "sudo " };
    Some(match pm {
        "apt" => (format!("{s}apt-get update && {s}apt-get upgrade"), format!("{s}apt-get install")),
        "dnf" => {
            let d = dnf_program();
            (format!("{s}{d} upgrade --refresh"), format!("{s}{d} install"))
        }
        "zypper" => (format!("{s}zypper refresh && {s}zypper update"), format!("{s}zypper install --no-recommends")),
        "pacman" => (format!("{s}pacman -Syu"), format!("{s}pacman -S --needed")),
        _ => return None,
    })
}

/// Which package manager this system has.
pub fn package_manager() -> &'static str {
    for (pm, bin) in [
        ("apt", "/usr/bin/apt-get"),
        ("dnf", "/usr/bin/dnf"),
        ("dnf", "/usr/bin/yum"),
        ("zypper", "/usr/bin/zypper"),
        ("pacman", "/usr/bin/pacman"),
    ] {
        if std::path::Path::new(bin).exists() {
            return pm;
        }
    }
    ""
}

/// The dnf family's program: `dnf`, or `yum` where only that exists
/// (Enterprise Linux 7, Amazon Linux 2); same commands for what TapKVM uses.
pub fn dnf_program() -> &'static str {
    if std::path::Path::new("/usr/bin/dnf").exists() { "dnf" } else { "yum" }
}

#[cfg(unix)]
/// Parse the package manager's list of available updates into
/// (name, new version).
pub fn parse_updates(pm: &str, out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| match pm {
            // "name/suite version arch [upgradable from: old]"
            "apt" => {
                let (name, rest) = l.split_once('/')?;
                let ver = rest.split_whitespace().nth(1)?;
                (!name.contains(' ')).then(|| (name.to_string(), ver.to_string()))
            }
            // "name.arch  version  repo"
            "dnf" => {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.len() == 3 && f[0].contains('.'))
                    .then(|| (f[0].rsplit_once('.').map(|x| x.0).unwrap_or(f[0]).to_string(), f[1].to_string()))
            }
            // "v | Repository | Name | Current Version | Available Version | Arch"
            "zypper" => {
                let f: Vec<&str> = l.split('|').map(str::trim).collect();
                (f.len() >= 6 && f[0] == "v").then(|| (f[2].to_string(), f[4].to_string()))
            }
            // "name old -> new"
            "pacman" => {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.len() == 4 && f[2] == "->").then(|| (f[0].to_string(), f[3].to_string()))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules() {
        let m = parse_proc(
            "tc358743 40960 1 - Live 0x0\nbrcmfmac 327680 0 - Live 0x0\nsnd_usb_audio 300000 0 - Live 0x0\nloop 32768 2 - Live 0x0\n",
        );
        assert_eq!(m.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["brcmfmac", "loop", "snd_usb_audio", "tc358743"]);
        assert!(m[0].protected && m[3].protected && !m[1].protected);
        assert!(protected("bcm2835-codec"), "dashes count as underscores");
        assert!(valid_name("i2c-dev") && !valid_name("-r") && !valid_name("--remove") && !valid_name(""), "never an option to modprobe");
        assert!(protected("snd_soc_core") && protected("v4l2_async") && protected("brcmfmac_wcc"));
        assert!(!protected("snd_hda_codec_alc662") && !protected("snd_usb_audio") && !protected("sndfoo") && !protected("nfs"));
        assert!(!protected("mc_extra"), "whole-name entries don't match prefixes");
        assert!(valid_name("i2c_dev") && valid_name("8021q") && !valid_name("../x") && !valid_name("a b") && !valid_name(""));
        let t = persist_text(&parse_persist("# c\ni2c_dev\n\nloop\n"), "8021q", true);
        assert_eq!(parse_persist(&t), ["i2c_dev", "loop", "8021q"]);
        assert_eq!(parse_persist(&persist_text(&parse_persist(&t), "loop", false)), ["i2c_dev", "8021q"]);
    }

    #[test]
    fn packages() {
        assert_eq!(package_commands("apt", false).unwrap().1, "sudo apt-get install");
        assert_eq!(package_commands("apt", true).unwrap().0, "apt-get update && apt-get upgrade");
        assert_eq!(package_commands("zypper", false).unwrap().1, "sudo zypper install --no-recommends");
        assert!(package_commands("apk", true).is_none());
        let apt = "Listing...\ncurl/stable-security 8.14.1-2+deb13u1 arm64 [upgradable from: 8.14.1-2]\nlibc6/stable 2.41-12 arm64 [upgradable from: 2.41-11]\n";
        assert_eq!(parse_updates("apt", apt), [("curl".into(), "8.14.1-2+deb13u1".into()), ("libc6".into(), "2.41-12".into())]);
        let dnf = "Last metadata expiration check: 0:01:00 ago.\ncurl.x86_64  8.9.1-3.fc41  updates\n";
        assert_eq!(parse_updates("dnf", dnf), [("curl".into(), "8.9.1-3.fc41".into())]);
        assert_eq!(parse_updates("pacman", "curl 8.9.0-1 -> 8.9.1-1\n"), [("curl".into(), "8.9.1-1".into())]);
        // `zypper -q list-updates`: a table; the header and separator lines are not updates.
        let z = "S | Repository | Name | Current Version | Available Version | Arch\n--+-----\nv | Main | curl | 8.9.0-1.1 | 8.9.1-1.1 | x86_64\n";
        assert_eq!(parse_updates("zypper", z), [("curl".into(), "8.9.1-1.1".into())]);
    }
}
