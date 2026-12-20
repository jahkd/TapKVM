//! Network shares (NFS, SMB/CIFS) as storage for backups and recordings
//! (DECISIONS.md D55).
//!
//! Each share is mounted by **systemd** at `/mnt/tapkvm/<name>` from a unit file
//! the root helper writes (`/etc/systemd/system/mnt-tapkvm-<name>.mount`), so it
//! comes back after a reboot and never blocks booting (`nofail`, `_netdev`).
//! Everything the admin types is validated here against strict patterns, and
//! mount options come from a fixed list (no free text), so nothing can be
//! injected into the unit file or the mount command. SMB passwords live only
//! in a root-only credentials file (`/etc/tapkvm/shares/<name>.cred`, mode 600),
//! never in the database or on a command line.
//!
//! Mounts are always `nosuid,nodev,noexec`: files on a share can't become
//! programs or devices on the box.

use serde::{Deserialize, Serialize};

pub const MOUNT_ROOT: &str = "/mnt/tapkvm";
#[cfg(unix)]
pub const CRED_DIR: &str = "/etc/tapkvm/shares";
#[cfg(unix)]
pub const UNIT_DIR: &str = "/etc/systemd/system";
pub const MAX_SHARES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Nfs,
    Smb,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// Short name: the mount point is `/mnt/tapkvm/<name>`.
    pub name: String,
    pub kind: Kind,
    /// Host name or IP address of the file server.
    pub server: String,
    /// NFS: exported path (`/export/tapkvm`). SMB: share name, optionally with a
    /// sub-folder (`backups` or `media/tapkvm`).
    pub path: String,
    /// SMB user (empty = guest). The password is sent separately, never stored here.
    #[serde(default)]
    pub username: String,
    /// SMB domain/workgroup (optional).
    #[serde(default)]
    pub domain: String,
    /// NFS: "3" or "4" (default 4). SMB: "2.1", "3.0", "3.1.1" (default 3.0).
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub read_only: bool,
    /// SMB 3: encrypt everything on the wire (mount option `seal`, G8).
    /// NFS has no equivalent without Kerberos.
    #[serde(default)]
    pub encrypt: bool,
}

