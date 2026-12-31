//! Static consistency checks between code, GUI and docs. Cheap, and they catch
//! the drift that review misses: a GUI element id typo, an undocumented route,
//! a config key missing from the example file, a dangling D-number.

use std::collections::BTreeSet;

const API_RS: &str = concat!(
    include_str!("../api/mod.rs"),
    include_str!("../api/public.rs"),
    include_str!("../api/sessions.rs"),
    include_str!("../api/status.rs"),
    include_str!("../api/users.rs"),
    include_str!("../api/logs.rs"),
    include_str!("../api/settings.rs"),
    include_str!("../api/hardware.rs"),
    include_str!("../api/compliance.rs"),
    include_str!("../api/system.rs"),
    include_str!("../api/firewall.rs"),
    include_str!("../api/update.rs"),
    include_str!("../api/ops.rs"),
);
const PORTAL_RS: &str = include_str!("../portal.rs");
const PROTOCOL_MD: &str = include_str!("../../../../docs/PROTOCOL.md");
const DECISIONS_MD: &str = include_str!("../../../../docs/DECISIONS.md");
const EXAMPLE_TOML: &str = include_str!("../../../../deploy/config.example.toml");

/// `.route("/path", …)` strings in a source file.
fn routes(src: &str) -> Vec<String> {
    src.split(".route(\"").skip(1).map(|p| p.chars().take_while(|c| *c != '"').collect()).collect()
}

#[test]
fn every_route_is_documented_in_protocol_md() {
    let mut missing = vec![];
    for r in routes(API_RS).into_iter().chain(routes(PORTAL_RS)) {
        let parts: Vec<&str> = r.split('/').filter(|p| !p.is_empty() && !p.starts_with('{')).collect();
        let (first, last) = (parts.iter().take(2).copied().collect::<Vec<_>>().join("/"), parts.last().copied().unwrap_or(""));
        let documented = PROTOCOL_MD.lines().any(|l| l.contains(&format!("/{first}")) && l.contains(last));
        if !documented {
            missing.push(r);
        }
    }
    assert!(missing.is_empty(), "routes not mentioned in docs/PROTOCOL.md: {missing:?}");
}

