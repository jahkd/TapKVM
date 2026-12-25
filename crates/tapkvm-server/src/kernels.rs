//! Does a newer kernel wait for a restart (D197)? One rule for needrestart's
//! answer, the Lynis check, the restart marker and the restart after updates.
//!
//! Raspberry Pi OS installs a kernel for each kind of processor side by side
//! (`-rpi-v6`, `-rpi-v7`, `-rpi-v8`, `-rpi-2712`). Only a kernel of the family
//! that runs can start on this board, so only that family is compared.

use crate::netd_tools::host;
use crate::system_updates::RestartNeed;

/// Marks of a distribution release or of the packaging, which are neither the
/// version nor the family: `deb13`, `fc44`, `el9_4`, `rc1`, `bpo`, `rpt`.
fn packaging(token: &str) -> bool {
    let numbered =
        |p: &str| token.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit() || b"_u".contains(&c)));
    matches!(token, "rpt" | "rpi" | "bpo") || ["deb", "fc", "el", "rc", "bpo"].iter().any(|p| numbered(p))
}

/// The number of a rebuild that the distribution counts in a word: `rpi7`, `arch1`, `zen1`.
fn rebuild(token: &str) -> Option<u32> {
    ["rpi", "arch", "zen", "hardened"].iter().find_map(|p| token.strip_prefix(p)?.parse().ok())
}

/// The version numbers of a kernel release and its family:
/// `6.12.47+rpt-rpi-v8` is `[6, 12, 47]` and `v8`.
pub fn parse(release: &str) -> (Vec<u32>, String) {
    let (mut version, mut family) = (vec![], vec![]);
    let mut before = "";
    for t in release.trim().split(['-', '+', '.']).filter(|t| !t.is_empty()) {
        if t == "2712" && before == "rpi" {
            // The Raspberry Pi 5: a name, not a version.
            family.push(t);
        } else if let Some(n) = t.parse().ok().or_else(|| rebuild(t)) {
            version.push(n);
        } else if !packaging(t) {
            family.push(t);
        }
        before = t;
    }
    (version, family.join("-"))
}

/// Is `other` a newer kernel that this board can start in place of `running`?
pub fn newer(running: &str, other: &str) -> bool {
    let ((rv, rf), (ov, of)) = (parse(running), parse(other));
    !rv.is_empty() && rf == of && ov > rv
}

fn read(p: &str) -> String {
    std::fs::read_to_string(host::path(p)).unwrap_or_default()
}

/// The release of the kernel that runs ("" when unknown).
pub fn running() -> String {
    read("/proc/sys/kernel/osrelease").trim().to_string()
}

