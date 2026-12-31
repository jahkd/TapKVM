//! Update packages (D89).
//!
//! ```text
//! cargo xtask release-key [--key PATH] [--pub-dir DIR]
//!     Make a signing key. The private key goes to PATH (default
//!     ~/.config/tapkvm/release-key.pk8, readable only by you, never in the
//!     repository); the public key to deploy/update-keys/tapkvm-release-<id>.pub, which the
//!     installer puts on every device as a trusted key.
//!
//! cargo xtask bundle --target TRIPLE --binary PATH --version X.Y.Z -o FILE [--key PATH] [--keys DIR]
//!     Make FILE (tapkvm-<version>-<target>.tapkvmpkg): the server binary PATH
//!     and the installer with its scripts, service files, board and OS profiles
//!     and docs, signed with the key. scripts/release.sh passes the binary from
//!     dist/prod/bin/<platform>/ and a file in dist/release/<part>-<version>/ (D142):
//!     there is no default, so nothing lands outside the dist/ layout.
//!
//! cargo xtask release-tree DIR
//!     Copy the same installer tree (scripts, deploy, boards, distros, docs,
//!     README, LICENSE, THIRD_PARTY_NOTICES, changelogs) to DIR, for the .deb and .rpm packages, so
//!     every kind of package installs with the same files.
//!
//! cargo xtask sign FILE [--key PATH]        → FILE.sig (Ed25519, hex)
//! cargo xtask verify-sig FILE [--keys DIR]  checks FILE.sig against the
//!     public keys in DIR (default deploy/update-keys)
//! ```

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tapkvm_pkg::{Key, Source};

use crate::root;

/// What goes into a package besides the binary: everything the installer reads
/// on the device (see scripts/setup-pi.sh and scripts/install/).
const DIRS: &[&str] = &["scripts", "deploy", "boards", "distros", "docs"];
const FILES: &[&str] = &["README.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "CHANGELOG-server.md"];

fn default_key() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".config/tapkvm/release-key.pk8")
}

pub fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// A public key's file name in `deploy/update-keys/` (devices trust every
/// `*.pub` there; the name says whose key it is).
pub fn pub_name(id: &str) -> String {
    format!("tapkvm-release-{id}.pub")
}

pub fn key_cli(args: &[String]) -> Result<(), String> {
    let path = arg(args, "--key").map(PathBuf::from).unwrap_or_else(default_key);
    if path.exists() {
        return Err(format!("{} already exists. The command does not overwrite a signing key", path.display()));
    }
    let pk8 = Key::generate().map_err(|e| e.to_string())?;
    let key = Key::from_pkcs8(&pk8).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    // Create it readable only by you from the start (on Windows the folder's
    // permissions, your profile's, apply).
    {
        use std::io::Write;
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&path).map_err(|e| e.to_string())?;
        f.write_all(&pk8).map_err(|e| e.to_string())?;
    }
    // --pub-dir: a throwaway key for a test keeps its public half out of the
    // keys every device trusts (D156).
    let pubdir = arg(args, "--pub-dir").map(PathBuf::from).unwrap_or_else(|| root().join("deploy/update-keys"));
    let pubfile = pubdir.join(pub_name(&key.id()));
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
            return Err(format!("{rel}: an update package cannot contain symbolic links"));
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

/// The installer tree every package carries: (path relative to the repo, full path).
fn tree_files() -> Result<Vec<(String, PathBuf)>, String> {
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
    Ok(found)
}

/// The mode a file gets in the release tree: executable or not. Windows has
/// no such bit; there a shell script counts as executable.
fn mode_of(path: &Path) -> Result<u32, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let exec = meta.permissions().mode() & 0o111 != 0;
    #[cfg(not(unix))]
    let exec = meta.is_file() && path.extension().is_some_and(|e| e == "sh");
    Ok(if exec { 0o755 } else { 0o644 })
}

pub fn tree_cli(args: &[String]) -> Result<(), String> {
    let out = PathBuf::from(args.first().ok_or("usage: cargo xtask release-tree DIR")?);
    let files = tree_files()?;
    for (rel, path) in &files {
        let dst = out.join(rel);
        fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::copy(path, &dst).map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(unix)]
        fs::set_permissions(&dst, fs::Permissions::from_mode(mode_of(path)?)).map_err(|e| e.to_string())?;
    }
    println!("{}: {} files", out.display(), files.len());
    Ok(())
}

