//! Update packages (D89).
//!
//! ```text
//! cargo xtask release-key [--key PATH]
//!     Make a signing key. The private key goes to PATH (default
//!     ~/.config/tapkvm/release-key.pk8, readable only by you, never in the
//!     repository); the public key to deploy/update-keys/<id>.pub, which the
//!     installer puts on every device as a trusted key.
//!
//! cargo xtask bundle --target TRIPLE [--binary PATH] [--key PATH] [-o FILE]
//!     Make dist/tapkvm-<version>-<target>.tapkvmpkg: the server binary (default
//!     dist/<target>/tapkvm-server) and the installer with its scripts, service
//!     files, board and OS profiles and docs, signed with the key.
//! ```

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tapkvm_pkg::{Key, Source};

use crate::root;

/// What goes into a package besides the binary: everything the installer reads
/// on the device (see scripts/setup-pi.sh and scripts/install/).
const DIRS: &[&str] = &["scripts", "deploy", "boards", "distros", "docs"];
const FILES: &[&str] = &["README.md", "LICENSE", "CHANGELOG.md"];

fn default_key() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".config/tapkvm/release-key.pk8")
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

pub fn key_cli(args: &[String]) -> Result<(), String> {
    let path = arg(args, "--key").map(PathBuf::from).unwrap_or_else(default_key);
    if path.exists() {
        return Err(format!("{} already exists; not overwriting a signing key", path.display()));
    }
    let pk8 = Key::generate().map_err(|e| e.to_string())?;
    let key = Key::from_pkcs8(&pk8).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    // Create it readable only by you from the start.
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(|e| e.to_string())?;
        f.write_all(&pk8).map_err(|e| e.to_string())?;
    }
    let pubfile = root().join("deploy/update-keys").join(format!("{}.pub", key.id()));
    fs::create_dir_all(pubfile.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(&pubfile, format!("{}\n", hex::encode(key.public()))).map_err(|e| e.to_string())?;
    println!(
        "signing key {}:\n  private: {} (keep it safe, back it up, never commit it)\n  public:  {}",
        key.id(),
        path.display(),
        pubfile.display()
    );
    Ok(())
}

/// Every regular file under `dir`, as (path relative to the repo, full path).
fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let mut entries: Vec<_> =
        fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let rel = format!("{rel}/{name}");
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if ft.is_symlink() {
            return Err(format!("{rel}: symbolic links can't go into an update package"));
        } else if ft.is_dir() {
            walk(&path, &rel, out)?;
        } else if ft.is_file() {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn git_commit() -> String {
    let run = |a: &[&str]| Command::new("git").args(a).current_dir(root()).output().ok().filter(|o| o.status.success());
    let Some(o) = run(&["rev-parse", "--short=12", "HEAD"]) else { return String::new() };
    let mut c = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if run(&["status", "--porcelain"]).is_some_and(|o| !o.stdout.is_empty()) {
        c.push_str("-dirty");
    }
    c
}

pub fn bundle_cli(args: &[String]) -> Result<(), String> {
    let target = arg(args, "--target").ok_or("--target TRIPLE is required (e.g. arm-unknown-linux-musleabihf)")?;
    let binary = arg(args, "--binary").map(PathBuf::from).unwrap_or_else(|| root().join("dist").join(&target).join("tapkvm-server"));
    let keyfile = arg(args, "--key").map(PathBuf::from).unwrap_or_else(default_key);
    let version = env!("CARGO_PKG_VERSION");
    let out = arg(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("dist").join(format!("tapkvm-{version}-{target}.{}", tapkvm_pkg::EXTENSION)));

    let key =
        Key::from_pkcs8(&fs::read(&keyfile).map_err(|e| format!("{}: {e} (make one with: cargo xtask release-key)", keyfile.display()))?)
            .map_err(|e| e.to_string())?;
    let trusted = root().join("deploy/update-keys").join(format!("{}.pub", key.id()));
    if !trusted.exists() {
        return Err(format!("{} is missing: devices would not trust this key", trusted.display()));
    }

    let mut files = vec![Source {
        path: "bin/tapkvm-server".into(),
        mode: 0o755,
        data: fs::read(&binary).map_err(|e| format!("{}: {e} (build it first: scripts/build-all.sh)", binary.display()))?,
    }];
    let mut found = Vec::new();
    for d in DIRS {
        walk(&root().join(d), d, &mut found)?;
    }
    for f in FILES {
        let p = root().join(f);
        if p.exists() {
            found.push((f.to_string(), p));
        }
    }
    for (rel, path) in found {
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        let mode = if meta.permissions().mode() & 0o111 != 0 { 0o755 } else { 0o644 };
        files.push(Source { path: format!("src/{rel}"), mode, data: fs::read(&path).map_err(|e| e.to_string())? });
    }
    let created = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = out.with_extension("partial");
    let file = fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let m =
        tapkvm_pkg::write(std::io::BufWriter::new(file), &key, version, &target, created, &git_commit(), &files).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    println!(
        "{}: TapKVM {} for {}, {} files, {:.1} MB, signed with key {}{}",
        out.display(),
        m.version,
        m.target,
        m.files.len(),
        size as f64 / 1e6,
        m.key,
        if m.commit.is_empty() { String::new() } else { format!(", commit {}", m.commit) }
    );
    Ok(())
}