fn ok_chars(s: &str, extra: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

impl Share {
    pub fn mount_point(&self) -> String {
        format!("{MOUNT_ROOT}/{}", self.name)
    }

    #[cfg(unix)]
    /// systemd's unit name for the mount point. Names are restricted to
    /// `[a-z0-9]` so no systemd escaping is ever needed.
    pub fn unit_name(&self) -> String {
        format!("mnt-tapkvm-{}.mount", self.name)
    }

    /// Does the data cross the network encrypted?
    pub fn encrypted(&self) -> bool {
        self.kind == Kind::Smb && self.encrypt
    }

    #[cfg(unix)]
    pub fn cred_file(&self) -> String {
        format!("{CRED_DIR}/{}.cred", self.name)
    }

    fn version_or_default(&self) -> &str {
        match (self.kind, self.version.as_str()) {
            (Kind::Nfs, "") => "4",
            (Kind::Smb, "") => "3.0",
            (_, v) => v,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=16).contains(&self.name.len()) || !self.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
            return Err("name: 1–16 lowercase letters or digits".into());
        }
        if self.server.len() > 253 || !ok_chars(&self.server, ".-:[]") || self.server.starts_with('-') {
            return Err("server: a host name or IP address".into());
        }
        match self.kind {
            Kind::Nfs => {
                if !self.path.starts_with('/') || self.path.len() > 255 || !ok_chars(&self.path, "/._-") || self.path.contains("..") {
                    return Err("NFS path: starts with /, letters, digits, / . _ - only".into());
                }
                if !self.username.is_empty() {
                    return Err("NFS shares do not use a user name".into());
                }
            }
            Kind::Smb => {
                let p = self.path.trim_matches('/');
                if p.is_empty() || p.len() > 255 || !ok_chars(p, "/._- $") || p.contains("..") {
                    return Err("SMB share: share name, optionally /sub-folder (letters, digits, space . _ - $)".into());
                }
                if self.username.len() > 64 || (!self.username.is_empty() && !ok_chars(&self.username, "._-@")) {
                    return Err("SMB user: letters, digits . _ - @".into());
                }
                if self.domain.len() > 64 || (!self.domain.is_empty() && !ok_chars(&self.domain, "._-")) {
                    return Err("SMB domain: letters, digits . _ -".into());
                }
            }
        }
        let versions: &[&str] = match self.kind {
            Kind::Nfs => &["3", "4", "4.1", "4.2"],
            Kind::Smb => &["2.1", "3.0", "3.1.1"],
        };
        if !self.version.is_empty() && !versions.contains(&self.version.as_str()) {
            return Err(format!("version: one of {}", versions.join(", ")));
        }
        if self.encrypt && (self.kind == Kind::Nfs || self.version_or_default() == "2.1") {
            return Err("encryption needs an SMB 3 share (NFS cannot encrypt without Kerberos)".into());
        }
        Ok(())
    }

    /// `What=` of the mount unit.
    pub fn what(&self) -> String {
        match self.kind {
            Kind::Nfs => format!("{}:{}", self.server, self.path),
            // systemd unit values: spaces in the share name are written as \x20.
            Kind::Smb => format!("//{}/{}", self.server, self.path.trim_matches('/')).replace(' ', "\\x20"),
        }
    }

    #[cfg(unix)]
    /// Mount options from the fixed list. `uid`/`gid` of the service account
    /// so TapKVM can write (SMB has no Unix owners).
    pub fn options(&self, tapkvm_uid: u32, tapkvm_gid: u32) -> String {
        let mut o = vec![
            if self.read_only { "ro" } else { "rw" }.to_string(),
            "nosuid".into(),
            "nodev".into(),
            "noexec".into(),
            "_netdev".into(),
            "nofail".into(),
        ];
        match self.kind {
            Kind::Nfs => {
                o.push(format!("nfsvers={}", self.version_or_default()));
                // NFS 3 locking needs rpcbind/statd on the box, which the installer keeps
                // off (it would listen on port 111): lock locally instead.
                if self.version_or_default() == "3" {
                    o.push("nolock".into());
                }
                // soft + timeouts: a vanished server returns errors instead of hanging TapKVM forever.
                o.extend(["soft".into(), "timeo=150".into(), "retrans=3".into()]);
            }
            Kind::Smb => {
                o.push(format!("vers={}", self.version_or_default()));
                if self.encrypt {
                    o.push("seal".into());
                }
                o.push(format!("credentials={}", self.cred_file()));
                o.extend([format!("uid={tapkvm_uid}"), format!("gid={tapkvm_gid}"), "file_mode=0660".into(), "dir_mode=0770".into()]);
            }
        }
        o.push("x-systemd.mount-timeout=30".into());
        o.join(",")
    }

    #[cfg(unix)]
    pub fn unit_file(&self, tapkvm_uid: u32, tapkvm_gid: u32) -> String {
        format!(
            "# Written by TapKVM (System → Storage & backup → Network shares, DECISIONS.md D55). Do not edit: the admin page rewrites it.\n\
             [Unit]\nDescription=TapKVM network share {name}\nWants=network-online.target\nAfter=network-online.target\n\n\
             [Mount]\nWhat={what}\nWhere={where_}\nType={ty}\nOptions={opts}\nTimeoutSec=45\n\n\
             [Install]\nWantedBy=multi-user.target\n",
            name = self.name,
            what = self.what(),
            where_ = self.mount_point(),
            ty = match self.kind {
                Kind::Nfs => "nfs",
                Kind::Smb => "cifs",
            },
            opts = self.options(tapkvm_uid, tapkvm_gid)
        )
    }
}

