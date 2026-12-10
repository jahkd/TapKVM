//! Root-level admin operations, executed **only** inside `tapkvm-server netd`
//! (DECISIONS.md D20, D22, D24). The web server never touches these paths itself.
//!
//! * SSH: authorized_keys for root and login users, ed25519 keygen (in RAM,
//!   private key returned once), sshd settings (drop-in, validated with `sshd -t`,
//!   refuses settings that would lock everyone out).
//! * Linux users: create/delete, password, sudo membership.
//! * File manager: whole filesystem, streamed transfers, atomic uploads.
//! * Backup/restore, diagnostics bundle, server self-update with rollback.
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
const MAX_UPDATE: u64 = 64 * 1024 * 1024;

pub type Res = anyhow::Result<Value>;

pub fn respond(r: Res) -> NetdResponse {
    match r {
        Ok(v) => NetdResponse::ok(v),
        Err(e) => NetdResponse::err(format!("{e:#}")),
    }
}

pub async fn run(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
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

async fn run_stdin(prog: &str, args: &[&str], input: &str) -> anyhow::Result<()> {
    use std::process::Stdio;
    let mut c = Command::new(prog).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    c.stdin.take().unwrap().write_all(input.as_bytes()).await?;
    let out = tokio::time::timeout(Duration::from_secs(30), c.wait_with_output()).await??;
    anyhow::ensure!(out.status.success(), "{prog} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

// ===================================================================== users

#[derive(Debug, Clone)]
pub struct Passwd {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
}

pub fn parse_passwd(text: &str) -> Vec<Passwd> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 7).then(|| Passwd {
                name: f[0].into(),
                uid: f[2].parse().unwrap_or(u32::MAX),
                gid: f[3].parse().unwrap_or(u32::MAX),
                home: f[5].into(),
                shell: f[6].into(),
            })
        })
        .collect()
}

pub fn passwd() -> Vec<Passwd> {
    parse_passwd(&std::fs::read_to_string("/etc/passwd").unwrap_or_default())
}

pub fn is_login_user(p: &Passwd) -> bool {
    p.uid == 0 || ((1000..65534).contains(&p.uid) && !p.shell.ends_with("nologin") && !p.shell.ends_with("false"))
}

pub fn user(name: &str) -> anyhow::Result<Passwd> {
    passwd().into_iter().find(|p| p.name == name).ok_or_else(|| anyhow::anyhow!("no such user '{name}'"))
}

pub fn group_members(group: &str) -> Vec<String> {
    std::fs::read_to_string("/etc/group")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(&format!("{group}:")))
        .and_then(|l| l.split(':').nth(3))
        .map(|m| m.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

pub fn valid_linux_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some('a'..='z' | '_'))
        && n.len() <= 32
        && c.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

fn valid_unix_password(p: &str) -> anyhow::Result<()> {
    anyhow::ensure!(p.len() >= 8 && p.len() <= 256, "password must be 8–256 characters");
    anyhow::ensure!(!p.contains(['\n', '\r', ':']), "password must not contain ':' or line breaks");
    Ok(())
}

pub async fn linux_users() -> Res {
    let sudo = group_members("sudo");
    let nopw = crate::netd_compliance::nopasswd_users();
    let users: Vec<Value> = passwd()
        .iter()
        .filter(|p| is_login_user(p))
        .map(|p| {
            let keys = read_keys(p).map(|k| k.len()).unwrap_or(0);
            json!({ "name": p.name, "uid": p.uid, "home": p.home, "shell": p.shell, "sudo": p.uid == 0 || sudo.contains(&p.name), "nopasswd": nopw.contains(&p.name), "keys": keys })
        })
        .collect();
    Ok(json!({ "users": users, "sshd": sshd_effective().await.unwrap_or(Value::Null) }))
}

pub async fn create_linux_user(name: &str, password: Option<&str>, sudo: bool) -> Res {
    anyhow::ensure!(valid_linux_name(name), "invalid name (lowercase letters, digits, _ and -; start with a letter)");
    anyhow::ensure!(user(name).is_err(), "user '{name}' already exists");
    if let Some(p) = password {
        valid_unix_password(p)?;
    }
    run("useradd", &["-m", "-s", "/bin/bash", name], 30).await?;
    if sudo {
        run("usermod", &["-aG", "sudo", name], 30).await?;
    }
    if let Some(p) = password {
        run_stdin("chpasswd", &[], &format!("{name}:{p}\n")).await?;
    }
    Ok(json!({ "name": name }))
}