#[test]
fn every_decision_cited_in_code_exists() {
    // Every source file, wherever it lives (files move; a fixed list goes stale).
    fn collect(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "tests") {
                    collect(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    let mut src = vec![];
    collect(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut src);
    assert!(src.len() > 60, "found the source tree");
    let mut cited = BTreeSet::new();
    for s in &src {
        for (i, _) in s.match_indices('D') {
            let part = &s[i + 1..];
            let n: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            // "D44", not the D in "0x0D80" or "HD30".
            let prev_ok = !s[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_ok && (1..=3).contains(&n.len()) && part[n.len()..].starts_with([')', ',', ' ', '.', ';', ':']) {
                cited.insert(n.parse::<u32>().unwrap());
            }
        }
    }
    let missing: Vec<_> = cited.iter().filter(|n| !DECISIONS_MD.contains(&format!("## D{n} "))).collect();
    assert!(missing.is_empty(), "decisions cited in code but missing from DECISIONS.md: {missing:?}");
}

#[test]
fn example_config_documents_every_key() {
    let def = toml::to_string(&crate::config::Config::default()).unwrap();
    let keys: Vec<&str> = def.lines().filter_map(|l| l.split_once(" = ").map(|(k, _)| k.trim())).collect();
    let missing: Vec<_> = keys.iter().filter(|k| !EXAMPLE_TOML.contains(&format!("{k} ="))).collect();
    assert!(missing.is_empty(), "deploy/config.example.toml lacks keys: {missing:?}");
}

/// Every server ↔ netd message survives a JSON round trip, and the `cmd`
/// names are unique (a typo would silently route to the wrong handler).
#[test]
fn netd_protocol_round_trips() {
    use crate::netctl::NetdRequest as N;
    let all = vec![
        N::Status,
        N::Scan,
        N::Connect { ssid: "a\"b".into(), password: Some("p w".into()), hidden: true },
        N::SetHotspot { password: Some("new pass".into()), ssid: None, reset_ssid: true },
        N::Forget { ssid: "x".into() },
        N::SetClock { unix_ms: 1_800_000_000_123, source: "https (2 sources)".into() },
        N::NtpRefresh { extra: vec!["ntp.lan".into()], sync: true },
        N::HidGadget {
            enable: true,
            mouse: "absolute".into(),
            speed: crate::netd_kvm::UsbSpeed::High,
            bus_powered: true,
            max_ma: 500,
            media: true,
            computer: true,
        },
        N::MediaSet { image: Some("debian 13.iso".into()), cdrom: true, read_only: true },
        N::GpioPulse { chip: "gpiochip0".into(), line: 17, active_low: true, ms: 300 },
        N::GpioRead { chip: "gpiochip0".into(), line: 22, active_low: false, bias: "pull-down".into() },
        N::GpioList,
        N::FirewallApply {
            enabled: true,
            plan: crate::firewall::Plan {
                auto: vec![crate::firewall::Rule {
                    port: 443,
                    proto: "tcp".into(),
                    from: String::new(),
                    note: "Admin page and apps".into(),
                }],
                custom: vec![crate::firewall::Rule { port: 9000, proto: "udp".into(), from: "192.168.1.0/24".into(), note: "x".into() }],
                ..Default::default()
            },
            confirm_secs: 60,
        },
        N::FirewallConfirm,
        N::UsbList,
        N::LynisReport { id: None },
        N::LynisUpdate,
        N::HardeningReapply { ids: vec![] },
        N::HealthProbe,
        N::DiskReadTest { from: 0 },
        N::DeviceDigest,
        N::RtcWrite { device: "rtc0".into() },
        N::FirewallOthers { ports: vec![(443, "tcp".into())] },
        N::FirewallOthersOpen { ports: vec![] },
        N::LynisDelete { id: 1 },
        N::PackageUpdates { refresh: false },
        N::SystemUpdatesCheck,
        N::SystemUpdatesStart,
        N::SystemUpdatesStatus,
        N::SystemUpdatesLog { id: Some(1_767_000_000) },
        N::SecurityUpdatesStatus,
        N::RestartNeed,
        N::RebootDuringUpdates,
        N::UsbAdd { uuid: "ABCD-1234".into() },
        N::UsbRemove { id: "abcd1234".into() },
        N::StorageDir { path: "/mnt/tapkvmusb/abcd1234/tapkvm/backups".into() },
        N::FirewallStatus,
        N::SerialGrant { port: "/dev/ttyUSB0".into() },
        N::BackupToDir { db_snapshot: "/run/x.db".into(), dir: "/media/usb".into(), keep: 7, kind: "manual".into() },
        N::BackupFetch { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into() },
        N::BackupList { dir: "/media/usb".into() },
        N::BackupDelete { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into() },
        N::BackupRestoreFile { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into(), passphrase: None },
        N::BackupRecovery { passphrase: None },
        N::RestoreApply { token: "t".into(), identity: "keep".into() },
        N::Restore { size: 5, passphrase: None },
        N::BackupUpload { size: 5, dir: "/media/usb".into() },
        N::UpdateApply { size: 9, db_snapshot: "/run/tapkvm/update.db".into(), allow_downgrade: true },
        N::UpdateStatus,
        N::UpdatePackageRecord,
        N::UpdateRollback,
        N::Diagnostics { extra: None },
        N::Download { path: "/etc/hostname".into() },
        N::Upload { path: "/tmp/x".into(), size: 3, overwrite: false },
    ];
    let mut cmds = BTreeSet::new();
    for r in &all {
        let j = serde_json::to_string(r).unwrap();
        let back: N = serde_json::from_str(&j).unwrap();
        assert_eq!(format!("{back:?}"), format!("{r:?}"), "{j}");
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert!(cmds.insert(v["cmd"].as_str().unwrap().to_string()), "duplicate cmd {j}");
    }
    assert!(serde_json::from_str::<N>(r#"{"cmd":"rm_rf"}"#).is_err(), "unknown commands are rejected");
}

/// The service account has one name everywhere (D85): the server's constant,
/// the systemd unit, the installer and the udev rule for the USB gadget.
#[test]
fn the_service_account_has_one_name() {
    let name = crate::config::SERVICE_USER;
    let unit = include_str!("../../../../deploy/tapkvm-server.service");
    assert!(unit.contains(&format!("User={name}\nGroup={name}\n")), "deploy/tapkvm-server.service");
    let lib = include_str!("../../../../scripts/install/lib.sh");
    assert!(lib.contains(&format!("\nTAPKVM_USER={name}\n")), "scripts/install/lib.sh");
    let boot = include_str!("../../../../scripts/install/30-boot-config.sh");
    assert!(boot.contains(&format!("GROUP=\"{name}\"")), "udev rule in 30-boot-config.sh");
    // The installer never names the account literally outside lib.sh.
    for (file, text) in [
        ("60-files.sh", include_str!("../../../../scripts/install/60-files.sh")),
        ("70-init.sh", include_str!("../../../../scripts/install/70-init.sh")),
    ] {
        assert!(
            !text.contains("tapkvm:tapkvm") && !text.contains("-o tapkvm ") && !text.contains("--gid tapkvm "),
            "{file} still names the old account"
        );
    }
}

// ------------------------------------------- portal audit, part A (section 14)

/// 1.0.15: a browser or viewer that stops reading must not hold its task:
/// in the terminal a stuck send also kept the 5-second sign-out and idle
/// checks from running, so a root shell stayed open past them. Every
/// WebSocket send in these handlers goes through `ws_send` (time limit).
#[test]
fn websocket_sends_have_a_time_limit() {
    for (name, src) in [
        ("stream.rs", include_str!("../stream.rs")),
        ("terminal.rs", include_str!("../terminal.rs")),
        ("console.rs", include_str!("../console.rs")),
    ] {
        for (i, l) in src.lines().enumerate() {
            let code = l.split("//").next().unwrap();
            if code.contains("tx.send(") && !code.contains("SEND_LIMIT") {
                panic!("{name}:{}: a WebSocket send without a time limit (use crate::ws_send): {}", i + 1, l.trim());
            }
        }
    }
}

/// D105: nothing generated goes into the project folder. Scripts name build,
/// toolchain, tool, dev-server and log folders through scripts/paths.sh, and a
/// script that uses those variables loads it (directly or via rust-env.sh).
#[test]
fn scripts_keep_generated_files_out_of_the_project() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    // These four deal with the old in-project layout on purpose.
    let allowed = ["paths.sh", "cache-migrate.sh", "clean-stale.sh", "doctor.sh"];
    let old = [
        "\".rust",
        " .rust/",
        "-x .rust",
        ".dev/",
        "mkdir -p logs",
        "\"logs/",
        "LOG=\"logs",
        "target/debug/",
        ".cache/cargo",
        "mkdir -p tools",
        "TDIR=target",
    ];
    let vars = ["$TAPKVM_CACHE", "$TAPKVM_LOGS", "$TAPKVM_DEV", "$TAPKVM_TOOLS", "$CARGO_TARGET_DIR"];
    let mut bad = Vec::new();
    let mut files = Vec::new();
    for dir in ["scripts", "scripts/device", "scripts/install", "scripts/preflight", ".githooks"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            if e.path().is_file() {
                files.push(e.path());
            }
        }
    }
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let Ok(s) = std::fs::read_to_string(&p) else { continue };
        if !allowed.contains(&name.as_str()) {
            for o in old {
                if s.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(o)) {
                    bad.push(format!("{name}: names the in-project folder {o:?}"));
                }
            }
        }
        let uses = vars.iter().any(|v| s.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(v)));
        let loads = s.contains("paths.sh") || s.contains("rust-env.sh");
        // Scripts copied to a device (install, preflight) never build; skip them.
        let device_side = p.parent().is_some_and(|d| d.ends_with("install") || d.ends_with("preflight"));
        if uses && !loads && !device_side && name != "paths.sh" {
            bad.push(format!("{name}: uses the cache variables without loading scripts/paths.sh"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// D142: the distributions tested in containers (scripts/lib/distro-images.txt)
/// are real, supported OS profiles whose status says at least
/// `packages-tested`; every supported profile with a public container image is
/// in the list; and docs/PLATFORMS.md names every image.
#[test]
fn tested_distributions_match_the_os_profiles_and_the_docs() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let list = std::fs::read_to_string(root.join("scripts/lib/distro-images.txt")).unwrap();
    let platforms = std::fs::read_to_string(root.join("docs/PLATFORMS.md")).unwrap();
    let mut listed = BTreeSet::new();
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(f.len(), 3, "image, profile, package: {line}");
        let (image, profile, kind) = (f[0], f[1], f[2]);
        assert!(["deb", "rpm", "pkg"].contains(&kind), "{line}");
        let os = std::fs::read_to_string(root.join("distros").join(profile).join("os.toml"))
            .unwrap_or_else(|_| panic!("{image}: no distros/{profile}/os.toml"));
        assert!(os.contains("supported = true"), "{image}: distros/{profile} is not supported");
        // test-distros proves the package step on these images (distros/README.md step 5).
        let status = os.lines().find_map(|l| l.strip_prefix("status = ")).unwrap_or_default().trim_matches('"');
        assert!(
            ["packages-tested", "tested"].contains(&status),
            "{image}: distros/{profile}/os.toml says status = \"{status}\", but scripts/test-distros.sh tests its packages: packages-tested"
        );
        let pm = os.lines().find_map(|l| l.strip_prefix("package_manager = ")).unwrap_or_default().trim_matches('"');
        let want = match pm {
            "apt" => "deb",
            "dnf" => "rpm",
            _ => "pkg",
        };
        assert_eq!(kind, want, "{image}: {profile} uses {pm}");
        assert!(platforms.contains(&format!("`{image}`")), "docs/PLATFORMS.md doesn't name {image}");
        listed.insert(profile.to_string());
    }
    // Supported profiles without a public container image of their own.
    let no_image = ["raspios", "armbian"];
    for e in std::fs::read_dir(root.join("distros")).unwrap().flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let Ok(os) = std::fs::read_to_string(e.path().join("os.toml")) else { continue };
        if os.contains("supported = true") && !no_image.contains(&id.as_str()) {
            assert!(listed.contains(&id), "distros/{id} is supported but not tested in a container (scripts/lib/distro-images.txt)");
        }
    }
}

/// The scripts the server package ships (scripts/ and deploy/, via `cargo
/// xtask release-tree`) run `awk`: the installer, its steps, the preflight
/// checks and the uninstaller. The installer brings it itself, but anything run
/// later must find it too, so the server .deb and .rpm depend on it (a bare
/// container image had none, found by test-distros).
#[test]
fn packaged_scripts_that_run_awk_get_it_from_the_package() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut files = vec![];
    for d in ["scripts", "deploy"] {
        walk(&root.join(d), &mut files);
    }
    let runs_awk = |text: &str| {
        text.lines().map(str::trim_start).filter(|l| !l.starts_with('#')).any(|l| {
            l.match_indices("awk").any(|(i, _)| {
                let before = l[..i].chars().last();
                let after = l[i + 3..].chars().next();
                before.is_none_or(|c| " \t|;(&`$".contains(c)) && after.is_some_and(|c| c == ' ' || c == '\'')
            })
        })
    };
    let users: Vec<String> = files
        .iter()
        .filter(|f| std::fs::read_to_string(f).is_ok_and(|t| runs_awk(&t)))
        .map(|f| f.strip_prefix(root).unwrap_or(f).display().to_string())
        .collect();
    assert!(users.iter().any(|f| f.ends_with("install/lib.sh")), "the scanner found no awk in scripts/install/lib.sh: it broke");
    let deb = std::fs::read_to_string(root.join("packaging/deb/tapkvm-server/control.in")).unwrap();
    let depends = deb.lines().find_map(|l| l.strip_prefix("Depends:")).unwrap_or_default();
    assert!(
        depends.split(',').any(|d| d.split('|').map(str::trim).any(|a| ["mawk", "gawk", "original-awk"].contains(&a))),
        "packaging/deb/tapkvm-server/control.in: Depends has no awk ({depends}), but these shipped files run it: {users:?}"
    );
    let rpm = std::fs::read_to_string(root.join("packaging/rpm/tapkvm-server.spec.in")).unwrap();
    let requires = rpm.lines().find_map(|l| l.strip_prefix("Requires:")).unwrap_or_default();
    assert!(
        requires.split(',').map(str::trim).any(|r| r == "gawk" || r == "/usr/bin/awk"),
        "packaging/rpm/tapkvm-server.spec.in: Requires has no awk ({}), but these shipped files run it: {users:?}",
        requires.trim()
    );
}

/// The default-password check (netd_compliance) runs `perl`: every package
/// list installs it, except on apt systems where perl-base is Essential and
/// always there. Arch's minimal image has no perl (found by test-distros, D142).
#[test]
fn every_package_list_brings_perl() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    for e in std::fs::read_dir(root.join("distros")).unwrap().flatten() {
        let Ok(list) = std::fs::read_to_string(e.path().join("packages")) else { continue };
        let os = std::fs::read_to_string(e.path().join("os.toml")).unwrap();
        if os.contains("package_manager = \"apt\"") {
            continue;
        }
        let names: Vec<&str> = list.lines().filter_map(|l| l.split_whitespace().next()).filter(|w| !w.starts_with('#')).collect();
        assert!(names.contains(&"perl"), "distros/{}/packages doesn't install perl", e.file_name().to_string_lossy());
    }
}

