//! The package record after an update package (D224), with a scripted system and a key made
//! for the test. The real apt and dnf: scripts/test-package-record.sh.

use super::*;
use crate::netd_tools::host::{Fake, script::*, with};
use sha2::Digest;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const DEB: &str = "tapkvm-server_9.9.9_amd64.deb";
const RPM: &str = "tapkvm-server-9.9.9-1.x86_64.rpm";

/// A device with TapKVM `program`, whose package manager has `had` on record until an
/// installation works. `state`: the two words of dpkg.
struct Box_ {
    fk: Fake,
    s: Arc<Script>,
    root: PathBuf,
    release: PathBuf,
}

fn device(name: &str, rpm: bool, had: &str, state: &str, installs: Result<(), &'static str>) -> Box_ {
    let installed = Arc::new(AtomicBool::new(false));
    let (a, b) = (installed.clone(), installed.clone());
    let (had_deb, had_rpm) = (format!("{state} {had} amd64"), format!("{had} 1 x86_64\n"));
    let change = move |_: &[&str]| match installs {
        Ok(()) => {
            b.store(true, Ordering::SeqCst);
            Ok("done".to_string())
        }
        Err(e) => Err(e.to_string()),
    };
    let s = Script::new()
        .on("systemctl list-units", Ok(""))
        .on("/usr/local/bin/tapkvm-server --version", Ok("tapkvm-server 9.9.9\n"))
        .on("/usr/bin/tapkvm-server --version", Ok("tapkvm-server 9.9.9\n"))
        .on("rpm -q --quiet", if rpm { Ok("") } else { Err("not installed") })
        .on_fn("dpkg-query -W", {
            let a = a.clone();
            move |_| Ok(if a.load(Ordering::SeqCst) { "install installed 9.9.9 amd64".into() } else { had_deb.clone() })
        })
        .on_fn("rpm -q --qf", move |_| Ok(if a.load(Ordering::SeqCst) { "9.9.9 1 x86_64\n".into() } else { had_rpm.clone() }))
        .on("dpkg-deb -W", Ok("tapkvm-server 9.9.9 amd64"))
        .on("rpm -qp", Ok("tapkvm-server 9.9.9-1 x86_64"))
        .on_fn("env ", change);
    let (mut fk, s, root) = machine(name, s);
    if rpm {
        fk.pm = "dnf";
        std::fs::create_dir_all(root.join("var/lib/rpm")).unwrap();
        put(&root, "/usr/bin/dnf", "");
    } else {
        put(&root, "/var/lib/dpkg/info/tapkvm-server.list", "");
    }
    put(&root, "/usr/bin/tapkvm-server", "the package's program");
    put(&root, PROGRAM, "the update's program");
    // The release, signed with a key that this device trusts.
    let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
    put(&root, "/etc/tapkvm/update-keys/k.pub", &hex::encode(key.public()));
    let release = root.join("release");
    let sums: String = [DEB, RPM]
        .iter()
        .map(|f| {
            put(&root, &format!("/release/{f}"), &format!("bytes of {f}"));
            format!("{}  {f}\n", hex::encode(sha2::Sha256::digest(format!("bytes of {f}"))))
        })
        .collect();
    put(&root, "/release/SHA256SUMS", &sums);
    put(&root, "/release/SHA256SUMS.sig", &hex::encode(key.sign(sums.as_bytes())));
    Box_ { fk, s, root, release }
}

impl Box_ {
    async fn sync(&self) -> Result<Option<(String, String)>> {
        with(self.fk.clone(), sync("", Some(&self.release))).await
    }
    async fn status(&self) -> Value {
        with(self.fk.clone(), async { status("9.9.9") }).await
    }
    fn changes(&self) -> Vec<String> {
        let c = self.s.calls();
        c.iter().filter_map(|c| c.split_once("LC_ALL=C ").map(|(_, c)| c.replace(&*self.root.to_string_lossy(), ""))).collect()
    }
    fn linked(&self) -> bool {
        std::fs::read_link(self.root.join(&PROGRAM[1..])).is_ok_and(|l| l == Path::new(PACKAGED))
    }
}

