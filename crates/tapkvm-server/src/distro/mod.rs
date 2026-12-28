//! Operating-system profiles (ROADMAP 3.7a, DECISIONS.md D69).
//!
//! A device is a board plus an operating system. What differs between
//! operating systems (package manager and package names, the network stack,
//! who provides swap, automatic updates, the init system) is described in
//! `distros/<id>/os.toml` (+ `packages`), embedded here, and matched against
//! `/etc/os-release`. The installer asks `tapkvm-server os env` and stops with a
//! clear message on an OS marked `supported = false` instead of half-installing.
//! Adding an OS = adding a directory (distros/README.md).

pub mod runtime;

use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../distros/"]
#[include = "*/os.toml"]
struct Files;

#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../distros/"]
#[include = "*/packages"]
struct PackageLists;

/// The packages that TapKVM needs on the system `id`, in its own names,
/// whatever their condition (`name @condition`). Empty for an unknown system.
pub fn packages(id: &str) -> Vec<&'static str> {
    static LISTS: OnceLock<std::collections::HashMap<String, String>> = OnceLock::new();
    let lists = LISTS.get_or_init(|| {
        let text = |p: &str| PackageLists::get(p).map(|f| String::from_utf8_lossy(&f.data).into_owned()).unwrap_or_default();
        all()
            .iter()
            .map(|o| (o.id.clone(), text(&format!("{}/packages", if o.packages.is_empty() { &o.id } else { &o.packages }))))
            .collect()
    });
    let text = lists.get(id).map(String::as_str).unwrap_or_default();
    text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().next()).collect()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Os {
    /// Must equal the directory name.
    pub id: String,
    pub name: String,
    /// `tested`, `packages-tested` or `from-docs`.
    pub status: String,
    pub supported: bool,
    /// Why not, and what would be needed (shown by the installer).
    #[serde(default)]
    pub missing: String,
    /// Directory whose `packages` file applies (empty = this one).
    #[serde(default)]
    pub packages: String,
    #[serde(default, rename = "match")]
    pub matcher: Match,
    pub system: System,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Match {
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub id_like: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct System {
    pub package_manager: String,
    /// Extra repositories the installer enables first (only the
    /// distribution's own, signed ones): `epel` on Enterprise Linux.
    #[serde(default)]
    pub extra_repos: Vec<String>,
    pub network: String,
    pub swap: String,
    pub auto_updates: String,
    pub init: String,
}

pub fn all() -> &'static [Os] {
    static ALL: OnceLock<Vec<Os>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<Os> = Files::iter()
            .map(|p| {
                let f = Files::get(&p).expect("embedded");
                toml::from_str(std::str::from_utf8(&f.data).expect("utf-8")).unwrap_or_else(|e| panic!("distros/{p}: {e}"))
            })
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    })
}

#[cfg(test)]
pub fn by_id(id: &str) -> Option<&'static Os> {
    all().iter().find(|o| o.id == id)
}

/// What identifies the OS.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// `ID=` from /etc/os-release.
    pub id: String,
    /// `ID_LIKE=` words.
    pub id_like: Vec<String>,
    pub pretty_name: String,
    /// Marker files (from every profile's `match.files`) that exist.
    pub files: Vec<String>,
}

impl Facts {
    pub fn parse(os_release: &str, files: Vec<String>) -> Self {
        let get = |k: &str| {
            os_release
                .lines()
                .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
                .map(|v| v.trim().trim_matches(['"', '\'']).to_string())
                .unwrap_or_default()
        };
        Facts {
            id: get("ID"),
            id_like: get("ID_LIKE").split_whitespace().map(String::from).collect(),
            pretty_name: get("PRETTY_NAME"),
            files,
        }
    }

    pub fn read() -> Self {
        let text =
            std::fs::read_to_string("/etc/os-release").or_else(|_| std::fs::read_to_string("/usr/lib/os-release")).unwrap_or_default();
        let files =
            all().iter().flat_map(|o| o.matcher.files.iter()).filter(|f| std::path::Path::new(f.as_str()).exists()).cloned().collect();
        Self::parse(&text, files)
    }
}