/// D142 accepted risks: recordings on a disk that wears out ask instead of being
/// refused, so neither the code nor the docs keep the old escape hatch or the
/// old "never on the SD card" rule.
#[test]
fn recordings_on_the_system_disk_are_a_question_everywhere() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut bad = vec![];
    for rel in [
        "crates/tapkvm-server/src/recording.rs",
        "portal/src",
        "docs/USER-GUIDE.md",
        "docs/OPERATIONS.md",
        "docs/PROTOCOL.md",
        "docs/SETUP.md",
        "docs/DECISIONS.md",
        "README.md",
        "deploy/tapkvm-server.service",
    ] {
        let text = if rel == "portal/src" {
            super::portal_src::all()
        } else {
            std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
        };
        for old in [
            "TAPKVM_RECORD_ALLOW_ROOTFS",
            "refuses the SD card",
            "never on the SD card",
            "Never on the SD card",
            "never an SD card",
            "refuses recordings",
            "never written to the SD card",
            "recordings are refused there",
        ] {
            if text.contains(old) {
                bad.push(format!("{rel}: {old}"));
            }
        }
    }
    assert!(bad.is_empty(), "the old hard rule is still stated: {bad:#?}");
}

/// The body of the function `name` (JavaScript or Rust) in `src` (brace matching).
pub(crate) fn js_fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src
        .find(&format!("function {name}("))
        .or_else(|| src.find(&format!("fn {name}(")))
        .or_else(|| src.find(&format!("fn {name}<")))
        .unwrap_or_else(|| panic!("function {name} not found"));
    // After the parameter list (which may hold `{ … }` itself).
    let params = start + src[start..].find('(').unwrap();
    let mut close = params;
    let mut parens = 0;
    for (i, ch) in src[params..].char_indices() {
        match ch {
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens == 0 {
                    close = params + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let open = close + src[close..].find('{').unwrap();
    let mut depth = 0;
    for (i, ch) in src[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open..=open + i];
                }
            }
            _ => {}
        }
    }
    panic!("function {name} not closed")
}