#[tokio::test]
async fn apt_gets_the_version_that_an_update_package_installed() {
    let b = device("rec-deb", false, "9.9.8", "install installed", Ok(()));
    let before = b.status().await;
    assert_eq!(
        (before["manager"].as_str(), before["version"].as_str(), before["in_step"].as_bool()),
        (Some("apt"), Some("9.9.8"), Some(false))
    );
    assert_eq!(b.sync().await.unwrap(), Some(("9.9.8".into(), "9.9.9".into())));
    let c = b.changes();
    assert_eq!(c.len(), 1, "{c:?}");
    assert!(c[0].starts_with("apt-get install -y --no-remove ") && c[0].ends_with(&format!("/checked-{DEB}")), "{c:?}");
    assert!(!c[0].contains("downgrade") && !c[0].contains("change-held"), "{c:?}");
    assert!(b.linked(), "the next upgrade by apt must have effect");
    let after = b.status().await;
    assert_eq!((after["in_step"].as_bool(), after["note"].as_str(), after["running"].as_bool()), (Some(true), Some(""), Some(false)));
    assert!(!b.root.join("opt/tapkvm/package-record").exists(), "the download stays on the disk");
    // Again: nothing to do.
    assert_eq!(b.sync().await.unwrap(), None);
    assert_eq!(b.changes().len(), 1);
}

#[tokio::test]
async fn dnf_gets_it_too_and_an_older_version_is_a_downgrade() {
    for (had, verb) in
        [("9.9.8", "dnf -y --setopt=*.skip_if_unavailable=1 upgrade "), ("9.9.10", "dnf -y --setopt=*.skip_if_unavailable=1 downgrade ")]
    {
        let b = device(&format!("rec-rpm-{had}"), true, had, "", Ok(()));
        assert_eq!(b.sync().await.unwrap(), Some((had.into(), "9.9.9".into())));
        let c = b.changes();
        assert!(c.len() == 1 && c[0].starts_with(verb) && c[0].ends_with(&format!("/checked-{RPM}")), "{c:?}");
        assert!(b.linked());
    }
    let b = device("rec-yum", true, "9.9.8", "", Ok(()));
    std::fs::remove_file(b.root.join("usr/bin/dnf")).unwrap();
    b.sync().await.unwrap();
    assert!(b.changes()[0].starts_with("yum -y --setopt=*.skip_if_unavailable=1 localupdate "), "{:?}", b.changes());
    let b = device("rec-deb-back", false, "9.9.10", "install installed", Ok(()));
    b.sync().await.unwrap();
    assert!(b.changes()[0].contains(" --allow-downgrades "), "{:?}", b.changes());
}

#[tokio::test]
async fn an_installation_that_stopped_in_the_middle_is_repaired() {
    let b = device("rec-half", false, "9.9.9", "install half-configured", Ok(()));
    assert_eq!(b.status().await["in_step"], false);
    b.sync().await.unwrap();
    let c = b.changes();
    assert!(c[0] == "dpkg --configure -a" && c[1].contains(" --reinstall "), "{c:?}");
    let b = device("rec-half-rpm", true, "9.9.8 1 x86_64\n9.9.9", "", Ok(()));
    assert_eq!(b.status().await["in_step"], false);
    b.sync().await.unwrap();
    assert!(b.changes()[0].starts_with("rpm -U --replacepkgs "), "{:?}", b.changes());
}

/// Nothing reaches the package manager unless a trusted key signed it, and what stopped it
/// is on the page.
#[tokio::test]
async fn a_package_that_is_not_right_is_never_installed() {
    let cases: [(&str, &str, &str, &str); 4] = [
        ("changed", DEB, "other bytes", "does not match its checksum"),
        ("sums", SUMS, "0000  x", "not signed by a key"),
        ("sig", SIG, "00", "not signed by a key"),
        ("key", "../etc/tapkvm/update-keys/k.pub", &"ab".repeat(32), "not signed by a key"),
    ];
    for (name, file, text, why) in cases {
        let b = device(&format!("rec-bad-{name}"), false, "9.9.8", "install installed", Ok(()));
        std::fs::write(b.release.join(file), text).unwrap();
        let e = format!("{:#}", b.sync().await.unwrap_err());
        assert!(e.contains(why), "{name}: {e}");
        assert!(b.changes().is_empty() && !b.linked(), "{name}: {:?}", b.changes());
        assert!(b.status().await["note"].as_str().unwrap().contains(why), "{name}");
    }
    // The right checksum, but another package under this name.
    let mut b = device("rec-inside", false, "9.9.8", "install installed", Ok(()));
    let s = Script::new()
        .on("dpkg-deb -W", Ok("tapkvm-client 9.9.9 amd64"))
        .on("/usr/local/bin/tapkvm-server --version", Ok("tapkvm-server 9.9.9\n"))
        .on("dpkg-query -W", Ok("install installed 9.9.8 amd64"));
    b.s = Arc::new(s);
    b.fk.runner = b.s.clone();
    let e = b.sync().await.unwrap_err().to_string();
    assert!(e.contains("not tapkvm-server 9.9.9 amd64") && b.changes().is_empty(), "{e}");
}

