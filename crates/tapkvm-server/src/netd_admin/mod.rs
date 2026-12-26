//! Root-level admin operations, executed **only** inside `tapkvm-server netd`
//! (DECISIONS.md D20, D22, D24). The web server never touches these paths itself.
//!
//! * SSH: authorized_keys for root and login users, ed25519 keygen (in RAM,
//!   private key returned once), sshd settings (drop-in, validated with `sshd -t`,
//!   refuses settings that would lock everyone out).
//! * Linux users: create/delete, password, sudo membership.
//! * File manager: whole filesystem, streamed transfers, atomic uploads.
//! * Backup/restore, diagnostics bundle, (updates from packages: crate::update).
//!
//! Temporary data is kept under `/run/tapkvm` (tmpfs = RAM) to spare the SD card.

use crate::netctl::NetdResponse;
use base64::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::Command;

/// Where the server binary is installed (setup-pi.sh).
/// Install location used by `setup-pi.sh` (fallback when the running binary can't be resolved).
pub const BIN_PATH: &str = "/usr/local/bin/tapkvm-server";

/// The binary to replace on update: the one that is actually running
/// (`/usr/bin/tapkvm-server` for the .deb, `/usr/local/bin/tapkvm-server` for setup-pi.sh).
pub fn bin_path() -> String {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .ok()
        .filter(|p| p.file_name().is_some_and(|n| n == "tapkvm-server"))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| BIN_PATH.to_string())
}
const RUN_DIR: &str = "/run/tapkvm";
const SSHD_DROPIN: &str = "/etc/ssh/sshd_config.d/10-tapkvm.conf";
const MAX_RESTORE: u64 = 200 * 1024 * 1024;

pub type Res = anyhow::Result<Value>;

pub fn respond(r: Res) -> NetdResponse {
    match r {
        Ok(v) => NetdResponse::ok(v),
        Err(e) => NetdResponse::err(format!("{e:#}")),
    }
}

pub async fn run(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
    // A test's scripted stand-in for the system tools (D142); never in the helper.
    if let Some(r) = crate::netd::nm::scripted() {
        return r.run(prog, args, timeout_s).await;
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_s), Command::new(prog).args(args).kill_on_drop(true).output())
        .await
        .map_err(|_| anyhow::anyhow!("{prog} timed out"))??;
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let se = String::from_utf8_lossy(&out.stderr).trim().to_string();
        anyhow::bail!("{prog} failed: {}", if se.is_empty() { so.trim().to_string() } else { se });
    }
    Ok(so)
}

/// [`run`] with extra environment variables.
pub async fn run_env(prog: &str, args: &[&str], env: &[(&str, &str)], timeout_s: u64) -> anyhow::Result<String> {
    if let Some(r) = crate::netd::nm::scripted() {
        return r.run(prog, args, timeout_s).await;
    }
    let mut c = Command::new(prog);
    c.args(args).envs(env.iter().copied()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(timeout_s), c.output()).await.map_err(|_| anyhow::anyhow!("{prog} timed out"))??;
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let se = String::from_utf8_lossy(&out.stderr).trim().to_string();
        anyhow::bail!("{prog} failed: {}", if se.is_empty() { so.trim().to_string() } else { se });
    }
    Ok(so)
}