/// Item 4: the recordings page reaches its folder (maybe a dead share) only
/// through `fsprobe`, never with a direct file-system call in the handler.
#[test]
fn folder_calls_in_request_handlers_have_a_deadline() {
    let ops = include_str!("../api/ops.rs");
    let body = js_fn_body(ops, "recording_status");
    assert!(body.contains("crate::fsprobe::run("), "{body}");
    for direct in ["std::fs::", "read_dir(", "metadata("] {
        assert!(!body.contains(direct), "recording_status calls {direct} directly");
    }
    let start = js_fn_body(ops, "recording_start");
    assert!(!start.contains("crate::recording::check_dir(std::path::Path::new(d))"), "check_dir through fsprobe");
    let prep = js_fn_body(include_str!("../api/hardware.rs"), "prepare_storage_dir");
    assert!(prep.contains("crate::fsprobe::run_change(") && !prep.contains("return std::fs::create_dir_all"), "{prep}");
}

/// Item 7: systemd waits for the helper's save on a system stop longer than
/// that save may take (state check, journal copy, sync), or the save is cut off.
#[test]
fn the_helper_unit_waits_for_its_save() {
    let unit = include_str!("../../../../deploy/tapkvm-netd.service");
    let stop: u64 = unit
        .lines()
        .find_map(|l| l.trim().strip_prefix("TimeoutStopSec="))
        .expect("deploy/tapkvm-netd.service sets TimeoutStopSec")
        .trim()
        .trim_end_matches('s')
        .parse()
        .unwrap();
    let save = crate::netd::shutdown::STATE_TIMEOUT + crate::netd::shutdown::JOURNAL_TIMEOUT + crate::netd::shutdown::SYNC_TIMEOUT;
    assert!(stop > save, "TimeoutStopSec={stop} must be above the save's {save} s");
}