pub fn load_key(args: &[String]) -> Result<Key, String> {
    let keyfile = arg(args, "--key").map(PathBuf::from).unwrap_or_else(default_key);
    Key::from_pkcs8(&fs::read(&keyfile).map_err(|e| format!("{}: {e} (make one with: cargo xtask release-key)", keyfile.display()))?)
        .map_err(|e| e.to_string())
}

pub fn sign_cli(args: &[String]) -> Result<(), String> {
    let file = PathBuf::from(args.first().ok_or("usage: cargo xtask sign FILE [--key PATH]")?);
    let key = load_key(args)?;
    let data = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sig = file.with_file_name(format!("{}.sig", file.file_name().unwrap().to_string_lossy()));
    fs::write(&sig, format!("{}\n", hex::encode(key.sign(&data)))).map_err(|e| e.to_string())?;
    println!("{}: signed with key {}", sig.display(), key.id());
    Ok(())
}

/// `cargo xtask pkg-info FILE [--keys DIR] [--extract DIR]`: check an update package's
/// signature and print its signed manifest's version, target and files (D142: the
/// version-consistency check compares them with Cargo.toml).
pub fn pkg_info_cli(args: &[String]) -> Result<(), String> {
    let file = PathBuf::from(args.first().ok_or("usage: cargo xtask pkg-info FILE.tapkvmpkg [--keys DIR] [--extract DIR]")?);
    let dir = arg(args, "--keys").map(PathBuf::from).unwrap_or_else(|| root().join("deploy/update-keys"));
    let keys = trusted_keys(&dir)?;
    let f = fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let opened = tapkvm_pkg::open(f, &keys).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("version={}\ntarget={}", opened.manifest.version, opened.manifest.target);
    for e in &opened.manifest.files {
        println!("file={}", e.path);
    }
    // --extract DIR: unpack it the way a device does (every file's size and
    // hash checked), e.g. for the install test on distributions without .deb
    // or .rpm (scripts/test-distros.sh).
    if let Some(dir) = arg(args, "--extract").map(PathBuf::from) {
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if fs::read_dir(&dir).map_err(|e| e.to_string())?.next().is_some() {
            return Err(format!("{}: must be empty", dir.display()));
        }
        opened.extract_to(&dir).map_err(|e| format!("{}: {e}", file.display()))?;
        println!("extracted={}", dir.display());
    }
    Ok(())
}

pub fn trusted_keys(dir: &std::path::Path) -> Result<Vec<Vec<u8>>, String> {
    let mut keys = Vec::new();
    for e in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.extension().is_some_and(|x| x == "pub") {
            let t = fs::read_to_string(&p).map_err(|e| e.to_string())?;
            keys.push(hex::decode(t.trim()).map_err(|e| format!("{}: {e}", p.display()))?);
        }
    }
    Ok(keys)
}

pub fn verify_sig_cli(args: &[String]) -> Result<(), String> {
    let file = PathBuf::from(args.first().ok_or("usage: cargo xtask verify-sig FILE [--keys DIR]")?);
    let dir = arg(args, "--keys").map(PathBuf::from).unwrap_or_else(|| root().join("deploy/update-keys"));
    let keys = trusted_keys(&dir)?;
    let data = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sigf = file.with_file_name(format!("{}.sig", file.file_name().unwrap().to_string_lossy()));
    let sig = hex::decode(fs::read_to_string(&sigf).map_err(|e| format!("{}: {e}", sigf.display()))?.trim()).map_err(|e| e.to_string())?;
    match tapkvm_pkg::verify_detached(&data, &sig, &keys) {
        Some(id) => {
            println!("{}: good signature from key {id}", file.display());
            Ok(())
        }
        None => Err(format!("{}: the signature does not match any key in {}", file.display(), dir.display())),
    }
}

