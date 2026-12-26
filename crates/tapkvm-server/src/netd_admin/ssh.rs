//! SSH: authorized keys per account, key generation, server settings.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

// ====================================================================== SSH

pub(crate) const KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ssh-rsa",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-ed25519-cert-v01@openssh.com",
    "ssh-rsa-cert-v01@openssh.com",
    "ecdsa-sha2-nistp256-cert-v01@openssh.com",
];

#[derive(Debug, Clone, PartialEq)]
pub struct AuthKey {
    pub options: String,
    pub kind: String,
    pub blob: String,
    pub comment: String,
    pub fingerprint: String,
}

/// Parse one authorized_keys line: `[options] type base64 [comment]`.
pub fn parse_key_line(line: &str) -> Option<AuthKey> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let toks: Vec<&str> = line.split_whitespace().collect();
    let ti = toks.iter().position(|t| KEY_TYPES.contains(t))?;
    let blob = *toks.get(ti + 1)?;
    let raw = base64::engine::general_purpose::STANDARD.decode(blob).ok()?;
    // The blob begins with the key type as an SSH string.
    if raw.len() < 4 {
        return None;
    }
    let n = u32::from_be_bytes(raw[0..4].try_into().ok()?) as usize;
    if raw.get(4..4 + n)? != toks[ti].as_bytes() {
        return None;
    }
    let fp = format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&raw)));
    // Options may contain spaces inside quotes; take the original prefix verbatim.
    let type_pos = line.find(toks[ti]).unwrap_or(0);
    Some(AuthKey {
        options: line[..type_pos].trim().to_string(),
        kind: toks[ti].into(),
        blob: blob.into(),
        comment: toks[ti + 2..].join(" "),
        fingerprint: fp,
    })
}

pub(crate) fn keys_path(u: &Passwd) -> PathBuf {
    Path::new(&u.home).join(".ssh").join("authorized_keys")
}

pub(crate) fn read_keys(u: &Passwd) -> anyhow::Result<Vec<(String, Option<AuthKey>)>> {
    let text = read_keys_text(u)?;
    Ok(text.lines().map(|l| (l.to_string(), parse_key_line(l))).filter(|(_, k)| k.is_some()).collect())
}

/// Add OpenSSH public keys to the text of an authorized_keys file.
/// **Every existing line is preserved verbatim** (comments, options, key types
/// we don't parse such as certificates or DSA). Duplicates (same fingerprint)
/// are skipped. Returns the new text and the fingerprints added.
pub fn add_keys_to_text(existing: &str, new: &str) -> anyhow::Result<(String, Vec<String>)> {
    anyhow::ensure!(new.len() <= 16 * 1024, "key too long");
    let mut known: Vec<String> = existing.lines().filter_map(parse_key_line).map(|k| k.fingerprint).collect();
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let mut added = vec![];
    for l in new.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let k = parse_key_line(l)
            .ok_or_else(|| anyhow::anyhow!("not a valid OpenSSH public key: {}", l.chars().take(40).collect::<String>()))?;
        if known.contains(&k.fingerprint) {
            continue;
        }
        out.push_str(l);
        out.push('\n');
        known.push(k.fingerprint.clone());
        added.push(k.fingerprint);
    }
    Ok((out, added))
}