pub async fn delete_linux_user(name: &str, remove_home: bool) -> Res {
    let u = user(name)?;
    anyhow::ensure!(u.uid >= 1000, "refusing to delete system account '{name}'");
    anyhow::ensure!(name != "tapkvm", "refusing to delete the service account");
    let mut args = vec![];
    if remove_home {
        args.push("-r");
    }
    args.push(name);
    run("userdel", &args, 60).await?;
    Ok(json!({}))
}

pub async fn set_linux_password(name: &str, password: &str) -> Res {
    user(name)?;
    valid_unix_password(password)?;
    run_stdin("chpasswd", &[], &format!("{name}:{password}\n")).await?;
    Ok(json!({}))
}

// ====================================================================== SSH

const KEY_TYPES: &[&str] = &[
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

fn keys_path(u: &Passwd) -> PathBuf {
    Path::new(&u.home).join(".ssh").join("authorized_keys")
}

fn read_keys(u: &Passwd) -> anyhow::Result<Vec<(String, Option<AuthKey>)>> {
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
fn run_as(u: &Passwd, script: &str, args: &[&str], input: Option<&str>) -> anyhow::Result<String> {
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
const MAX_KEYS_FILE: &str = "1048576";

const READ_KEYS_SH: &str = r#"[ -e "$1" ] || exit 0
[ -f "$1" ] || { echo "not a regular file: $1" >&2; exit 1; }
head -c "$2" -- "$1""#;

/// Written to a temporary file in the same folder, then renamed over the old
/// one, so sshd never sees a half-written file.
const WRITE_KEYS_SH: &str = r#"umask 077
mkdir -p -- "$1" && chmod 700 -- "$1" || exit 1
t=$(mktemp "$1/.authorized_keys.XXXXXX") || exit 1
cat > "$t" && chmod 600 -- "$t" && mv -f -- "$t" "$1/authorized_keys" || { rm -f -- "$t"; exit 1; }"#;

fn read_keys_text(u: &Passwd) -> anyhow::Result<String> {
    let path = keys_path(u);
    let path = path.to_str().ok_or_else(|| anyhow::anyhow!("home path is not UTF-8"))?;
    run_as(u, READ_KEYS_SH, &[path, MAX_KEYS_FILE], None)
}

fn write_keys_text(u: &Passwd, body: &str) -> anyhow::Result<()> {
    let dir = Path::new(&u.home).join(".ssh");
    let dir = dir.to_str().ok_or_else(|| anyhow::anyhow!("home path is not UTF-8"))?;
    run_as(u, WRITE_KEYS_SH, &[dir], Some(body))?;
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
    if let Err(e) = run("sshd", &["-t"], 10).await {
        match previous {
            Some(p) => std::fs::write(SSHD_DROPIN, p)?,
            None => {
                let _ = std::fs::remove_file(SSHD_DROPIN);
            }
        }
        anyhow::bail!("sshd rejected the configuration (reverted): {e}");
    }
    // Reload keeps existing sessions alive. Without systemd (containers), signal sshd directly.
    if run("systemctl", &["reload", "ssh"], 20).await.is_err() && run("systemctl", &["reload", "sshd"], 20).await.is_err() {
        if Path::new("/run/systemd/system").exists() {
            anyhow::bail!("could not reload sshd (settings written to {SSHD_DROPIN})");
        }
        let _ = run("pkill", &["-HUP", "-x", "sshd"], 5).await;
    }
    sshd_effective().await
}

// ===================================================================== files

/// Absolute, normalised path without `..`.
pub fn clean_path(p: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(p);
    anyhow::ensure!(path.is_absolute(), "path must be absolute");
    let mut out = PathBuf::from("/");
    for c in path.components() {
        match c {
            Component::RootDir => {}
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            Component::ParentDir => anyhow::bail!("'..' is not allowed"),
            Component::Prefix(_) => anyhow::bail!("bad path"),
        }
    }
    Ok(out)
}

const PROTECTED: &[&str] =
    &["/", "/bin", "/boot", "/boot/firmware", "/dev", "/etc", "/home", "/lib", "/proc", "/root", "/run", "/sbin", "/sys", "/usr", "/var"];

fn mode_string(m: u32) -> String {
    let mut s = String::new();
    for shift in [6, 3, 0] {
        let b = (m >> shift) & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

pub fn list_dir(p: &str) -> Res {
    use std::os::unix::fs::MetadataExt;
    let path = clean_path(p)?;
    let users = passwd();
    let owner = |uid: u32| users.iter().find(|u| u.uid == uid).map(|u| u.name.clone()).unwrap_or_else(|| uid.to_string());
    let mut entries = vec![];
    for e in std::fs::read_dir(&path)? {
        let e = e?;
        let lmd = match e.path().symlink_metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_link = lmd.file_type().is_symlink();
        let md = if is_link { std::fs::metadata(e.path()).unwrap_or(lmd.clone()) } else { lmd.clone() };
        let kind = if md.is_dir() {
            "dir"
        } else if md.is_file() {
            "file"
        } else {
            "other"
        };
        entries.push(json!({
            "name": e.file_name().to_string_lossy(),
            "kind": kind,
            "link": is_link.then(|| std::fs::read_link(e.path()).ok().map(|t| t.to_string_lossy().into_owned())).flatten(),
            "size": md.len(),
            "mtime": md.mtime(),
            "mode": mode_string(md.mode()),
            "owner": owner(md.uid()),
        }));
    }
    entries.sort_by(|a, b| {
        (a["kind"] != "dir")
            .cmp(&(b["kind"] != "dir"))
            .then_with(|| a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase()))
    });
    Ok(json!({ "path": path, "entries": entries }))
}

pub fn mkdir(p: &str) -> Res {
    let path = clean_path(p)?;
    std::fs::create_dir_all(&path)?;
    Ok(json!({ "path": path }))
}

pub fn rename(from: &str, to: &str) -> Res {
    let (f, t) = (clean_path(from)?, clean_path(to)?);
    anyhow::ensure!(!PROTECTED.contains(&f.to_str().unwrap_or("")), "refusing to rename {}", f.display());
    anyhow::ensure!(!t.exists(), "{} already exists", t.display());
    std::fs::rename(&f, &t)?;
    Ok(json!({ "path": t }))
}

pub fn delete(p: &str, recursive: bool) -> Res {
    let path = clean_path(p)?;
    anyhow::ensure!(!PROTECTED.contains(&path.to_str().unwrap_or("")), "refusing to delete {}", path.display());
    let md = path.symlink_metadata()?;
    if md.is_dir() {
        if recursive {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_dir(&path).map_err(|e| anyhow::anyhow!("{e} (folder not empty? tick 'recursive')"))?;
        }
    } else {
        std::fs::remove_file(&path)?;
    }
    Ok(json!({}))
}

async fn write_header<W: AsyncWrite + Unpin>(w: &mut W, r: NetdResponse) -> std::io::Result<()> {
    let mut line = serde_json::to_string(&r).unwrap_or_default();
    line.push('\n');
    w.write_all(line.as_bytes()).await
}

/// Stream a child process's stdout (e.g. `tar czf -`) after an OK header.
async fn stream_cmd<W: AsyncWrite + Unpin>(w: &mut W, header: Value, prog: &str, args: &[&str]) -> std::io::Result<()> {
    use std::process::Stdio;
    let mut c = match Command::new(prog).args(args).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn() {
        Ok(c) => c,
        Err(e) => return write_header(w, NetdResponse::err(format!("{prog}: {e}"))).await,
    };
    write_header(w, NetdResponse::ok(header)).await?;
    let mut out = c.stdout.take().unwrap();
    tokio::io::copy(&mut out, w).await?;
    let _ = c.wait().await;
    w.flush().await
}

pub async fn download<W: AsyncWrite + Unpin>(p: &str, w: &mut W) -> std::io::Result<()> {
    let path = match clean_path(p) {
        Ok(p) => p,
        Err(e) => return write_header(w, NetdResponse::err(e)).await,
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "root".into());
    match std::fs::metadata(&path) {
        Ok(md) if md.is_dir() => {
            let parent = path.parent().unwrap_or(Path::new("/")).to_string_lossy().into_owned();
            stream_cmd(w, json!({ "name": format!("{name}.tar.gz"), "size": null }), "tar", &["-C", &parent, "-czf", "-", &name]).await
        }
        Ok(md) => match tokio::fs::File::open(&path).await {
            Ok(mut f) => {
                write_header(w, NetdResponse::ok(json!({ "name": name, "size": md.len() }))).await?;
                tokio::io::copy(&mut f, w).await?;
                w.flush().await
            }
            Err(e) => write_header(w, NetdResponse::err(e)).await,
        },
        Err(e) => write_header(w, NetdResponse::err(e)).await,
    }
}

/// Receive exactly `size` bytes into `dest` atomically (temp file + rename).
async fn receive<R: AsyncBufRead + Unpin>(r: &mut R, size: u64, dest: &Path) -> anyhow::Result<()> {
    let dir = dest.parent().ok_or_else(|| anyhow::anyhow!("bad destination"))?;
    // Random name, created exclusively and without following links (security
    // review R2: a fixed name in a user-writable folder could be pre-created as
    // a link to a system file, which root would then write through).
    let tmp = dir.join(format!(".tapkvm-upload-{:016x}", rand::random::<u64>()));
    let res = async {
        let mut f =
            tokio::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&tmp).await?;
        let n = tokio::io::copy(&mut r.take(size), &mut f).await?;
        anyhow::ensure!(n == size, "upload incomplete ({n} of {size} bytes)");
        f.sync_all().await?;
        Ok(())
    }
    .await;
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return res;
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Drain an upload we refuse, so the client isn't stuck writing.
async fn drain<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) {
    let _ = tokio::io::copy(&mut r.take(size), &mut tokio::io::sink()).await;
}

pub async fn upload<R: AsyncBufRead + Unpin>(r: &mut R, p: &str, size: u64, overwrite: bool) -> Res {
    let path = match clean_path(p) {
        Ok(p) => p,
        Err(e) => {
            drain(r, size).await;
            return Err(e);
        }
    };
    if path.exists() && !overwrite {
        drain(r, size).await;
        anyhow::bail!("{} already exists", path.display());
    }
    if path.is_dir() {
        drain(r, size).await;
        anyhow::bail!("{} is a directory", path.display());
    }
    receive(r, size, &path).await?;
    Ok(json!({ "path": path, "size": size }))
}

// ======================================================== backup / restore

/// What a backup contains (relative to /).
pub const BACKUP_PATHS: &[&str] = &[
    "etc/tapkvm",
    "var/lib/tapkvm/cert.pem",
    "var/lib/tapkvm/key.pem",
    "etc/NetworkManager/system-connections",
    "etc/ssh/sshd_config.d/10-tapkvm.conf",
];

/// Every entry of a backup must be a regular file or a folder (security review
/// R3: a hard or symbolic link in a crafted archive could make the restore
/// overwrite any file on the system). `verbose` is the output of `tar -tvzf`,
/// whose first character per line is the entry type (`-` file, `d` folder,
/// `l` symlink, `h` hard link, `c`/`b`/`p` devices and FIFOs).
pub fn restore_types_ok(verbose: &str) -> Result<(), String> {
    match verbose.lines().find(|l| !matches!(l.chars().next(), Some('-' | 'd'))) {
        Some(bad) => Err(format!("backup contains a link or special file: {}", bad.chars().take(120).collect::<String>())),
        None => Ok(()),
    }
}

pub fn restore_entry_allowed(e: &str) -> bool {
    let e = e.trim_start_matches("./");
    !e.contains("..")
        && (e == "var/lib/tapkvm/tapkvm.db"
            || e == "var/lib/tapkvm/"
            || e == "var/lib/"
            || e == "var/"
            || e == "etc/"
            || e == "etc/ssh/"
            || e == "etc/ssh/sshd_config.d/"
            || e == "etc/NetworkManager/"
            || BACKUP_PATHS.iter().any(|p| e == *p || e.starts_with(&format!("{p}/")) || e == format!("{p}/")))
}

/// `tar` arguments for a backup written to `out` (`-` = stdout).
fn backup_args(db_snapshot: &str, out: &str) -> Vec<String> {
    let snap = db_snapshot.trim_start_matches('/').to_string();
    let mut args: Vec<String> = vec!["-C".into(), "/".into(), "-czf".into(), out.into(), "--ignore-failed-read".into()];
    args.push(format!("--transform=s|^{}$|var/lib/tapkvm/tapkvm.db|", regex_escape(&snap)));
    for p in BACKUP_PATHS {
        if Path::new("/").join(p).exists() {
            args.push((*p).into());
        }
    }
    if Path::new("/").join(&snap).exists() {
        args.push(snap);
    }
    args
}

/// Directories scheduled backups may never go to.
fn backup_dir_allowed(dir: &str) -> bool {
    let p = Path::new(dir);
    p.is_absolute()
        && !dir.contains("..")
        && !["/proc", "/sys", "/dev", "/run", "/boot", "/etc", "/usr", "/bin", "/sbin", "/lib"]
            .iter()
            .any(|b| dir == *b || dir.starts_with(&format!("{b}/")))
        && dir != "/"
}

/// Names of existing scheduled backups in `dir` that exceed `keep` (oldest first).
pub fn backups_to_prune(names: &[String], keep: usize) -> Vec<String> {
    let mut b: Vec<&String> = names.iter().filter(|n| n.starts_with("tapkvm-backup-") && n.ends_with(".tar.gz")).collect();
    // Names end in "-<unix time>.tar.gz": sort by that number, not by text.
    let ts = |n: &str| n.trim_end_matches(".tar.gz").rsplit('-').next().and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    b.sort_by_key(|n| ts(n));
    let excess = b.len().saturating_sub(keep.max(1));
    b.into_iter().take(excess).cloned().collect()
}

/// Scheduled backup (G9): write a .tar.gz into `dir`, keep the newest `keep`.
pub async fn backup_to_dir(db_snapshot: &str, dir: &str, keep: usize) -> Res {
    use std::os::unix::fs::PermissionsExt;
    anyhow::ensure!(backup_dir_allowed(dir), "backup directory not allowed: {dir}");
    anyhow::ensure!(Path::new(dir).is_dir(), "backup directory does not exist: {dir} (is the USB drive mounted?)");
    // Never write a "backup" without the database (tar --ignore-failed-read
    // would silently skip a missing snapshot and rotation could then delete a
    // good older archive).
    anyhow::ensure!(Path::new(db_snapshot).is_file(), "database snapshot {db_snapshot} is missing; backup not written");
    let name = format!("tapkvm-backup-{}-{}.tar.gz", crate::config::hostname(), crate::db::unix_now());
    let tmp = Path::new(dir).join(format!(".{name}.part"));
    let fin = Path::new(dir).join(&name);
    let args = backup_args(db_snapshot, tmp.to_str().unwrap_or_default());
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    if let Err(e) = run("tar", &a, 300).await {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // Make sure it is on the medium before we call it done (USB sticks get pulled).
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, &fin)?;
    let size = std::fs::metadata(&fin)?.len();
    std::fs::set_permissions(&fin, std::fs::Permissions::from_mode(0o600))?;
    let names: Vec<String> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let mut removed = vec![];
    for old in backups_to_prune(&names, keep) {
        if std::fs::remove_file(Path::new(dir).join(&old)).is_ok() {
            removed.push(old);
        }
    }
    Ok(json!({ "path": fin.to_string_lossy(), "size": size, "removed": removed }))
}

pub async fn backup<W: AsyncWrite + Unpin>(db_snapshot: &str, w: &mut W) -> std::io::Result<()> {
    let snap = db_snapshot.trim_start_matches('/').to_string();
    let mut args: Vec<String> = vec!["-C".into(), "/".into(), "-czf".into(), "-".into(), "--ignore-failed-read".into()];
    args.push(format!("--transform=s|^{}$|var/lib/tapkvm/tapkvm.db|", regex_escape(&snap)));
    for p in BACKUP_PATHS {
        if Path::new("/").join(p).exists() {
            args.push((*p).into());
        }
    }
    if Path::new("/").join(&snap).exists() {
        args.push(snap);
    }
    let name = format!("tapkvm-backup-{}-{}.tar.gz", crate::config::hostname(), crate::db::unix_now());
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    stream_cmd(w, json!({ "name": name, "size": null }), "tar", &a).await
}

fn regex_escape(s: &str) -> String {
    s.chars().flat_map(|c| if ".[]*^$\\|".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

pub async fn restore<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) -> Res {
    if size > MAX_RESTORE {
        drain(r, size).await;
        anyhow::bail!("backup too large");
    }
    std::fs::create_dir_all(RUN_DIR)?;
    let file = Path::new(RUN_DIR).join("restore.tar.gz");
    receive(r, size, &file).await?;
    let list = run("tar", &["-tzf", file.to_str().unwrap()], 60).await;
    let list = match list {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            anyhow::bail!("not a valid backup archive: {e}");
        }
    };
    if let Some(bad) = list.lines().find(|e| !restore_entry_allowed(e)) {
        let _ = std::fs::remove_file(&file);
        anyhow::bail!("backup contains an unexpected path: {bad}");
    }
    let types = match run("tar", &["-tvzf", file.to_str().unwrap()], 60).await {
        Ok(v) => restore_types_ok(&v),
        Err(e) => Err(format!("could not list the backup: {e}")),
    };
    if let Err(e) = types {
        let _ = std::fs::remove_file(&file);
        anyhow::bail!(e);
    }
    let n = list.lines().count();
    // Apply after replying: the server is restarted in the process.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        tracing::warn!("restoring backup ({n} entries)");
        let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
        let res = run("tar", &["-C", "/", "-xzf", file.to_str().unwrap()], 120).await;
        let _ = run("sh", &["-c", "chmod 600 /etc/NetworkManager/system-connections/* 2>/dev/null; chown -R tapkvm:tapkvm /var/lib/tapkvm; chmod 600 /var/lib/tapkvm/key.pem"], 30).await;
        let _ = run("nmcli", &["connection", "reload"], 30).await;
        let _ = run("systemctl", &["start", "tapkvm-server"], 30).await;
        let _ = std::fs::remove_file(&file);
        match res {
            Ok(_) => tracing::warn!("backup restored; tapkvm-server restarted"),
            Err(e) => tracing::error!("restore failed: {e}"),
        }
    });
    Ok(json!({ "entries": n, "restarting": true }))
}

// ============================================================== diagnostics

pub async fn diagnostics<W: AsyncWrite + Unpin>(extra: Option<&str>, w: &mut W) -> std::io::Result<()> {
    let dir = Path::new(RUN_DIR).join(format!("diag-{}", crate::db::unix_now()));
    let _ = std::fs::create_dir_all(&dir);
    let cmds: &[(&str, &str)] = &[
        (
            "versions.txt",
            "uname -a; cat /etc/os-release; tapkvm-server --version 2>/dev/null || /usr/local/bin/tapkvm-server --version; gst-launch-1.0 --version",
        ),
        (
            "hardware.txt",
            "cat /proc/device-tree/model; echo; vcgencmd get_throttled; vcgencmd measure_temp; vcgencmd get_mem gpu; free -m; df -h",
        ),
        (
            "video.txt",
            "v4l2-ctl --list-devices; v4l2-ctl -d /dev/video0 --all; v4l2-ctl -d /dev/video0 --query-dv-timings; cat /proc/asound/cards",
        ),
        ("boot-config.txt", "cat /boot/firmware/config.txt 2>/dev/null || cat /boot/config.txt"),
        ("network.txt", "ip addr; ip route; nmcli general; nmcli device; nmcli connection show; iw dev"),
        ("dmesg.txt", "dmesg | tail -n 500"),
        ("journal.txt", "journalctl -b --no-pager -u tapkvm-server -u tapkvm-netd | tail -n 3000"),
        ("services.txt", "systemctl status tapkvm-server tapkvm-netd ssh NetworkManager --no-pager"),
    ];
    for (f, c) in cmds {
        let out = Command::new("sh").args(["-c", &format!("({c}) 2>&1")]).output().await;
        let _ = std::fs::write(dir.join(f), out.map(|o| o.stdout).unwrap_or_default());
    }
    if let Some(x) = extra
        && let Ok(p) = clean_path(x)
    {
        let _ = std::fs::copy(&p, dir.join("events.txt"));
    }
    let name = format!("tapkvm-diagnostics-{}-{}.tar.gz", crate::config::hostname(), crate::db::unix_now());
    let d = dir.to_string_lossy().into_owned();
    let r = stream_cmd(w, json!({ "name": name, "size": null }), "tar", &["-C", &d, "-czf", "-", "."]).await;
    let _ = std::fs::remove_dir_all(&dir);
    r
}

// =================================================================== update

pub async fn update<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) -> Res {
    use std::os::unix::fs::PermissionsExt;
    if size > MAX_UPDATE {
        drain(r, size).await;
        anyhow::bail!("file too large for an tapkvm-server binary");
    }
    std::fs::create_dir_all(RUN_DIR)?;
    let new = Path::new(RUN_DIR).join("tapkvm-server.new");
    receive(r, size, &new).await?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    // Running it proves it's a binary for this CPU (wrong arch -> exec error).
    let version = match run(new.to_str().unwrap(), &["--version"], 10).await {
        Ok(v) if v.starts_with("tapkvm-server ") => v.trim().to_string(),
        Ok(v) => {
            let _ = std::fs::remove_file(&new);
            anyhow::bail!("uploaded file is not tapkvm-server (said: {})", v.trim());
        }
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            anyhow::bail!("uploaded binary does not run on this device: {e}");
        }
    };
    let bin = bin_path();
    let prev = format!("{bin}.prev");
    std::fs::copy(&bin, &prev)?;
    let tmp = format!("{bin}.tmp");
    std::fs::copy(&new, &tmp)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&tmp, &bin)?;
    let _ = std::fs::remove_file(&new);
    let ts = crate::db::unix_now();
    // Health check + automatic rollback after 90 s (deploy/update-check.sh).
    let _ =
        run("systemd-run", &["--on-active=90", &format!("--unit=tapkvm-update-check-{ts}"), "/usr/local/lib/tapkvm/update-check.sh", &bin], 20)
            .await;
    // Restart both services via systemd (we are one of them).
    let _ =
        run("systemd-run", &["--on-active=2", &format!("--unit=tapkvm-restart-{ts}"), "systemctl", "restart", "tapkvm-netd", "tapkvm-server"], 20)
            .await;
    tracing::warn!("installed {version}; services restart in 2 s (rollback check in 90 s)");
    Ok(json!({ "version": version, "restarting": true }))
}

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
        assert_eq!(backups_to_prune(&names, 2), vec!["tapkvm-backup-pi-999.tar.gz".to_string()], "numeric, not text order");
        assert!(backups_to_prune(&names, 5).is_empty());
        assert_eq!(backups_to_prune(&names, 0).len(), 2, "always keeps at least one");
    }

    #[tokio::test]
    async fn backup_to_dir_writes_archive_and_rotates() {
        let d = std::env::temp_dir().join(format!("tapkvm-bk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("out")).unwrap();
        let snap = d.join("snap.db");
        std::fs::write(&snap, b"SQLite format 3\0fake").unwrap();
        let out = d.join("out");
        for (i, n) in ["tapkvm-backup-h-1.tar.gz", "tapkvm-backup-h-2.tar.gz"].iter().enumerate() {
            std::fs::write(out.join(n), [i as u8]).unwrap();
        }
        let r = backup_to_dir(snap.to_str().unwrap(), out.to_str().unwrap(), 2).await.unwrap();
        let path = r["path"].as_str().unwrap().to_string();
        assert!(std::path::Path::new(&path).exists());
        assert_eq!(r["removed"].as_array().unwrap().len(), 1);
        assert!(!out.join("tapkvm-backup-h-1.tar.gz").exists());
        let list = run("tar", &["-tzf", &path], 30).await.unwrap();
        assert!(list.lines().any(|l| l == "var/lib/tapkvm/tapkvm.db"), "{list}");
        assert!(backup_to_dir(snap.to_str().unwrap(), "/nonexistent-tapkvm", 2).await.is_err());
        let before = std::fs::read_dir(&out).unwrap().count();
        assert!(backup_to_dir(d.join("missing.db").to_str().unwrap(), out.to_str().unwrap(), 2).await.is_err(), "no DB, no backup");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), before, "nothing written or rotated");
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
        let existing = "# managed by hand — keep me\ncommand=\"/usr/bin/backup\",no-pty ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl backup@nas\nssh-dss AAAAB3NzaC1kc3MAAACBAP legacy@old\n\n";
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
        let d = std::env::temp_dir().join(format!("tapkvm-keys-{tag}-{}", std::process::id()));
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
        if std::process::Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("ssh-keygen not installed; skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("tapkvm-keygen-{}", std::process::id()));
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