/// The visible text of an HTML fragment (tags dropped, entities for the
/// common characters decoded, spaces collapsed).
pub(crate) fn visible_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&times;", "×");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// P-B3: Run now on a restart job asks first in the page's own dialog, like
/// System → Maintenance → Reboot, and the jobs list says which jobs restart.
#[test]
fn run_now_on_a_restart_job_asks_first() {
    let (app, _rx) = super::test_app();
    for j in crate::jobs::JOBS {
        let v = crate::jobs::view(&app, j);
        assert_eq!(v["reboot"] == true, ["reboot_daily", "reboot_weekly"].contains(&j.id), "{}", j.id);
    }
}

/// D145: openSUSE is not supported from 1.0.15. Nothing installs, tests or
/// runs zypper any more: only the profile that refuses openSUSE names it.
#[test]
fn opensuse_is_gone_except_its_refusal() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut files = vec![];
    for d in ["crates/tapkvm-server/src", "crates/tapkvm-client/src", "scripts", "packaging", "deploy", "distros", ".github"] {
        walk(&root.join(d), &mut files);
    }
    let me = root.join("crates/tapkvm-server/src/tests/consistency.rs");
    let mut bad = vec![];
    for f in files {
        // The refusal itself, and the detection tests that check it.
        // (Documents may say that it is not supported.)
        if f == me
            || f.starts_with(root.join("distros/opensuse"))
            || f == root.join("crates/tapkvm-server/src/distro/mod.rs")
            || f.extension().is_some_and(|e| e == "md")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let lower = text.to_lowercase();
        for word in ["zypper", "opensuse", "tumbleweed"] {
            if lower.contains(word) {
                bad.push(format!("{} names {word}", f.strip_prefix(root).unwrap().display()));
            }
        }
    }
    assert!(bad.is_empty(), "openSUSE left in:\n{}", bad.join("\n"));
    assert!(!root.join("distros/opensuse-microos").exists() && !root.join("distros/opensuse/packages").exists());
}