/// Remove the key(s) with `fingerprint`; all other lines are kept verbatim.
pub fn remove_key_from_text(existing: &str, fingerprint: &str) -> anyhow::Result<String> {
    let mut removed = false;
    let mut out = String::with_capacity(existing.len());
    for l in existing.lines() {
        if parse_key_line(l).is_some_and(|k| k.fingerprint == fingerprint) {
            removed = true;
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    anyhow::ensure!(removed, "key not found");
    Ok(out)
}

// Security review R1: a user's home directory is controlled by that user, who
// could make `~/.ssh` or `authorized_keys` a symbolic link to a system file
// (for example /etc/shadow). So for anyone but root, the file work runs **as
// that user** (their uid and gid, no supplementary groups): a link then reaches
// only what the user could already change. Paths are passed as arguments and the
// content over stdin, never pasted into the script text.

/// Run `/bin/sh -c script` as `u`, dropping root unless `u` is root.
pub(crate) fn run_as(u: &Passwd, script: &str, args: &[&str], input: Option<&str>) -> anyhow::Result<String> {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(script).arg("tapkvm-keys").args(args);
    cmd.env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin").env("HOME", &u.home).current_dir("/");
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // Only root can switch users (netd always runs as root; tests don't).
    if u.uid != 0 && unsafe { libc::geteuid() } == 0 {
        let (uid, gid) = (u.uid, u.gid);
        // SAFETY: only async-signal-safe libc calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::setgroups(0, std::ptr::null()) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = cmd.spawn()?;
    if let Some(text) = input {
        child.stdin.take().unwrap().write_all(text.as_bytes())?;
    }
    drop(child.stdin.take());
    let out = child.wait_with_output()?;
    anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Largest authorized_keys we read (a user could point it at something huge).
pub(crate) const MAX_KEYS_FILE: &str = "1048576";

pub(crate) const READ_KEYS_SH: &str = r#"[ -e "$1" ] || exit 0
[ -f "$1" ] || { echo "not a regular file: $1" >&2; exit 1; }
head -c "$2" -- "$1""#;

/// Written to a temporary file in the same folder, then renamed over the old
/// one, so sshd never sees a half-written file.
pub(crate) const WRITE_KEYS_SH: &str = r#"umask 077
mkdir -p -- "$1" && chmod 700 -- "$1" || exit 1
t=$(mktemp "$1/.authorized_keys.XXXXXX") || exit 1
cat > "$t" && chmod 600 -- "$t" && mv -f -- "$t" "$1/authorized_keys" || { rm -f -- "$t"; exit 1; }"#;

pub(crate) fn read_keys_text(u: &Passwd) -> anyhow::Result<String> {
    let path = keys_path(u);
    let path = path.to_str().ok_or_else(|| anyhow::anyhow!("home path is not UTF-8"))?;
    run_as(u, READ_KEYS_SH, &[path, MAX_KEYS_FILE], None)
}

pub(crate) fn write_keys_text(u: &Passwd, body: &str) -> anyhow::Result<()> {
    let dir = Path::new(&u.home).join(".ssh");
    let dir = dir.to_str().ok_or_else(|| anyhow::anyhow!("home path is not UTF-8"))?;
    run_as(u, WRITE_KEYS_SH, &[dir], Some(body))?;
    // D109: sshd (confined on Fedora/EL) must be able to read the keys.
    crate::selinux::relabel(&[Path::new(dir)], true);
    Ok(())
}

pub fn ssh_keys(name: &str) -> Res {
    ssh_keys_for(&user(name)?)
}

pub(crate) fn ssh_keys_for(u: &Passwd) -> Res {
    let keys: Vec<Value> = read_keys(u)?
        .into_iter()
        .filter_map(|(_, k)| k)
        .map(|k| json!({ "type": k.kind, "fingerprint": k.fingerprint, "comment": k.comment, "options": k.options }))
        .collect();
    Ok(json!({ "user": u.name, "path": keys_path(u), "keys": keys, "raw": read_keys_text(u).unwrap_or_default() }))
}

pub fn add_ssh_key(name: &str, key: &str) -> Res {
    add_key_for(&user(name)?, key)
}

pub(crate) fn add_key_for(u: &Passwd, key: &str) -> Res {
    let (text, added) = add_keys_to_text(&read_keys_text(u)?, key)?;
    if !added.is_empty() {
        write_keys_text(u, &text)?;
    }
    Ok(json!({ "added": added }))
}

pub async fn remove_ssh_key(name: &str, fingerprint: &str) -> Res {
    remove_ssh_key_in(&passwd(), name, fingerprint).await
}

pub(crate) async fn remove_ssh_key_in(accounts: &[Passwd], name: &str, fingerprint: &str) -> Res {
    let u = find(accounts, name)?;
    let left = remove_key_from_text(&read_keys_text(&u)?, fingerprint)?;
    if !left.lines().any(|l| parse_key_line(l).is_some()) {
        keep_a_way_in(accounts, &u).await?;
    }
    remove_key_for(&u, fingerprint)
}

/// The account `u` loses its last SSH key. Never lock everyone out: while
/// password sign-in is off, another account that can sign in must have a key
/// (the rule of [`set_ssh_settings`]). Without an answer from sshd, nothing is refused.
pub(crate) async fn keep_a_way_in(accounts: &[Passwd], u: &Passwd) -> anyhow::Result<()> {
    let Ok(sshd) = sshd_effective().await else { return Ok(()) };
    if sshd["password_auth"] != json!(false) {
        return Ok(());
    }
    let root_in = !matches!(sshd["root_login"].as_str(), Some("no" | "forced-commands-only"));
    let signs_in = |p: &Passwd| is_login_user(p) && (p.uid != 0 || root_in);
    let other = accounts.iter().any(|p| p.name != u.name && signs_in(p) && read_keys(p).is_ok_and(|k| !k.is_empty()));
    anyhow::ensure!(
        other || !signs_in(u),
        "this is the last SSH key, and SSH password login is off: add another key or turn password login on first"
    );
    Ok(())
}

pub(crate) fn remove_key_for(u: &Passwd, fingerprint: &str) -> Res {
    let text = remove_key_from_text(&read_keys_text(u)?, fingerprint)?;
    write_keys_text(u, &text)?;
    Ok(json!({}))
}

/// Encrypt an OpenSSH private key with a passphrase, in-process.
pub fn encrypt_private_key(pem: &str, passphrase: &str) -> anyhow::Result<String> {
    let k = ssh_key::PrivateKey::from_openssh(pem)?;
    let enc = k.encrypt(&mut ssh_key::getrandom::SysRng, passphrase)?;
    Ok(enc.to_openssh(ssh_key::LineEnding::LF)?.to_string())
}

/// Key types the generator offers: (name, ssh-keygen -t, -b bits, file name).
/// ed25519 is the default and the best choice; the others are for old clients
/// or policies that require them. RSA below 3072 bits isn't offered. ECDSA P-521
/// isn't offered: about 1 in 12 P-521 keys (a private value starting with a
/// zero byte) can't be passphrase-encrypted by the ssh-key
/// crate (test `key_types_and_passphrase` found it).
/// Existing P-521 public keys are still accepted.
pub const GEN_KEY_TYPES: &[(&str, &str, &str, &str)] = &[
    ("ed25519", "ed25519", "", "id_ed25519"),
    ("ecdsa-p256", "ecdsa", "256", "id_ecdsa"),
    ("ecdsa-p384", "ecdsa", "384", "id_ecdsa"),
    ("rsa-3072", "rsa", "3072", "id_rsa"),
    ("rsa-4096", "rsa", "4096", "id_rsa"),
];

/// Generate a keypair in RAM (`RUN_DIR`, tmpfs), return the private key once
/// and delete it. The optional passphrase is applied in-process (pure Rust,
/// bcrypt-pbkdf + AES-256-CTR, the OpenSSH default), so it never appears on a
/// command line or in a process list.
pub async fn ssh_keygen(name: &str, comment: &str, authorize: bool, key_type: &str, passphrase: &str) -> Res {
    ssh_keygen_in(Path::new(RUN_DIR), &user(name)?, comment, authorize, key_type, passphrase).await
}

/// [`ssh_keygen`] for account `u`, working in `run_dir` (RAM).
pub(crate) async fn ssh_keygen_in(run_dir: &Path, u: &Passwd, comment: &str, authorize: bool, key_type: &str, passphrase: &str) -> Res {
    let name = u.name.as_str();
    let kt = if key_type.is_empty() { "ed25519" } else { key_type };
    let (_, t, bits, file) = *GEN_KEY_TYPES.iter().find(|k| k.0 == kt).ok_or_else(|| anyhow::anyhow!("unknown key type {kt}"))?;
    anyhow::ensure!(passphrase.is_empty() || (8..=128).contains(&passphrase.chars().count()), "passphrase: 8–128 characters, or none");
    let dir = run_dir.join(format!("keygen-{}", crate::auth::new_token()));
    std::fs::create_dir_all(&dir)?;
    let f = dir.join(file);
    let comment: String = comment.chars().filter(|c| !c.is_control()).take(64).collect();
    let comment = if comment.is_empty() { format!("{name}@tapkvm") } else { comment };
    let res = async {
        let mut args = vec!["-q", "-t", t, "-N", "", "-C", &comment, "-f", f.to_str().unwrap()];
        if !bits.is_empty() {
            args.extend(["-b", bits]);
        }
        // RSA 4096 can take a minute on a Pi Zero.
        run("ssh-keygen", &args, crate::netctl::SSH_KEYGEN_SECS).await?;
        let mut private = std::fs::read_to_string(&f)?;
        if !passphrase.is_empty() {
            private = encrypt_private_key(&private, passphrase)?;
        }
        let public = std::fs::read_to_string(f.with_extension("pub"))?.trim().to_string();
        Ok::<_, anyhow::Error>((private, public))
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    let (private, public) = res?;
    if authorize {
        add_key_for(u, &public)?;
    }
    let fp = parse_key_line(&public).map(|k| k.fingerprint).unwrap_or_default();
    Ok(
        json!({ "private_key": private, "public_key": public, "fingerprint": fp, "authorized": authorize, "file_name": file, "encrypted": !passphrase.is_empty() }),
    )
}

/// Effective sshd settings (`sshd -T`).
pub async fn sshd_effective() -> Res {
    let out = run("sshd", &["-T"], 10).await?;
    let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(&format!("{k} ")).map(|v| v.trim().to_string()));
    Ok(json!({
        "password_auth": get("passwordauthentication").map(|v| v == "yes"),
        "root_login": get("permitrootlogin"),
        "port": get("port"),
    }))
}

pub async fn set_ssh_settings(password_auth: Option<bool>, root_login: Option<&str>) -> Res {
    set_ssh_settings_in(Path::new(SSHD_DROPIN), passwd, Path::new("/run/systemd/system"), password_auth, root_login).await
}

/// [`set_ssh_settings`] with TapKVM's sshd drop-in at `dropin`, the accounts
/// from `accounts` (read only when password login is turned off) and the
/// systemd marker folder for [`reload_sshd_in`].
pub(crate) async fn set_ssh_settings_in(
    dropin: &Path,
    accounts: impl FnOnce() -> Vec<Passwd>,
    systemd_dir: &Path,
    password_auth: Option<bool>,
    root_login: Option<&str>,
) -> Res {
    if let Some(r) = root_login {
        anyhow::ensure!(["yes", "no", "prohibit-password"].contains(&r), "root_login must be yes, no or prohibit-password");
    }
    // Never lock everyone out: turning password login off requires at least one usable key.
    if password_auth == Some(false) {
        let any_key = accounts().iter().filter(|p| is_login_user(p)).any(|p| read_keys(p).map(|k| !k.is_empty()).unwrap_or(false));
        anyhow::ensure!(any_key, "refusing to disable password login: no user has an SSH key in authorized_keys yet");
    }
    let previous = std::fs::read_to_string(dropin).ok();
    let mut pa = None;
    let mut rl = None;
    for l in previous.as_deref().unwrap_or("").lines() {
        if let Some(v) = l.strip_prefix("PasswordAuthentication ") {
            pa = Some(v.trim() == "yes");
        }
        if let Some(v) = l.strip_prefix("PermitRootLogin ") {
            rl = Some(v.trim().to_string());
        }
    }
    let pa = password_auth.or(pa);
    let rl = root_login.map(String::from).or(rl);
    let mut body = String::from("# Managed by TapKVM (web GUI > SSH). Manual edits are overwritten.\n");
    if let Some(p) = pa {
        body.push_str(&format!(
            "PasswordAuthentication {}\nKbdInteractiveAuthentication {}\n",
            if p { "yes" } else { "no" },
            if p { "yes" } else { "no" }
        ));
    }
    if let Some(r) = &rl {
        body.push_str(&format!("PermitRootLogin {r}\n"));
    }
    if let Some(d) = dropin.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(dropin, body)?;
    crate::selinux::relabel(&[dropin], false);
    if let Err(e) = run("sshd", &["-t"], 10).await {
        match previous {
            Some(p) => std::fs::write(dropin, p)?,
            None => {
                let _ = std::fs::remove_file(dropin);
            }
        }
        anyhow::bail!("sshd rejected the configuration (reverted): {e}");
    }
    reload_sshd_in(systemd_dir).await.map_err(|e| anyhow::anyhow!("{e} (settings written to {})", dropin.display()))?;
    sshd_effective().await
}

/// Make sshd read its configuration again: the one way every feature does it
/// (SSH page, hardening, restore; external audit PORT-7). Reload keeps existing
/// sessions alive. `try-reload-or-restart` is fine when sshd isn't running yet
/// (socket-activated ssh on Ubuntu 24.04+: the next connection reads the new
/// settings). The unit is `ssh` on Debian/Ubuntu and `sshd` elsewhere; the
/// second is tried only if the first fails. Without systemd (containers),
/// signal sshd directly.
pub async fn reload_sshd() -> anyhow::Result<()> {
    reload_sshd_in(Path::new("/run/systemd/system")).await
}

/// [`reload_sshd`]; `systemd_dir` exists when systemd runs the system.
pub(crate) async fn reload_sshd_in(systemd_dir: &Path) -> anyhow::Result<()> {
    if run("systemctl", &["try-reload-or-restart", "ssh"], 20).await.is_ok()
        || run("systemctl", &["try-reload-or-restart", "sshd"], 20).await.is_ok()
    {
        return Ok(());
    }
    if systemd_dir.exists() {
        anyhow::bail!("could not reload sshd");
    }
    let _ = run("pkill", &["-HUP", "-x", "sshd"], 5).await;
    Ok(())
}

/// Keys, key generation and sshd settings for an account whose home is a
/// folder of the test's own; sshd and systemctl are scripted (D142).
#[cfg(test)]
mod account_tests {
    use super::*;
    use crate::netd::nm::script::Script;

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl t@x";

    fn home(tag: &str) -> (PathBuf, Passwd) {
        let d = crate::testtmp::dir(&format!("ssh-acct-{tag}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home")).unwrap();
        let u = Passwd {
            name: "t".into(),
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
            home: d.join("home").to_string_lossy().into_owned(),
            shell: "/bin/sh".into(),
        };
        (d, u)
    }

    async fn with<F: std::future::Future>(s: &std::sync::Arc<Script>, f: F) -> F::Output {
        crate::netd::nm::with_runner(s.clone(), f).await
    }

    #[test]
    fn keys_are_listed_added_once_and_removed_by_fingerprint() {
        let (_d, u) = home("keys");
        let v = ssh_keys_for(&u).unwrap();
        assert_eq!((v["keys"].clone(), v["raw"].clone(), v["user"].clone()), (json!([]), json!(""), json!("t")));
        let fp = parse_key_line(KEY).unwrap().fingerprint;
        assert_eq!(add_key_for(&u, KEY).unwrap()["added"], json!([fp]));
        assert_eq!(add_key_for(&u, &format!("# a comment\n{KEY}\n")).unwrap()["added"], json!([]), "already there");
        let with_options = format!("from=\"10.0.0.0/8\" {KEY}2");
        // Same key bytes, so the same fingerprint: not added twice either.
        assert_eq!(add_key_for(&u, &with_options).unwrap()["added"], json!([]));
        let v = ssh_keys_for(&u).unwrap();
        assert_eq!(v["keys"][0]["type"], "ssh-ed25519");
        assert_eq!(v["keys"][0]["comment"], "t@x");
        assert_eq!(v["path"], Path::new(&u.home).join(".ssh/authorized_keys").to_string_lossy().as_ref());
        assert!(add_key_for(&u, "ssh-ed25519 not-base64!").unwrap_err().to_string().contains("not a valid OpenSSH public key"));
        remove_key_for(&u, &fp).unwrap();
        assert_eq!(ssh_keys_for(&u).unwrap()["keys"], json!([]));
        assert!(remove_key_for(&u, &fp).unwrap_err().to_string().contains("key not found"));
        // An account that doesn't exist: refused by name.
        assert!(ssh_keys("no-such-user-x").is_err() && add_ssh_key("no-such-user-x", KEY).is_err());
    }

    /// With password sign-in off, the last SSH key is the only way in: it
    /// stays. This is the rule of [`set_ssh_settings`] from the other side.
    #[tokio::test]
    async fn the_last_key_stays_while_password_sign_in_is_off() {
        const OTHER: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB second";
        let off = "passwordauthentication no\npermitrootlogin no\n";
        let fp = parse_key_line(KEY).unwrap().fingerprint;
        let (_d, mut u) = home("lastkey");
        let (_d2, mut v) = home("lastkey2");
        (u.uid, v.uid) = (u.uid.max(1000), v.uid.max(1000));
        v.name = "v".into();
        let two = [u.clone(), v.clone()];
        let s = Script::new(&[("sshd -T", Ok(off)), ("userdel", Ok(""))]);
        let last = |r: Res| {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("last SSH key"), "{e}");
        };
        add_key_for(&u, KEY).unwrap();
        last(with(&s, remove_ssh_key_in(&two, "t", &fp)).await);
        last(with(&s, delete_linux_user_in(&two, "t", true)).await);
        assert_eq!(read_keys(&u).unwrap().len(), 1, "kept");
        assert!(!s.calls().iter().any(|c| c.starts_with("userdel")), "{:?}", s.calls());
        // A wrong name or key still says so.
        assert!(with(&s, remove_ssh_key_in(&two, "no-such-user-x", &fp)).await.unwrap_err().to_string().contains("no such user"));
        assert!(with(&s, remove_ssh_key_in(&two, "t", "SHA256:x")).await.unwrap_err().to_string().contains("key not found"));
        // An account without a key was never the way in.
        with(&s, delete_linux_user_in(&two, "v", true)).await.unwrap();
        // A second key of the same account.
        add_key_for(&u, OTHER).unwrap();
        with(&s, remove_ssh_key_in(&two, "t", &fp)).await.unwrap();
        // The key of another account.
        add_key_for(&v, KEY).unwrap();
        with(&s, delete_linux_user_in(&two, "t", false)).await.unwrap();
        with(&s, remove_ssh_key_in(&two, "t", &parse_key_line(OTHER).unwrap().fingerprint)).await.unwrap();
        // The key of an account that cannot sign in does not count.
        let none = [Passwd { shell: "/usr/sbin/nologin".into(), ..u.clone() }, v.clone()];
        add_key_for(&u, KEY).unwrap();
        last(with(&s, remove_ssh_key_in(&none, "v", &fp)).await);
        // The key of root counts only if sshd lets root in.
        let root = [Passwd { name: "root".into(), uid: 0, ..u.clone() }, v.clone()];
        if unsafe { libc::getuid() } != 0 {
            last(with(&s, remove_ssh_key_in(&root, "v", &fp)).await);
        }
        // With password sign-in on, or no sshd that answers, nothing is refused.
        for reply in [Ok("passwordauthentication yes\n"), Err("no sshd")] {
            s.set("sshd -T", reply);
            with(&s, remove_ssh_key_in(&none, "v", &fp)).await.unwrap();
            add_key_for(&v, KEY).unwrap();
        }
    }

    #[tokio::test]
    async fn a_generated_key_is_returned_once_and_can_be_authorized() {
        crate::testtmp::need_tool("ssh-keygen");
        let (d, u) = home("keygen");
        let run = d.join("run");
        std::fs::create_dir_all(&run).unwrap();
        let v = ssh_keygen_in(&run, &u, "laptop\u{7}\nkey", true, "", "").await.unwrap();
        assert!(v["private_key"].as_str().unwrap().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        let public = v["public_key"].as_str().unwrap();
        assert!(public.starts_with("ssh-ed25519 ") && public.ends_with(" laptopkey"), "control characters dropped: {public}");
        assert_eq!(v["fingerprint"], parse_key_line(public).unwrap().fingerprint.as_str());
        assert_eq!(
            (v["file_name"].as_str(), v["authorized"].as_bool(), v["encrypted"].as_bool()),
            (Some("id_ed25519"), Some(true), Some(false))
        );
        assert!(read_keys_text(&u).unwrap().contains(public), "authorized for the account");
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0, "nothing of the key is left on disk");
        // With a passphrase, not authorized, default comment.
        let v = ssh_keygen_in(&run, &u, "", false, "ed25519", "correct horse").await.unwrap();
        assert_eq!((v["encrypted"].as_bool(), v["authorized"].as_bool()), (Some(true), Some(false)));
        assert!(v["public_key"].as_str().unwrap().ends_with(" t@tapkvm"));
        assert_eq!(read_keys(&u).unwrap().len(), 1);
        // Refused before anything runs.
        assert!(ssh_keygen_in(&run, &u, "", false, "dsa", "").await.unwrap_err().to_string().contains("unknown key type dsa"));
        assert!(ssh_keygen_in(&run, &u, "", false, "", "short").await.unwrap_err().to_string().contains("8–128"));
        // ssh-keygen failing: an error, and the folder is gone.
        let s = Script::new(&[("ssh-keygen", Err("out of entropy"))]);
        let e = with(&s, ssh_keygen_in(&run, &u, "", false, "rsa-3072", "")).await.unwrap_err().to_string();
        assert_eq!(e, "out of entropy");
        assert!(s.calls()[0].contains("-t rsa") && s.calls()[0].ends_with("-b 3072"), "{:?}", s.calls());
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
    }

    const SSHD_T: &str = "port 2222\npasswordauthentication no\npermitrootlogin prohibit-password\n";

    #[tokio::test]
    async fn effective_sshd_settings_come_from_sshd_itself() {
        let s = Script::new(&[("sshd -T", Ok(SSHD_T))]);
        let v = with(&s, sshd_effective()).await.unwrap();
        assert_eq!(v, json!({ "password_auth": false, "root_login": "prohibit-password", "port": "2222" }));
        let s = Script::new(&[]);
        assert!(with(&s, sshd_effective()).await.is_err());
    }

    #[tokio::test]
    async fn sshd_settings_are_written_checked_and_never_lock_everyone_out() {
        let (d, u) = home("sshd");
        let dropin = d.join("etc/ssh/sshd_config.d/10-tapkvm.conf");
        let no_systemd = d.join("no-systemd");
        let s = Script::new(&[("sshd -T", Ok(SSHD_T)), ("sshd -t", Ok("")), ("systemctl try-reload-or-restart ssh", Ok(""))]);
        let accounts = || vec![u.clone()];
        let set = |pa: Option<bool>, rl: Option<&'static str>| with(&s, set_ssh_settings_in(&dropin, accounts, &no_systemd, pa, rl));
        assert!(set(None, Some("sometimes")).await.unwrap_err().to_string().contains("root_login must be"));
        // Nobody has a key: password login stays on.
        let e = set(Some(false), None).await.unwrap_err().to_string();
        assert!(e.contains("refusing to disable password login"), "{e}");
        assert!(!dropin.exists());
        // With a key it can go off; the answer is what sshd now uses.
        add_key_for(&u, KEY).unwrap();
        let v = set(Some(false), None).await.unwrap();
        assert_eq!(v["port"], "2222");
        let text = std::fs::read_to_string(&dropin).unwrap();
        assert!(
            text.starts_with("# Managed by TapKVM") && text.contains("PasswordAuthentication no\nKbdInteractiveAuthentication no\n"),
            "{text}"
        );
        assert!(!text.contains("PermitRootLogin"));
        // A later change keeps what was set before.
        set(None, Some("prohibit-password")).await.unwrap();
        let text = std::fs::read_to_string(&dropin).unwrap();
        assert!(text.contains("PasswordAuthentication no\n") && text.contains("PermitRootLogin prohibit-password\n"), "{text}");
        set(Some(true), None).await.unwrap();
        let text = std::fs::read_to_string(&dropin).unwrap();
        assert!(
            text.contains("PasswordAuthentication yes\nKbdInteractiveAuthentication yes\n")
                && text.contains("PermitRootLogin prohibit-password")
        );
        // sshd rejects it: the previous file comes back.
        s.set("sshd -t", Err("Bad configuration option"));
        let e = set(None, Some("no")).await.unwrap_err().to_string();
        assert!(e.contains("sshd rejected the configuration (reverted): Bad configuration option"), "{e}");
        assert_eq!(std::fs::read_to_string(&dropin).unwrap(), text);
        // ... or, with no previous file, none is left.
        std::fs::remove_file(&dropin).unwrap();
        assert!(set(None, Some("no")).await.is_err());
        assert!(!dropin.exists());
        // Written but sshd can't be told: said, with where the settings are.
        s.set("sshd -t", Ok(""));
        s.set("systemctl", Err("Unit ssh.service not found"));
        std::fs::create_dir_all(d.join("systemd")).unwrap();
        let e = with(&s, set_ssh_settings_in(&dropin, accounts, &d.join("systemd"), None, Some("no"))).await.unwrap_err().to_string();
        assert!(e.contains("could not reload sshd (settings written to") && e.contains("10-tapkvm.conf"), "{e}");
    }

    #[tokio::test]
    async fn sshd_is_reloaded_by_its_unit_name_or_signalled_without_systemd() {
        let d = crate::testtmp::dir("ssh-reload");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("systemd")).unwrap();
        let s = Script::new(&[("systemctl try-reload-or-restart ssh", Ok(""))]);
        with(&s, reload_sshd_in(&d.join("systemd"))).await.unwrap();
        assert_eq!(s.calls(), ["systemctl try-reload-or-restart ssh"]);
        let s = Script::new(&[("systemctl try-reload-or-restart sshd", Ok(""))]);
        with(&s, reload_sshd_in(&d.join("systemd"))).await.unwrap();
        assert_eq!(s.calls().len(), 2, "Debian's name first, then the others'");
        let s = Script::new(&[]);
        assert!(with(&s, reload_sshd_in(&d.join("systemd"))).await.is_err());
        with(&s, reload_sshd_in(&d.join("none"))).await.unwrap();
        assert_eq!(s.calls().last().unwrap(), "pkill -HUP -x sshd", "a container: signal sshd itself");
    }
}