/// The profile for an OS, or `None` when nothing matches (the installer then
/// refuses and names the OS). A marker file beats `ID`, `ID` beats `ID_LIKE`:
/// Raspberry Pi OS 64-bit and Armbian both say `ID=debian`.
pub fn detect(f: &Facts) -> Option<&'static Os> {
    let by_file = all().iter().find(|o| o.matcher.files.iter().any(|x| f.files.contains(x)));
    let by_id = || all().iter().find(|o| o.matcher.ids.contains(&f.id));
    let by_like = || f.id_like.iter().find_map(|l| all().iter().find(|o| o.matcher.id_like.contains(l)));
    by_file.or_else(by_id).or_else(by_like)
}

pub fn current() -> Option<&'static Os> {
    static CUR: OnceLock<Option<&'static Os>> = OnceLock::new();
    *CUR.get_or_init(|| detect(&Facts::read()))
}

/// `KEY=value` lines for the installer (`tapkvm-server os env`).
pub fn env(f: &Facts, os: Option<&Os>) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', ""));
    let none = Os::default();
    let o = os.unwrap_or(&none);
    let missing = match os {
        Some(o) => o.missing.clone(),
        None => format!(
            "{} (ID={}) has no profile in distros/. TapKVM needs systemd, NetworkManager and GStreamer. See distros/README.md to add it.",
            if f.pretty_name.is_empty() { "This operating system" } else { &f.pretty_name },
            f.id
        ),
    };
    [
        ("TAPKVM_OS_ID", q(&o.id)),
        ("TAPKVM_OS_NAME", q(if os.is_some() { &o.name } else { &f.pretty_name })),
        ("TAPKVM_OS_STATUS", q(&o.status)),
        ("TAPKVM_OS_SUPPORTED", if os.is_some_and(|o| o.supported) { "1".into() } else { "0".into() }),
        ("TAPKVM_OS_MISSING", q(&missing)),
        ("TAPKVM_OS_PM", q(&o.system.package_manager)),
        ("TAPKVM_OS_PACKAGES", q(if o.packages.is_empty() { &o.id } else { &o.packages })),
        ("TAPKVM_OS_NETWORK", q(&o.system.network)),
        ("TAPKVM_OS_SWAP", q(&o.system.swap)),
        ("TAPKVM_OS_REPOS", q(&o.system.extra_repos.join(" "))),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={v}\n"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../distros");

    #[test]
    fn the_needed_packages_are_known_on_each_system() {
        for (id, p) in
            [("debian", "network-manager"), ("raspios", "gstreamer1.0-plugins-good"), ("ubuntu", "fail2ban"), ("fedora", "dnsmasq")]
        {
            assert!(packages(id).contains(&p), "{id}: {p}");
        }
        assert!(all().iter().filter(|o| o.supported).all(|o| packages(&o.id).len() > 10));
        assert!(packages("").is_empty() && packages("debian").iter().all(|p| !p.contains(['#', '@'])));
    }

    #[test]
    fn every_manifest_is_valid() {
        let dirs: Vec<String> =
            std::fs::read_dir(DIR).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().into_string().unwrap()).collect();
        assert_eq!(dirs.len(), all().len(), "every directory in distros/ has an os.toml");
        for o in all() {
            let id = &o.id;
            assert!(dirs.contains(id), "{id}: id must equal its directory");
            assert!(["tested", "packages-tested", "from-docs"].contains(&o.status.as_str()), "{id}: status");
            assert!(["apt", "dnf", "pacman", "zypper", "apk"].contains(&o.system.package_manager.as_str()), "{id}: package_manager");
            assert!(["networkmanager", "ifupdown", "systemd-networkd", "connman"].contains(&o.system.network.as_str()), "{id}: network");
            assert!(["systemd", "openrc"].contains(&o.system.init.as_str()), "{id}: init");
            assert!(o.system.extra_repos.iter().all(|r| r == "epel"), "{id}: extra_repos the installer knows: epel");
            assert_eq!(o.supported, o.missing.is_empty(), "{id}: unsupported needs `missing`, supported must not have it");
            if o.supported {
                // What the installer can actually do today.
                assert!(
                    ["apt", "dnf", "pacman"].contains(&o.system.package_manager.as_str()),
                    "{id}: installer has no {}",
                    o.system.package_manager
                );
                assert_eq!(o.system.init, "systemd", "{id}");
                let pk = if o.packages.is_empty() { id } else { &o.packages };
                let list = std::fs::read_to_string(format!("{DIR}/{pk}/packages"))
                    .unwrap_or_else(|_| panic!("{id}: distros/{pk}/packages missing"));
                let mut n = 0;
                let mut tools_listed = 0;
                for l in list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                    let mut w = l.split_whitespace();
                    let name = w.next().unwrap();
                    assert!(
                        name.chars().all(|c| c.is_ascii_alphanumeric() || "+.-_".contains(c)) && !name.starts_with('-'),
                        "{pk}/packages: {name:?}"
                    );
                    if let Some(c) = w.next() {
                        assert!(
                            ["@x86_64", "@rockchip", "@imx8", "@no-zram", "@security-tools", "@security-tools-debian"].contains(&c),
                            "{pk}/packages: unknown condition {c}"
                        );
                        // D121: the installer's list and the server agree on which tools an OS can have.
                        if c.starts_with("@security-tools") {
                            let tool = crate::netd_tools::TOOLS.iter().find(|t| crate::netd_tools::package(t) == name);
                            let tool = tool.unwrap_or_else(|| panic!("{pk}/packages: {name} is not one of the security tools"));
                            assert!(
                                crate::netd_tools::supported(tool, &o.system.package_manager)
                                    && (c == "@security-tools")
                                        == crate::netd_tools::supported_on(tool, &o.system.package_manager, "ubuntu"),
                                "{pk}/packages lists {name}, but the server says {} can't have it",
                                o.system.package_manager
                            );
                            tools_listed += 1;
                        }
                    }
                    assert!(w.next().is_none(), "{pk}/packages: {l:?}");
                    n += 1;
                }
                assert!(n >= 15, "{pk}/packages looks incomplete");
                let can_have =
                    crate::netd_tools::TOOLS.iter().filter(|t| crate::netd_tools::supported(t, &o.system.package_manager)).count();
                assert_eq!(
                    tools_listed, can_have,
                    "{pk}/packages: every security tool {} supports is listed (D121)",
                    o.system.package_manager
                );
            }
            assert!(!o.name.contains(['\'', '$', '`']) && !o.missing.contains(['\'', '$', '`']), "{id}: quoting");
        }
    }

    /// Wi-Fi and the setup hotspot need more than NetworkManager: the
    /// supplicant, NetworkManager's Wi-Fi plugin where it is a separate package
    /// (Fedora, EL), and dnsmasq for the hotspot's shared mode (`method=shared`,
    /// netd/nm.rs). They are only Recommends of NetworkManager on Debian, and
    /// the installer installs without Recommends (audit A1, A2).
    #[test]
    fn wifi_and_hotspot_packages_are_listed() {
        for o in all().iter().filter(|o| o.supported) {
            let pk = if o.packages.is_empty() { &o.id } else { &o.packages };
            let list = std::fs::read_to_string(format!("{DIR}/{pk}/packages")).unwrap();
            let names: Vec<&str> = list
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .filter_map(|l| l.split_whitespace().next())
                .collect();
            let need: &[&str] = match o.system.package_manager.as_str() {
                "apt" => &["network-manager", "wpasupplicant", "dnsmasq-base", "iw"],
                "dnf" => &["NetworkManager", "NetworkManager-wifi", "wpa_supplicant", "dnsmasq", "iw"],
                "pacman" => &["networkmanager", "wpa_supplicant", "dnsmasq", "iw"],
                pm => panic!("{}: no Wi-Fi package names for {pm}", o.id),
            };
            for n in need {
                assert!(names.contains(n), "{pk}/packages ({}): {n} is missing (Wi-Fi or the setup hotspot needs it)", o.id);
            }
        }
    }

    /// `fixtures/os-release` (+ `fixtures/files`: marker files present) must
    /// detect its own directory.
    #[test]
    fn fixtures_detect_their_own_os() {
        for o in all() {
            let text =
                std::fs::read_to_string(format!("{DIR}/{}/fixtures/os-release", o.id)).unwrap_or_else(|_| panic!("{}: fixture", o.id));
            let files = std::fs::read_to_string(format!("{DIR}/{}/fixtures/files", o.id)).unwrap_or_default();
            let f = Facts::parse(&text, files.lines().map(String::from).collect());
            assert_eq!(detect(&f).map(|d| d.id.as_str()), Some(o.id.as_str()), "{}", f.pretty_name);
        }
    }

    #[test]
    fn look_alikes_and_unknown_systems() {
        // Raspberry Pi OS 64-bit says ID=debian: the marker file decides.
        let f = Facts::parse("ID=debian\n", vec!["/etc/rpi-issue".into()]);
        assert_eq!(detect(&f).unwrap().id, "raspios");
        // Derivatives fall back through ID_LIKE.
        assert_eq!(detect(&Facts::parse("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", vec![])).unwrap().id, "ubuntu");
        // Enterprise Linux says ID_LIKE="… fedora" too: its own profile, not Fedora's.
        assert_eq!(detect(&Facts::parse("ID=rocky\nID_LIKE=\"rhel centos fedora\"\n", vec![])).unwrap().id, "el");
        assert_eq!(detect(&Facts::parse("ID=eurolinux\nID_LIKE=\"rhel fedora centos\"\n", vec![])).unwrap().id, "el");
        assert_eq!(detect(&Facts::parse("ID=nobara\nID_LIKE=fedora\n", vec![])).unwrap().id, "fedora");
        assert_eq!(detect(&Facts::parse("ID=endeavouros\nID_LIKE=arch\n", vec![])).unwrap().id, "arch");
        // D145: openSUSE is not supported from 1.0.15 (Leap, Tumbleweed, MicroOS and
        // derivatives): refused with the reason, not guessed at.
        for os in [
            "ID=opensuse-tumbleweed\nID_LIKE=\"opensuse suse\"\n",
            "ID=opensuse-leap\nID_LIKE=\"suse opensuse\"\n",
            "ID=opensuse-microos\nID_LIKE=\"suse opensuse opensuse-tumbleweed microos\"\n",
            "ID=sl-micro\n",
            "ID=geckolinux\nID_LIKE=\"suse opensuse\"\n",
        ] {
            let o = detect(&Facts::parse(os, vec![])).unwrap_or_else(|| panic!("{os}: no profile"));
            assert!(o.id == "opensuse" && !o.supported && o.missing.contains("1.0.15"), "{os}: {} {}", o.id, o.missing);
        }
        // Nothing known: no guess.
        let f = Facts::parse("ID=void\nPRETTY_NAME=\"Void Linux\"\n", vec![]);
        assert!(detect(&f).is_none());
        let e = env(&f, None);
        assert!(e.contains("TAPKVM_OS_SUPPORTED=0\n") && e.contains("Void Linux (ID=void) has no profile"), "{e}");
    }

    #[test]
    fn installer_variables() {
        let f = Facts::parse("ID=raspbian\n", vec![]);
        let e = env(&f, by_id("raspios"));
        assert!(
            e.contains("TAPKVM_OS_ID='raspios'\n") && e.contains("TAPKVM_OS_PM='apt'\n") && e.contains("TAPKVM_OS_PACKAGES='debian'\n")
        );
        assert!(e.contains("TAPKVM_OS_SUPPORTED=1\n"));
        let e = env(&f, by_id("alpine"));
        assert!(e.contains("TAPKVM_OS_SUPPORTED=0\n") && e.contains("OpenRC"));
        for l in e.lines() {
            let (k, v) = l.split_once('=').unwrap();
            assert!(k.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            assert!(v == "0" || v == "1" || (v.starts_with('\'') && v.ends_with('\'') && !v[1..v.len() - 1].contains('\'')), "{l}");
        }
    }
}
