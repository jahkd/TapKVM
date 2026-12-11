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
    let u = user(name)?;
    let keys: Vec<Value> = read_keys(&u)?
        .into_iter()
        .filter_map(|(_, k)| k)
        .map(|k| json!({ "type": k.kind, "fingerprint": k.fingerprint, "comment": k.comment, "options": k.options }))
        .collect();
    Ok(json!({ "user": name, "path": keys_path(&u), "keys": keys, "raw": read_keys_text(&u).unwrap_or_default() }))
}

pub fn add_ssh_key(name: &str, key: &str) -> Res {
    let u = user(name)?;
    let (text, added) = add_keys_to_text(&read_keys_text(&u)?, key)?;
    if !added.is_empty() {
        write_keys_text(&u, &text)?;
    }
    Ok(json!({ "added": added }))
}

pub fn remove_ssh_key(name: &str, fingerprint: &str) -> Res {
    let u = user(name)?;
    let text = remove_key_from_text(&read_keys_text(&u)?, fingerprint)?;
    write_keys_text(&u, &text)?;
    Ok(json!({}))
}

/// Encrypt an OpenSSH private key with a passphrase, in-process.
pub fn encrypt_private_key(pem: &str, passphrase: &str) -> anyhow::Result<String> {
    let k = ssh_key::PrivateKey::from_openssh(pem)?;
    let enc = k.encrypt(&mut ssh_key::rand_core::OsRng, passphrase)?;
    Ok(enc.to_openssh(ssh_key::LineEnding::LF)?.to_string())
}

/// Key types the generator offers: (name, ssh-keygen -t, -b bits, file name).
/// ed25519 is the default and the best choice; the others are for old clients
/// or policies that require them. RSA below 3072 bits isn't offered. ECDSA P-521
/// isn't offered: about 1 in 12 P-521 keys (a private value starting with a
/// zero byte) can't be passphrase-encrypted by ssh-key 0.6, the version
/// IronRDP's dependencies allow (test `key_types_and_passphrase` found it).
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
    let u = user(name)?;
    let kt = if key_type.is_empty() { "ed25519" } else { key_type };
    let (_, t, bits, file) = *GEN_KEY_TYPES.iter().find(|k| k.0 == kt).ok_or_else(|| anyhow::anyhow!("unknown key type {kt}"))?;
    anyhow::ensure!(passphrase.is_empty() || (8..=128).contains(&passphrase.chars().count()), "passphrase: 8–128 characters, or none");
    let dir = Path::new(RUN_DIR).join(format!("keygen-{}", crate::auth::new_token()));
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
        run("ssh-keygen", &args, 300).await?;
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
        add_ssh_key(&u.name, &public)?;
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
    if let Some(r) = root_login {
        anyhow::ensure!(["yes", "no", "prohibit-password"].contains(&r), "root_login must be yes, no or prohibit-password");
    }
    // Never lock everyone out: turning password login off requires at least one usable key.
    if password_auth == Some(false) {
        let any_key = passwd().iter().filter(|p| is_login_user(p)).any(|p| read_keys(p).map(|k| !k.is_empty()).unwrap_or(false));
        anyhow::ensure!(any_key, "refusing to disable password login: no user has an SSH key in authorized_keys yet");
    }
    let previous = std::fs::read_to_string(SSHD_DROPIN).ok();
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
    std::fs::create_dir_all("/etc/ssh/sshd_config.d")?;
    std::fs::write(SSHD_DROPIN, body)?;
    crate::selinux::relabel(&[Path::new(SSHD_DROPIN)], false);
    if let Err(e) = run("sshd", &["-t"], 10).await {
        match previous {
            Some(p) => std::fs::write(SSHD_DROPIN, p)?,
            None => {
                let _ = std::fs::remove_file(SSHD_DROPIN);
            }
        }
        anyhow::bail!("sshd rejected the configuration (reverted): {e}");
    }
    reload_sshd().await.map_err(|e| anyhow::anyhow!("{e} (settings written to {SSHD_DROPIN})"))?;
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
    if run("systemctl", &["try-reload-or-restart", "ssh"], 20).await.is_ok()
        || run("systemctl", &["try-reload-or-restart", "sshd"], 20).await.is_ok()
    {
        return Ok(());
    }
    if Path::new("/run/systemd/system").exists() {
        anyhow::bail!("could not reload sshd");
    }
    let _ = run("pkill", &["-HUP", "-x", "sshd"], 5).await;
    Ok(())
}