#[cfg(unix)]
/// Contents of the SMB credentials file. Values with line breaks are refused
/// (they would add lines to the file).
pub fn cred_file(username: &str, password: &str, domain: &str) -> Result<String, String> {
    if [username, password, domain].iter().any(|s| s.contains(['\n', '\r', '\0'])) {
        return Err("no line breaks allowed".into());
    }
    if password.len() > 256 {
        return Err("password too long".into());
    }
    let mut t = format!("username={}\npassword={password}\n", if username.is_empty() { "guest" } else { username });
    if !domain.is_empty() {
        t.push_str(&format!("domain={domain}\n"));
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nfs() -> Share {
        Share {
            name: "nas".into(),
            kind: Kind::Nfs,
            server: "192.168.1.10".into(),
            path: "/export/tapkvm".into(),
            username: String::new(),
            domain: String::new(),
            version: String::new(),
            read_only: false,
            encrypt: false,
        }
    }

    #[test]
    fn smb3_can_be_encrypted_nfs_and_smb2_cannot() {
        let smb = Share { kind: Kind::Smb, path: "backups".into(), encrypt: true, ..nfs() };
        assert!(smb.validate().is_ok());
        assert!(smb.options(1, 1).split(',').any(|o| o == "seal"), "SMB 3 encryption");
        assert!(smb.encrypted());
        assert!(Share { version: "2.1".into(), ..smb.clone() }.validate().is_err());
        assert!(Share { encrypt: true, ..nfs() }.validate().is_err(), "NFS can't encrypt without Kerberos");
        assert!(!nfs().encrypted());
    }

    #[test]
    fn nfs_unit() {
        let s = nfs();
        assert!(s.validate().is_ok());
        let u = s.unit_file(998, 998);
        assert!(
            u.contains("What=192.168.1.10:/export/tapkvm\n") && u.contains("Where=/mnt/tapkvm/nas\n") && u.contains("Type=nfs\n"),
            "{u}"
        );
        assert!(u.contains("nosuid,nodev,noexec,_netdev,nofail,nfsvers=4,soft"), "{u}");
        assert_eq!(s.unit_name(), "mnt-tapkvm-nas.mount");
    }

    #[test]
    fn smb_unit_and_credentials() {
        let s = Share {
            name: "office".into(),
            kind: Kind::Smb,
            server: "nas.local".into(),
            path: "Backups/tapkvm box".into(),
            username: "tapkvm".into(),
            version: "3.1.1".into(),
            ..nfs()
        };
        assert!(s.validate().is_ok(), "{:?}", s.validate());
        let u = s.unit_file(998, 997);
        assert!(u.contains("What=//nas.local/Backups/tapkvm\\x20box\n"), "{u}");
        assert!(
            u.contains("Type=cifs")
                && u.contains("vers=3.1.1")
                && u.contains("credentials=/etc/tapkvm/shares/office.cred")
                && u.contains("uid=998,gid=997")
        );
        assert!(!u.contains("password"), "password never in the unit");
        let pw = format!("p@ss word {}", hex::encode(rand::random::<[u8; 6]>()));
        assert_eq!(cred_file("tapkvm", &pw, "").unwrap(), format!("username=tapkvm\npassword={pw}\n"));
        assert_eq!(cred_file("", &String::default(), "WORK").unwrap(), "username=guest\npassword=\ndomain=WORK\n");
        assert!(cred_file("tapkvm", &format!("a\nusername=root{}", hex::encode(rand::random::<[u8; 4]>())), "").is_err());
    }

    #[test]
    fn injection_attempts_are_refused() {
        let bad = [
            Share { name: "Nas".into(), ..nfs() },
            Share { name: "a-b".into(), ..nfs() },
            Share { name: "../etc".into(), ..nfs() },
            Share { server: "x\nExecStart=/bin/sh".into(), ..nfs() },
            Share { server: "-oexec".into(), ..nfs() },
            Share { path: "/export/../etc".into(), ..nfs() },
            Share { path: "/x,exec".into(), ..nfs() },
            Share { path: "export".into(), ..nfs() },
            Share { version: "4;rw".into(), ..nfs() },
            Share { kind: Kind::Smb, path: "share,exec".into(), ..nfs() },
            Share { kind: Kind::Smb, path: "share".into(), username: "a b".into(), ..nfs() },
        ];
        for s in bad {
            assert!(s.validate().is_err(), "{s:?}");
        }
    }

    #[test]
    fn read_only_shares() {
        assert!(Share { read_only: true, ..nfs() }.options(1, 1).starts_with("ro,"));
    }
}