#[tokio::test]
async fn a_hold_a_test_version_and_a_failure_change_nothing() {
    let b = device("rec-hold", false, "9.9.8", "hold installed", Ok(()));
    assert_eq!(b.status().await["held"], true);
    assert!(b.sync().await.unwrap_err().to_string().contains("hold") && b.changes().is_empty());
    let b = device("rec-fail", false, "9.9.8", "install installed", Err("Reading…\nE: Unable to correct problems\n"));
    let e = b.sync().await.unwrap_err().to_string();
    assert!(e.contains("E: Unable to correct problems") && !b.linked(), "{e}");
    assert_eq!(b.status().await["in_step"], false);
    // No repository and no folder: a reason, not a request to anywhere.
    let e = with(b.fk.clone(), sync("", None)).await.unwrap_err().to_string();
    assert!(e.contains("no GitHub repository is set"), "{e}");
    let r = Record { kind: "deb", version: "1.0.0".into(), arch: "arm64".into(), complete: true, held: false };
    assert_eq!(file_name(&r, "1.7.0").as_deref(), Some("tapkvm-server_1.7.0_arm64.deb"));
    for v in ["1.7.0-rc.1", "1.7", "1.7.0.1", "../1.7.0", "1.7.x", ""] {
        assert_eq!(file_name(&r, v), None, "{v}");
    }
}

#[tokio::test]
async fn a_device_without_a_package_has_no_record() {
    let (fk, s, _) = machine("rec-none", Script::new());
    with(fk, async {
        assert_eq!(sync("o/r", None).await.unwrap(), None);
        assert!(status("9.9.9").is_null());
        assert!(start().is_err());
    })
    .await;
    assert!(!s.ran("env ") && !s.ran("systemd-run"), "{:?}", s.calls());
}

/// The same version, but the update's own file is still in the way: only the link.
#[tokio::test]
async fn the_program_becomes_the_link_without_a_download() {
    let b = device("rec-link", false, "9.9.9", "install installed", Ok(()));
    assert_eq!(with(b.fk.clone(), sync("", None)).await.unwrap(), None);
    assert!(b.linked() && b.changes().is_empty());
}

/// A kill leaves "running". It counts only while the job runs, and the next try starts.
#[tokio::test]
async fn a_killed_run_blocks_nothing() {
    let b = device("rec-killed", false, "9.9.8", "install installed", Ok(()));
    put(&b.root, "/opt/tapkvm/package-record.json", r#"{"status":"running","at":1}"#);
    let st = b.status().await;
    assert_eq!((st["running"].as_bool(), st["note"].as_str()), (Some(false), Some("the last try stopped before its end")));
    assert!(b.sync().await.unwrap().is_some());

    let (mut fk, _, root) = machine("rec-busy", Script::new());
    put(&root, "/opt/tapkvm/package-record.json", r#"{"status":"running","at":1}"#);
    fk.runner = Arc::new(Script::new().on("systemctl list-units", Ok("tapkvm-update-package-17.service loaded active running\n")));
    with(fk, async { assert!(crate::update::busy(), "another update must wait for apt") }).await;
}

#[tokio::test]
async fn the_daily_try_runs_in_its_own_job() {
    let b = device("rec-start", false, "9.9.8", "install installed", Ok(()));
    let mut fk = b.fk.clone();
    let s = Arc::new(
        Script::new().on("systemctl list-units", Ok("")).on("dpkg-query -W", Ok("install installed 9.9.8 amd64")).on("systemd-run", Ok("")),
    );
    fk.runner = s.clone();
    with(fk, async { start().unwrap() }).await;
    let run = s.calls().into_iter().find(|c| c.starts_with("systemd-run")).unwrap();
    assert!(
        run.starts_with("systemd-run --unit=tapkvm-update-package-")
            && run.ends_with(" /usr/local/bin/tapkvm-server admin update sync-package"),
        "{run}"
    );
}