pub fn bundle_cli(args: &[String]) -> Result<(), String> {
    let target = arg(args, "--target").ok_or("--target TRIPLE is required (e.g. armv7-unknown-linux-musleabihf)")?;
    let binary =
        arg(args, "--binary").map(PathBuf::from).ok_or("--binary PATH is required (e.g. dist/prod/bin/linux-armv7/tapkvm-server)")?;
    let out =
        arg(args, "-o").map(PathBuf::from).ok_or("-o FILE is required (scripts/release.sh writes it to dist/release/<part>-<version>/)")?;
    // The server's version (scripts/lib/version.sh server); xtask has its own (D190).
    let version = arg(args, "--version").ok_or("--version X.Y.Z is required (scripts/lib/version.sh server)")?;

    let key = load_key(args)?;
    // --keys DIR: the keys the devices of a test trust (D156); by default the
    // ones every device trusts.
    let keys = arg(args, "--keys").map(PathBuf::from).unwrap_or_else(|| root().join("deploy/update-keys"));
    let trusted = keys.join(pub_name(&key.id()));
    if !trusted.exists() {
        return Err(format!("{} is missing: devices would not trust this key", trusted.display()));
    }

    let mut files = vec![Source {
        path: "bin/tapkvm-server".into(),
        mode: 0o755,
        data: fs::read(&binary).map_err(|e| format!("{}: {e} (build it first: scripts/build-all.sh)", binary.display()))?,
    }];
    for (rel, path) in tree_files()? {
        files.push(Source { path: format!("src/{rel}"), mode: mode_of(&path)?, data: fs::read(&path).map_err(|e| e.to_string())? });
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
    let m = tapkvm_pkg::write(std::io::BufWriter::new(file), &key, &version, &target, created, &git_commit(), &files)
        .map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    // D142: a package is written only where it is asked to be, from the binary
    // named, so it never lands in the old dist/<target>/ folders.
    #[test]
    fn a_bundle_names_its_binary_and_its_file() {
        let e = bundle_cli(&args(&["--target", "x86_64-unknown-linux-musl", "-o", "/nonexistent/p.tapkvmpkg"])).unwrap_err();
        assert!(e.contains("--binary PATH is required"), "{e}");
        let e = bundle_cli(&args(&["--target", "x86_64-unknown-linux-musl", "--binary", "/nonexistent/tapkvm-server"])).unwrap_err();
        assert!(e.contains("-o FILE is required"), "{e}");
        let e = bundle_cli(&args(&["--binary", "/x", "-o", "/y"])).unwrap_err();
        assert!(e.contains("--target TRIPLE is required"), "{e}");
        // D190: xtask's own version is not the server's, so it is always given.
        let e = bundle_cli(&args(&["--target", "x86_64-unknown-linux-musl", "--binary", "/x", "-o", "/y"])).unwrap_err();
        assert!(e.contains("--version X.Y.Z is required"), "{e}");
    }

    // D156: a throwaway key for a test (scripts/test-systemd-install.sh) puts
    // its public half where it is asked to, never among the keys every
    // device trusts (deploy/update-keys).
    #[test]
    fn a_test_key_never_lands_among_the_trusted_keys() {
        let trusted = || fs::read_dir(root().join("deploy/update-keys")).unwrap().count();
        let before = trusted();
        let dir = std::env::temp_dir().join(format!("tapkvm-xtask-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (key, pubs) = (dir.join("k.pk8"), dir.join("pub"));
        key_cli(&args(&["--key", key.to_str().unwrap(), "--pub-dir", pubs.to_str().unwrap()])).unwrap();
        let made: Vec<_> = fs::read_dir(&pubs).map(|d| d.map(|e| e.unwrap().file_name()).collect()).unwrap_or_default();
        assert_eq!(made.len(), 1, "one public key in --pub-dir: {made:?}");
        assert_eq!(trusted(), before, "deploy/update-keys changed");
        // It signs only with --keys naming where its public half is.
        let bin = dir.join("tapkvm-server");
        fs::write(&bin, b"#!/bin/sh\n").unwrap();
        let (k, b, o) = (key.to_str().unwrap(), bin.to_str().unwrap(), dir.join("t.tapkvmpkg"));
        let base = ["--target", "x86_64-unknown-linux-musl", "--binary", b, "--key", k, "-o", o.to_str().unwrap(), "--version", "7.8.9"];
        let e = bundle_cli(&args(&base)).unwrap_err();
        assert!(e.contains("devices would not trust this key"), "{e}");
        let mut with_keys = base.to_vec();
        with_keys.extend(["--keys", pubs.to_str().unwrap()]);
        bundle_cli(&args(&with_keys)).unwrap();
        let made = tapkvm_pkg::open(fs::File::open(&o).unwrap(), &trusted_keys(&pubs).unwrap()).unwrap();
        assert_eq!(made.manifest.version, "7.8.9", "the signed manifest has the version given (D190)");
        fs::remove_dir_all(&dir).unwrap();
    }
}