/// The kernels with modules here. A folder that only holds what a removed
/// kernel left behind (built drivers in `updates/`) does not count.
fn installed() -> Vec<String> {
    let leftover = |d: &std::path::Path| {
        let mut n = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).peekable();
        n.peek().is_some() && !n.any(|f| f == "kernel" || f == "modules.dep")
    };
    let dirs = std::fs::read_dir(host::path("/lib/modules")).into_iter().flatten().flatten();
    dirs.filter(|e| !leftover(&e.path())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// The newest installed kernel of the running family, if it is not the one that runs.
pub fn newest_waiting() -> Option<String> {
    let run = running();
    installed().into_iter().filter(|k| newer(&run, k)).max_by_key(|k| parse(k).0)
}

/// The kernel that runs was removed or replaced: its modules are gone.
fn modules_gone() -> bool {
    let (run, dir) = (running(), host::path("/lib/modules"));
    !run.is_empty() && dir.is_dir() && !dir.join(run).exists()
}

/// Does a line of `reboot-required.pkgs` ask for a restart of this board? A
/// kernel package does only when it belongs to the running family.
fn package_counts(pkg: &str, run: &str) -> bool {
    let Some(release) = pkg.strip_prefix("linux-image-") else { return true };
    let release = release.strip_prefix("unsigned-").unwrap_or(release);
    let ((v, family), (rv, rf)) = (parse(release), parse(run));
    // The same version again is a rebuild under the same name.
    rv.is_empty() || (family == rf && (v.is_empty() || v >= rv))
}

/// Debian's marker, with the packages that asked for the restart.
fn marker() -> Option<String> {
    for d in ["/run", "/var/run"] {
        if !host::path(&format!("{d}/reboot-required")).exists() {
            continue;
        }
        let list = read(&format!("{d}/reboot-required.pkgs"));
        let mut pkgs: Vec<&str> = list.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        pkgs.sort_unstable();
        pkgs.dedup();
        if pkgs.is_empty() {
            return Some("the system asks for a restart".into());
        }
        let run = running();
        pkgs.retain(|p| package_counts(p, &run));
        if !pkgs.is_empty() {
            return Some(format!("updated: {}", pkgs.join(", ")));
        }
    }
    None
}

/// The marker or missing modules: the system no longer matches what runs.
pub fn marked() -> bool {
    marker().is_some() || modules_gone()
}

/// Is a restart of the device needed, and why?
pub fn restart_need() -> RestartNeed {
    let mut reasons: Vec<String> = marker().into_iter().collect();
    if modules_gone() {
        reasons.push(format!("the running kernel {} was replaced", running()));
    }
    if let Some(k) = newest_waiting() {
        reasons.push(format!("kernel {k} is installed, {} runs", running()));
    }
    RestartNeed { needed: !reasons.is_empty(), reasons }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};

    #[test]
    fn a_kernel_is_compared_within_its_own_family_only() {
        for (run, other) in [
            ("6.18.65+rpt-rpi-v6", "6.18.70+rpt-rpi-v8"),
            ("6.18.65+rpt-rpi-v7", "6.18.70+rpt-rpi-v7l"),
            ("6.18.65+rpt-rpi-v8", "6.18.70+rpt-rpi-2712"),
            ("6.18.65+rpt-rpi-2712", "6.18.70+rpt-rpi-v8"),
            ("6.6.31-v8+", "6.6.40-v8-16k+"),
            ("6.12.48+deb13-amd64", "6.12.57+deb13-cloud-amd64"),
            ("6.8.0-45-generic", "6.8.0-1020-raspi"),
            ("6.11.4-301.fc41.x86_64", "6.11.6-300.fc41.x86_64+debug"),
            ("6.6.58-1-lts", "6.11.5-arch1-1"),
            // Not newer: the same one, or an older one.
            ("6.18.65+rpt-rpi-v8", "6.18.65+rpt-rpi-v8"),
            ("6.18.65+rpt-rpi-v8", "6.12.75+rpt-rpi-v8"),
            ("", "6.18.70+rpt-rpi-v8"),
        ] {
            assert!(!newer(run, other), "{other} does not wait while {run} runs");
        }
        for (run, other) in [
            ("6.18.65+rpt-rpi-v6", "6.18.70+rpt-rpi-v6"),
            ("6.18.65+rpt-rpi-v7l", "6.18.70+rpt-rpi-v7l"),
            ("6.18.9+rpt-rpi-v8", "6.18.10+rpt-rpi-v8"),
            ("6.18.65+rpt-rpi-2712", "6.18.70+rpt-rpi-2712"),
            ("6.1.0-rpi6-rpi-v8", "6.1.0-rpi7-rpi-v8"),
            ("6.1.0-rpi7-rpi-v8", "6.6.62+rpt-rpi-v8"),
            ("6.1.0-9-amd64", "6.1.0-30-amd64"),
            ("6.1.0-30-arm64", "6.12.9+bpo-arm64"),
            ("6.12.48+deb13-amd64", "6.12.57+deb13-amd64"),
            ("6.8.0-45-generic", "6.8.0-47-generic"),
            ("6.11.4-301.fc41.x86_64", "6.12.0-200.fc42.x86_64"),
            ("5.14.0-427.el9.x86_64", "5.14.0-427.13.1.el9_4.x86_64"),
            ("6.11.5-arch1-1", "6.11.5-arch2-1"),
        ] {
            assert!(newer(run, other), "{other} waits while {run} runs");
        }
    }

    async fn need(name: &str, run: &str, modules: &[&str], pkgs: Option<&str>) -> RestartNeed {
        let (fk, _, root) = machine(name, Script::new());
        put(&root, "/proc/sys/kernel/osrelease", &format!("{run}\n"));
        for m in modules {
            std::fs::create_dir_all(root.join("lib/modules").join(m)).unwrap();
        }
        if let Some(p) = pkgs {
            put(&root, "/run/reboot-required", "*** System restart required ***\n");
            put(&root, "/run/reboot-required.pkgs", p);
        }
        host::with(fk, async { restart_need() }).await
    }

    /// The false message of a Raspberry Pi: v6, v7 and v8 kernels side by side.
    #[tokio::test]
    async fn another_family_never_asks_for_a_restart() {
        let v6 = "6.18.65+rpt-rpi-v6";
        assert!(!need("kr-other", v6, &[v6, "6.18.70+rpt-rpi-v7", "6.18.70+rpt-rpi-v8"], None).await.needed);
        let n = need("kr-own", v6, &[v6, "6.18.70+rpt-rpi-v6", "6.18.80+rpt-rpi-v8"], None).await;
        assert!(n.needed && n.reasons[0].contains("6.18.70+rpt-rpi-v6"), "{n:?}");
        let n = need("kr-gone", v6, &["6.18.70+rpt-rpi-v8"], None).await;
        assert!(n.needed && n.reasons[0].contains("replaced"), "{n:?}");
        assert!(!need("kr-none", "", &[], None).await.needed, "unknown is no reason");
    }

    #[tokio::test]
    async fn the_marker_counts_only_for_this_board() {
        let v8 = "6.18.65+rpt-rpi-v8";
        let other = "linux-image-6.18.70+rpt-rpi-v6\nlinux-image-6.18.70+rpt-rpi-2712\n";
        assert!(!need("km-other", v8, &[v8], Some(other)).await.needed, "kernels of other boards");
        let n = need("km-own", v8, &[v8], Some("linux-image-6.18.70+rpt-rpi-v6\nlinux-image-6.18.70+rpt-rpi-v8\n")).await;
        assert_eq!(n.reasons, ["updated: linux-image-6.18.70+rpt-rpi-v8"]);
        assert!(need("km-lib", v8, &[v8], Some("linux-image-6.18.70+rpt-rpi-v6\nlibc6\nlibc6\n")).await.reasons[0].ends_with("libc6"));
        assert!(need("km-rebuild", v8, &[v8], Some("linux-image-6.18.65+rpt-rpi-v8\n")).await.needed, "the same name, built again");
        assert!(!need("km-old", v8, &[v8], Some("linux-image-6.12.75+rpt-rpi-v8\n")).await.needed, "an older one was changed");
        assert!(need("km-empty", v8, &[v8], Some("")).await.needed, "no list: the marker decides");
    }

    #[tokio::test]
    async fn drivers_left_by_a_removed_kernel_are_no_kernel() {
        let (fk, _, root) = machine("kr-left", Script::new());
        put(&root, "/proc/sys/kernel/osrelease", "6.12.48+deb13-amd64\n");
        put(&root, "/lib/modules/6.12.48+deb13-amd64/modules.dep", "");
        put(&root, "/lib/modules/6.12.57+deb13-amd64/updates/dkms/x.ko", "");
        host::with(fk.clone(), async { assert_eq!(newest_waiting(), None) }).await;
        put(&root, "/lib/modules/6.12.57+deb13-amd64/modules.dep", "");
        host::with(fk, async { assert_eq!(newest_waiting().as_deref(), Some("6.12.57+deb13-amd64")) }).await;
    }
}