async fn run_stdin(prog: &str, args: &[&str], input: &str) -> anyhow::Result<()> {
    use std::process::Stdio;
    // Scripted (tests): the input is not part of what is recorded (it holds passwords).
    if let Some(r) = crate::netd::nm::scripted() {
        let _ = input;
        return r.run(prog, args, 30).await.map(|_| ());
    }
    let mut c = Command::new(prog).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    c.stdin.take().unwrap().write_all(input.as_bytes()).await?;
    let out = tokio::time::timeout(Duration::from_secs(30), c.wait_with_output()).await??;
    anyhow::ensure!(out.status.success(), "{prog} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

// One file per area (ROADMAP 3.8); everything is re-exported under the old names.
mod backup;
mod files;
pub(crate) mod restore;
pub(crate) mod safe;
mod ssh;
mod users;

pub(crate) use backup::*;
pub(crate) use files::*;
pub(crate) use ssh::*;
pub(crate) use users::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_dirs_and_pruning() {
        assert!(backup_dir_allowed("/media/usb/tapkvm"));
        assert!(backup_dir_allowed("/var/backups/tapkvm"));
        for bad in ["/", "relative", "/etc", "/etc/tapkvm", "/proc/1", "/media/../etc", "/run/x"] {
            assert!(!backup_dir_allowed(bad), "{bad}");
        }
        let names: Vec<String> = [
            "tapkvm-backup-pi-999.tar.gz",
            "tapkvm-backup-pi-1000.tar.gz",
            "tapkvm-backup-pi-1001.tar.gz",
            "other.txt",
            ".tapkvm-backup-pi-5.tar.gz.part",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(backups_to_prune(&names, 2, 2000), vec!["tapkvm-backup-pi-999.tar.gz".to_string()], "numeric, not text order");
        assert!(backups_to_prune(&names, 5, 2000).is_empty());
        assert_eq!(backups_to_prune(&names, 0, 2000).len(), 2, "always keeps at least one");
    }

    /// D112: a downloaded backup can be put back into the list and then
    /// restored from it; anything else is refused and leaves nothing behind.
    #[tokio::test]
    async fn a_downloaded_backup_can_be_added_back_and_restored() {
        let d = crate::testtmp::dir("bk-upload");
        let _ = std::fs::remove_dir_all(&d);
        let out = crate::storage_locations::internal_root(&d).join("backups");
        std::fs::create_dir_all(&out).unwrap();
        let rt = crate::app::runtime_dir();
        std::fs::create_dir_all(&rt).unwrap();
        // A real database, so the restore check (PRAGMA quick_check) passes.
        let snap = rt.join(format!("bk-upload-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&snap);
        rusqlite::Connection::open(&snap).unwrap().execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);").unwrap();
        let made = create_backup(snap.to_str().unwrap(), out.to_str().unwrap(), "manual", 5, &d).await.unwrap();
        let made_path = std::path::PathBuf::from(made["path"].as_str().unwrap());
        // "Download" it, then remove it from the list, as a user would.
        let bytes = std::fs::read(&made_path).unwrap();
        std::fs::remove_file(&made_path).unwrap();
        let dir = out.to_str().unwrap();
        let leftovers =
            || std::fs::read_dir(&out).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count();

        let up = upload_backup(&mut &bytes[..], bytes.len() as u64, dir, &d).await.unwrap();
        let name = up["name"].as_str().unwrap().to_string();
        assert!(name.ends_with("-uploaded.tapkvmbak"), "{name}");
        assert_eq!(std::fs::read(out.join(&name)).unwrap(), bytes, "stored byte for byte");
        let l = list_backups(dir, &d).await.unwrap();
        let item = l["backups"].as_array().unwrap().iter().find(|b| b["name"] == name.as_str()).cloned().expect("listed");
        assert_eq!(
            (item["kind"].as_str(), item["encrypted"].as_bool(), item["this_device"].as_bool()),
            (Some("uploaded"), Some(true), Some(true))
        );

        // Usable: a restore can be prepared from it.
        let p = restore_from_list(dir, &name, None, &d, "").await.unwrap();
        assert_eq!(p["report"]["encrypted"], true, "{p}");
        let _ = std::fs::remove_dir_all(restore::staging(&d));

        // The same file again: refused, the first one untouched.
        let again = upload_backup(&mut &bytes[..], bytes.len() as u64, dir, &d).await.unwrap_err().to_string();
        assert!(again.contains("already in the list"), "{again}");
        // Not an encrypted TapKVM backup (e.g. a renamed .tar.gz): refused.
        let junk = b"\x1f\x8b\x08\0not a tapkvm backup at all";
        let e = upload_backup(&mut &junk[..], junk.len() as u64, dir, &d).await.unwrap_err().to_string();
        assert!(e.contains("not an encrypted TapKVM backup"), "{e}");
        // Cut short in transit: refused.
        let e = upload_backup(&mut &bytes[..100], bytes.len() as u64, dir, &d).await.unwrap_err().to_string();
        assert!(e.contains("incomplete"), "{e}");
        // A folder outside the storage locations: refused before anything is written.
        let elsewhere = d.join("not-a-location");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(upload_backup(&mut &bytes[..], bytes.len() as u64, elsewhere.to_str().unwrap(), &d).await.is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        assert_eq!(leftovers(), 0, "no partial files left in the backup folder");
        let names: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec![name], "only the one uploaded backup");
        let _ = std::fs::remove_file(&snap);
    }

    /// D112: an uploaded backup's name comes from its header and is always a
    /// safe list name, whatever the header says.
    #[test]
    fn uploaded_names_are_safe_and_never_pruned() {
        let h = |host: &str, ver: &str, created: i64| crate::backup_crypt::Header {
            host: host.into(),
            tapkvm_version: ver.into(),
            created,
            ..Default::default()
        };
        let n = uploaded_name(&h("Lab-Box", "0.1.0", 1_700_000_000));
        assert_eq!(n, "tapkvm-backup-lab-box-v0.1.0-1700000000-uploaded.tapkvmbak");
        assert_eq!(parse_backup_name(&n), Some((1_700_000_000, "uploaded".into(), Some("0.1.0".into()))));
        for (host, ver, created) in
            [("../../etc/passwd", "1.0;rm -rf /", 5), ("", "", -9), ("ä ö/\\\0", "v..", 0), (&"x".repeat(500), "9", 1)]
        {
            let n = uploaded_name(&h(host, ver, created));
            assert!(backup_name_ok(&n) && !n.contains('/'), "{n}");
            assert_eq!(parse_backup_name(&n).map(|p| p.1), Some("uploaded".to_string()), "{n}");
        }
        // Older than 90 days, next to scheduled ones: uploaded backups stay.
        let now = 1_800_000_000;
        let old = now - 400 * 86_400;
        let names = vec![
            format!("tapkvm-backup-a-v0.1.0-{old}-uploaded.tapkvmbak"),
            format!("tapkvm-backup-a-v0.1.0-{}-scheduled.tapkvmbak", old + 1),
            format!("tapkvm-backup-a-v0.1.0-{}-scheduled.tapkvmbak", now - 10),
        ];
        assert_eq!(backups_to_prune(&names, 1, now), vec![names[1].clone()], "only the old scheduled one goes");
    }

    #[tokio::test]
    async fn backups_are_encrypted_listed_rotated_and_deleted() {
        // `d` stands for the data folder; backups go to a storage location in it (D97).
        let d = crate::testtmp::dir("bk");
        let _ = std::fs::remove_dir_all(&d);
        let out = crate::storage_locations::internal_root(&d).join("backups");
        std::fs::create_dir_all(&out).unwrap();
        // The server hands the snapshot over in its runtime folder.
        let rt = crate::app::runtime_dir();
        std::fs::create_dir_all(&rt).unwrap();
        let snap = rt.join(format!("bk-test-{}.db", std::process::id()));
        std::fs::write(&snap, b"SQLite format 3\0fake").unwrap();
        // An old one that cannot be deleted (here a folder, which also stops root).
        let stuck = "tapkvm-backup-h-1000.tar.gz";
        std::fs::create_dir_all(out.join(stuck)).unwrap();
        // Two older plain scheduled backups from yesterday (the 90-day rule
        // isn't what this test is about).
        let t = crate::db::unix_now() - 86_400;
        let (old1, old2) = (format!("tapkvm-backup-h-{t}.tar.gz"), format!("tapkvm-backup-h-{}.tar.gz", t + 1));
        for (i, n) in [&old1, &old2].iter().enumerate() {
            std::fs::write(out.join(n), [i as u8]).unwrap();
        }
        // External audit BKP-6: the helper applies the API's rules itself.
        let stray = d.join("snap.db");
        std::fs::write(&stray, b"SQLite format 3\0fake").unwrap();
        assert!(
            create_backup(stray.to_str().unwrap(), out.to_str().unwrap(), "scheduled", 2, &d).await.is_err(),
            "snapshot not handed over"
        );
        let elsewhere = d.join("not-a-location");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(
            create_backup(snap.to_str().unwrap(), elsewhere.to_str().unwrap(), "scheduled", 2, &d).await.is_err(),
            "folder outside the storage locations"
        );
        // A manual backup: kept, never rotated.
        let m = create_backup(snap.to_str().unwrap(), out.to_str().unwrap(), "manual", 2, &d).await.unwrap();
        assert!(m["removed"].as_array().unwrap().is_empty(), "manual backups don't rotate anything");
        assert_eq!(m["not_removed"], json!([]));
        std::thread::sleep(std::time::Duration::from_millis(1100)); // a different second in the name
        let r = create_backup(snap.to_str().unwrap(), out.to_str().unwrap(), "scheduled", 2, &d).await.unwrap();
        let path = r["path"].as_str().unwrap().to_string();
        assert!(path.ends_with("-scheduled.tapkvmbak"), "{path}");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(r["removed"].as_array().unwrap().len(), 1, "keep 2 scheduled: the oldest older one goes");
        assert_eq!(r["not_removed"], json!([stuck]), "what could not be deleted is named");
        std::fs::remove_dir(out.join(stuck)).unwrap();
        assert!(!out.join(&old1).exists() && out.join(&old2).exists(), "the oldest scheduled one goes");
        assert!(std::path::Path::new(m["path"].as_str().unwrap()).exists(), "the manual one stays");
        // Encrypted on disk; decrypts with this device's keys to a tar.gz holding the database.
        assert!(crate::backup_crypt::is_encrypted(std::path::Path::new(&path)));
        let tgz = d.join("plain.tar.gz");
        let keys = backup_keys().unwrap();
        crate::backup_crypt::decrypt(
            &mut std::fs::File::open(&path).unwrap(),
            &mut std::fs::File::create(&tgz).unwrap(),
            Some(&keys),
            None,
        )
        .unwrap();
        let list = run("tar", &["-tzf", tgz.to_str().unwrap()], 30).await.unwrap();
        // D108: data files under tapkvm-data/ wherever the data folder is, and
        // the Linux accounts (never a password hash).
        assert!(list.lines().any(|l| l == "tapkvm-data/tapkvm.db"), "{list}");
        assert!(list.lines().any(|l| l == "tapkvm-manifest/accounts.json"), "{list}");
        assert!(list.lines().all(super::restore_entry_allowed), "a new backup always restores: {list}");
        // The list: newest first, with what each file is.
        let l = list_backups(out.to_str().unwrap(), &d).await.unwrap();
        let items = l["backups"].as_array().unwrap();
        assert_eq!(items.len(), 3, "{l}");
        assert_eq!(items[0]["kind"], "scheduled");
        assert_eq!(items[0]["encrypted"], true);
        assert_eq!(items[0]["this_device"], true);
        assert_eq!(items[2]["encrypted"], false, "the older plain one is listed as such");
        assert_eq!(l["cipher"], "AES-256-GCM");
        // Delete by name only.
        let name = m["name"].as_str().unwrap();
        assert!(delete_backup(out.to_str().unwrap(), "../../etc/passwd", &d).await.is_err());
        delete_backup(out.to_str().unwrap(), name, &d).await.unwrap();
        assert!(!out.join(name).exists());
        assert!(create_backup(snap.to_str().unwrap(), "/nonexistent-tapkvm", "scheduled", 2, &d).await.is_err());
        let before = std::fs::read_dir(&out).unwrap().count();
        assert!(
            create_backup(rt.join("missing.db").to_str().unwrap(), out.to_str().unwrap(), "scheduled", 2, &d).await.is_err(),
            "no DB, no backup"
        );
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), before, "nothing written or rotated");
        let _ = std::fs::remove_file(&snap);
        let _ = std::fs::remove_dir_all(&d);
    }

    // ssh-keygen -t ed25519 (test key, not used anywhere)
    const K: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl test@tapkvm";

    #[test]
    fn key_parsing_and_fingerprint() {
        let k = parse_key_line(K).unwrap();
        assert_eq!(k.kind, "ssh-ed25519");
        assert_eq!(k.comment, "test@tapkvm");
        assert!(k.fingerprint.starts_with("SHA256:") && k.fingerprint.len() == 50);
        let with_opts = format!("no-port-forwarding,command=\"echo hi\" {K}");
        let k2 = parse_key_line(&with_opts).unwrap();
        assert_eq!(k2.fingerprint, k.fingerprint);
        assert_eq!(k2.options, "no-port-forwarding,command=\"echo hi\"");
        assert!(parse_key_line("# comment").is_none());
        assert!(parse_key_line("ssh-ed25519 notbase64!!").is_none());
        // type mismatch between token and blob
        assert!(parse_key_line(&K.replace("ssh-ed25519 AAAA", "ssh-rsa AAAA")).is_none());
    }

    #[test]
    fn adding_and_removing_keys_preserves_every_other_line() {
        // A real-world authorized_keys: comment, options, a DSA key we don't parse, blank line.
        let existing = "# managed by hand: keep me\ncommand=\"/usr/bin/backup\",no-pty ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl backup@nas\nssh-dss AAAAB3NzaC1kc3MAAACBAP legacy@old\n\n";
        let new_key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEJ4bWxpZ0RlU2dVd1BDaUJ6bkpuYUhpZ0V2cHZtUlpq new@laptop";
        let (text, added) = add_keys_to_text(existing, new_key).unwrap();
        assert_eq!(added.len(), 1);
        assert!(text.starts_with(existing), "existing content untouched:\n{text}");
        assert!(text.ends_with("new@laptop\n"));
        // Adding again is a no-op.
        let (again, added2) = add_keys_to_text(&text, new_key).unwrap();
        assert!(added2.is_empty());
        assert_eq!(again, text);
        // Removing the new key restores everything else exactly.
        let back = remove_key_from_text(&text, &added[0]).unwrap();
        assert_eq!(back, existing);
        // Removing an unknown fingerprint is an error, not a silent rewrite.
        assert!(remove_key_from_text(existing, "SHA256:nope").is_err());
        // Garbage is refused before anything is written.
        assert!(add_keys_to_text(existing, "not a key").is_err());
        // File without trailing newline still gets a clean line break.
        let (t, _) = add_keys_to_text("# no newline", new_key).unwrap();
        assert!(t.starts_with("# no newline\nssh-ed25519 "));
    }

    #[test]
    fn paths_and_names() {
        assert_eq!(clean_path("/etc//tapkvm/./a").unwrap(), PathBuf::from("/etc/tapkvm/a"));
        assert!(clean_path("relative").is_err());
        assert!(clean_path("/etc/../root").is_err());
        assert!(valid_linux_name("pi"));
        assert!(valid_linux_name("_svc-1"));
        assert!(!valid_linux_name("Pi"));
        assert!(!valid_linux_name("1abc"));
        assert!(!valid_linux_name("a b"));
        assert_eq!(mode_string(0o754), "rwxr-xr--");
    }

    #[test]
    fn passwd_and_login_users() {
        let p = parse_passwd(
            "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/usr/sbin:/usr/sbin/nologin\npi:x:1000:1000::/home/pi:/bin/bash\ntapkvm:x:999:999::/var/lib/tapkvm:/usr/sbin/nologin\n",
        );
        let login: Vec<_> = p.iter().filter(|u| is_login_user(u)).map(|u| u.name.as_str()).collect();
        assert_eq!(login, vec!["root", "pi"]);
    }

    #[test]
    fn restore_whitelist() {
        assert!(restore_entry_allowed("etc/tapkvm/config.toml"));
        assert!(restore_entry_allowed("etc/modules-load.d/tapkvm-admin.conf"), "kernel module choices (G6)");
        assert!(!restore_entry_allowed("etc/modules-load.d/other.conf"));
        assert!(restore_entry_allowed("var/lib/tapkvm/tapkvm.db"));
        assert!(restore_entry_allowed("etc/NetworkManager/system-connections/Home.nmconnection"));
        assert!(restore_entry_allowed("etc/tapkvm/"));
        assert!(!restore_entry_allowed("etc/shadow"));
        assert!(!restore_entry_allowed("etc/tapkvm/../shadow"));
        assert!(!restore_entry_allowed("root/.ssh/authorized_keys"));
    }
}

#[cfg(test)]
mod keys_as_user_tests {
    use super::*;

    fn me(home: &Path) -> Passwd {
        Passwd {
            name: "t".into(),
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
            home: home.to_string_lossy().into_owned(),
            shell: "/bin/sh".into(),
        }
    }

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl t@x";

    fn tmp(tag: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("keys-{tag}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn keys_round_trip_through_the_user_shell() {
        let home = tmp("rt");
        let u = me(&home);
        assert_eq!(read_keys_text(&u).unwrap(), "", "missing file = no keys");
        write_keys_text(&u, &format!("{KEY}\n")).unwrap();
        assert_eq!(read_keys_text(&u).unwrap(), format!("{KEY}\n"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.join(".ssh/authorized_keys")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Paths with spaces and quotes are arguments, never script text.
        let odd = home.join("a b'$(touch pwned)");
        std::fs::create_dir(&odd).unwrap();
        write_keys_text(&me(&odd), KEY).unwrap();
        assert!(!Path::new("pwned").exists() && !odd.join("pwned").exists());
    }

    #[test]
    fn a_fifo_or_device_in_place_of_the_file_is_refused() {
        let home = tmp("fifo");
        std::fs::create_dir(home.join(".ssh")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", home.join(".ssh/authorized_keys")).unwrap();
        let e = read_keys_text(&me(&home)).unwrap_err().to_string();
        assert!(e.contains("not a regular file"), "{e}");
    }
}

#[cfg(test)]
mod restore_type_tests {
    use super::restore_types_ok;

    #[test]
    fn only_files_and_folders_may_be_restored() {
        let ok = "drwxr-xr-x root/root 0 2026-12-10 10:00 var/lib/tapkvm/\n-rw------- tapkvm/tapkvm 4096 2026-12-10 10:00 var/lib/tapkvm/tapkvm.db\n";
        assert!(restore_types_ok(ok).is_ok());
        for bad in [
            "lrwxrwxrwx root/root 0 2026-12-10 10:00 var/lib/tapkvm/tapkvm.db -> /etc/shadow",
            "hrw-r--r-- root/root 0 2026-12-10 10:00 var/lib/tapkvm/tapkvm.db link to etc/shadow",
            "crw-r--r-- root/root 1,3 2026-12-10 10:00 var/lib/tapkvm/null",
            "prw-r--r-- root/root 0 2026-12-10 10:00 var/lib/tapkvm/fifo",
        ] {
            assert!(restore_types_ok(&format!("{ok}{bad}\n")).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod keygen_tests {
    use super::*;

    /// Every offered type generates with ssh-keygen, and a passphrase makes a
    /// key that ssh-keygen itself can only open with that passphrase.
    #[test]
    fn key_types_and_passphrase() {
        crate::testtmp::need_tool("ssh-keygen");
        let dir = crate::testtmp::dir("keygen");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, t, bits, file) in GEN_KEY_TYPES.iter().filter(|k| !k.0.starts_with("rsa-4096")) {
            let f = dir.join(format!("{name}-{file}"));
            let mut a = vec!["-q", "-t", t, "-N", "", "-C", "test", "-f", f.to_str().unwrap()];
            if !bits.is_empty() {
                a.extend(["-b", bits]);
            }
            assert!(std::process::Command::new("ssh-keygen").args(&a).status().unwrap().success(), "{name}");
            let pem = std::fs::read_to_string(&f).unwrap();
            let enc = encrypt_private_key(&pem, "correct horse").unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert_ne!(enc, pem);
            std::fs::write(&f, &enc).unwrap();
            let ok = |pw: &str| {
                std::process::Command::new("ssh-keygen")
                    .args(["-y", "-P", pw, "-f", f.to_str().unwrap()])
                    .output()
                    .unwrap()
                    .status
                    .success()
            };
            assert!(!ok(""), "{name}: opens without the passphrase");
            assert!(!ok("wrong"), "{name}: opens with a wrong passphrase");
            assert!(ok("correct horse"), "{name}: doesn't open with the passphrase");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
