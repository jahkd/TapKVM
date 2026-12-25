//! The boxes this phone knows, kept between runs: name, address, pinned
//! certificate, device token and tunnel hostname, the fields the desktop
//! clients keep in client.toml. The file is in the app's private storage,
//! which other apps cannot read and Android does not back up (allowBackup is
//! off), written whole to a temporary file and renamed, owner-only.
//!
//! The device token is a credential: it is sealed (AES-GCM) with a key held in
//! Android's Keystore, which never leaves it (hardware-backed where the phone
//! has it), so a copy of the file signs nobody in. A token that cannot be
//! sealed is not written, and one that cannot be unsealed is dropped: the box
//! stays listed and asks for a sign-in again.

/// Seals and unseals the token (the Android Keystore; tests use `TestSealer`).
pub trait Sealer: Send {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>>;
}

/// For tests: reversible and visibly not the plain token. Not a cipher.
#[cfg(test)]
pub struct TestSealer;

#[cfg(test)]
impl Sealer for TestSealer {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        Some(plain.iter().map(|b| b ^ 0x5a).collect())
    }
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.seal(sealed)
    }
}

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Saved {
    pub name: String,
    /// `host:port`.
    pub addr: String,
    /// The pinned certificate, SHA-256 in lowercase hex.
    pub fp: String,
    /// The box's device token, once signed in or paired.
    pub token: Option<String>,
    /// The box's tunnel hostname (D159), when it has one.
    pub tunnel: Option<String>,
    /// The other private addresses the box said it has, and the ones where it was before
    /// (D192): it is looked for there when it does not answer at `addr`.
    pub also: Vec<String>,
    pub was: Vec<String>,
}

impl Saved {
    /// Every other address where the box can be.
    pub fn elsewhere(&self) -> Vec<String> {
        [self.also.as_slice(), &self.was].concat()
    }
}

/// What the file holds; a missing or unreadable file is an empty list.
pub fn load(path: &Path, sealer: &dyn Sealer) -> Vec<Saved> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        log::warn!("tapkvm-android: cannot read {}, so the list of boxes is empty", path.display());
        return Vec::new();
    };
    let s = |b: &serde_json::Value, k: &str| b[k].as_str().map(str::to_string);
    let list = |b: &serde_json::Value, k: &str| {
        b[k].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect::<Vec<_>>()
    };
    v["boxes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|b| {
                    let token = s(b, "token_sealed")
                        .and_then(|h| hex::decode(h).ok())
                        .and_then(|c| sealer.unseal(&c))
                        .and_then(|t| String::from_utf8(t).ok());
                    Some(Saved {
                        name: s(b, "name")?,
                        addr: s(b, "addr")?,
                        fp: s(b, "fp")?,
                        token,
                        tunnel: s(b, "tunnel"),
                        also: list(b, "also"),
                        was: list(b, "was"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Replace the file with `boxes`.
pub fn save(path: &Path, boxes: &[Saved], sealer: &dyn Sealer) -> std::io::Result<()> {
    let list: Vec<serde_json::Value> = boxes
        .iter()
        .map(|b| {
            let sealed = b.token.as_ref().and_then(|t| sealer.seal(t.as_bytes())).map(hex::encode);
            if b.token.is_some() && sealed.is_none() {
                log::warn!("tapkvm-android: cannot seal the token of a box, so the phone does not keep it");
            }
            let mut v = serde_json::json!({"name": b.name, "addr": b.addr, "fp": b.fp, "tunnel": b.tunnel, "also": b.also, "was": b.was});
            if let Some(h) = sealed {
                v["token_sealed"] = h.into();
            }
            v
        })
        .collect();
    let text = serde_json::to_string_pretty(&serde_json::json!({"version": 1, "boxes": list}))?;
    let tmp = path.with_extension("tmp");
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sealer that cannot seal (no Keystore): the token is left out, the rest kept.
    struct Broken;
    impl Sealer for Broken {
        fn seal(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
        fn unseal(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    #[test]
    fn the_token_is_sealed_or_not_kept() {
        let d = std::env::temp_dir().join(format!("tapkvm-store-seal-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let b = Saved {
            name: "A".into(),
            addr: "a:443".into(),
            fp: "ab".repeat(32),
            token: Some("secret-token".into()),
            tunnel: None,
            ..Default::default()
        };
        save(&d.join("s.json"), std::slice::from_ref(&b), &TestSealer).unwrap();
        let text = std::fs::read_to_string(d.join("s.json")).unwrap();
        assert!(!text.contains("secret-token") && text.contains("token_sealed"), "{text}");
        assert_eq!(load(&d.join("s.json"), &TestSealer), vec![b.clone()], "unsealed on load");
        assert_eq!(load(&d.join("s.json"), &Broken)[0].token, None, "a token that cannot be unsealed is dropped: sign in again");
        save(&d.join("b.json"), std::slice::from_ref(&b), &Broken).unwrap();
        let text = std::fs::read_to_string(d.join("b.json")).unwrap();
        assert!(!text.contains("secret-token") && !text.contains("token_sealed"), "{text}");
        assert_eq!(load(&d.join("b.json"), &TestSealer)[0].addr, "a:443", "the box itself is kept");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The log has no box address: logcat can be read by other tools on the phone.
    #[test]
    fn the_log_names_no_address() {
        let lines = crate::live::tests::logs();
        let d = std::env::temp_dir().join(format!("tapkvm-store-log-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let b = Saved {
            name: "A".into(),
            addr: "log-addr-p4.example:443".into(),
            fp: "ab".repeat(32),
            token: Some("t".into()),
            tunnel: None,
            ..Default::default()
        };
        save(&d.join("l.json"), std::slice::from_ref(&b), &Broken).unwrap();
        let lines = lines.lock().unwrap().clone();
        assert!(lines.iter().any(|l| l.contains("cannot seal")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("log-addr-p4")), "{lines:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_or_missing_file_is_an_empty_list() {
        let d = std::env::temp_dir().join(format!("tapkvm-store-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(load(&d.join("none.json"), &TestSealer).is_empty());
        std::fs::write(d.join("bad.json"), "{not json").unwrap();
        assert!(load(&d.join("bad.json"), &TestSealer).is_empty());
        let b = Saved { name: "A".into(), addr: "a:443".into(), fp: "ab".repeat(32), token: None, tunnel: None, ..Default::default() };
        save(&d.join("ok.json"), std::slice::from_ref(&b), &TestSealer).unwrap();
        assert_eq!(load(&d.join("ok.json"), &TestSealer), vec![b.clone()]);
        // Where the box can be (D192), and a file from before that.
        let b = Saved { also: vec!["192.168.1.55:443".into()], was: vec!["192.168.1.20:443".into()], ..b };
        save(&d.join("at.json"), std::slice::from_ref(&b), &TestSealer).unwrap();
        assert_eq!(load(&d.join("at.json"), &TestSealer), vec![b]);
        std::fs::write(d.join("old.json"), r#"{"version":1,"boxes":[{"name":"A","addr":"a:443","fp":"ab"}]}"#).unwrap();
        assert_eq!(load(&d.join("old.json"), &TestSealer)[0].elsewhere(), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&d);
    }
}
