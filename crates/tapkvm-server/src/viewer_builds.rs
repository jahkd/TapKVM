//! Viewer builds from the box's own release (1.0.15).
//!
//! A viewer asks the box it is signed in to for a newer build of itself
//! (`/api/client/update`); the box answers from `<data>/clients/<platform>/`.
//! Before 1.0.15 only builds an admin uploaded were there, so viewers never
//! heard of an update the box itself had taken from GitHub. Now, when a
//! viewer older than the box asks and the box has no build for it, the box
//! fetches the viewer build of **its own version** from the release on
//! GitHub, in the background, and offers it on the viewer's next check.
//!
//! Only platforms a viewer asked for are fetched (a Pi Zero keeps one or two
//! builds, not all of them). Nothing runs on the box: the archive is checked
//! against the release's `SHA256SUMS`, whose signature must be made by a key
//! the box trusts for its own updates, before the program is taken out of it.
//! An uploaded build that is as new or newer is never replaced.

use anyhow::{Context, Result, anyhow, bail, ensure};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Largest archive fetched (the Windows viewer zip is about 9 MB).
const MAX_ARCHIVE: u64 = 64 << 20;
/// Largest program taken out of it.
const MAX_PROGRAM: u64 = 96 << 20;
/// After a failed fetch, the same platform is not tried again for this long.
const RETRY_AFTER: Duration = Duration::from_secs(3600);

/// The release asset holding the viewer for `platform` (the viewer's
/// `update::platform_key`), the archive entry with the program, and the
/// program's file name. `None`: the release has no build for it.
pub fn asset_for(platform: &str, version: &str) -> Option<(String, String, &'static str)> {
    let (base, headless) = match platform.strip_suffix("-headless") {
        Some(b) => (b, true),
        None => (platform, false),
    };
    if headless {
        let target = match base {
            "linux-x86_64" => "x86_64-unknown-linux-musl",
            "linux-aarch64" => "aarch64-unknown-linux-musl",
            "linux-armv7" => "armv7-unknown-linux-musleabihf",
            "linux-armv6" | "linux-arm" => "arm-unknown-linux-musleabihf",
            "linux-riscv64" => "riscv64gc-unknown-linux-musl",
            _ => return None,
        };
        return Some((format!("tapkvm-client-{version}-{target}.tar.gz"), "tapkvm-client".into(), "tapkvm-client"));
    }
    let (name, ext, exe) = match base {
        "linux-x86_64" | "linux-aarch64" | "linux-armv7" => (base.to_string(), "tar.gz", "tapkvm-client"),
        "windows-x86_64" => ("windows-x64".into(), "zip", "tapkvm-client.exe"),
        "windows-aarch64" => ("windows-arm64".into(), "zip", "tapkvm-client.exe"),
        _ => return None,
    };
    let dir = format!("tapkvm-viewer-{version}-{name}");
    Some((format!("{dir}.{ext}"), format!("{dir}/{exe}"), exe))
}

/// `SHA256SUMS` lines (`<hex>  <name>`) by file name.
pub fn parse_sums(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (h, n) = l.split_once(char::is_whitespace)?;
            let n = n.trim_start().trim_start_matches('*').trim();
            (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) && !n.is_empty()).then(|| (n.to_string(), h.to_ascii_lowercase()))
        })
        .collect()
}

/// The program from `archive` (the release file `asset`), after checking
/// the signed `SHA256SUMS` lists exactly this archive.
pub fn verify_and_extract(sums: &[u8], sig_hex: &str, trusted: &[Vec<u8>], asset: &str, archive: &[u8], entry: &str) -> Result<Vec<u8>> {
    let sig = hex::decode(sig_hex.trim()).map_err(|_| anyhow!("SHA256SUMS.sig is not a signature"))?;
    ensure!(tapkvm_pkg::verify_detached(sums, &sig, trusted).is_some(), "SHA256SUMS is not signed by a key this box trusts");
    let list = parse_sums(std::str::from_utf8(sums).context("SHA256SUMS is not text")?);
    let want = list.get(asset).ok_or_else(|| anyhow!("{asset} is not in the release's SHA256SUMS"))?;
    use sha2::{Digest, Sha256};
    ensure!(hex::encode(Sha256::digest(archive)) == *want, "{asset} does not match its checksum");
    if asset.ends_with(".zip") { unzip_entry(archive, entry) } else { untar_gz_entry(archive, entry) }
}

/// One regular file from a gzip-compressed tar (ustar/GNU), by its path.
fn untar_gz_entry(archive: &[u8], entry: &str) -> Result<Vec<u8>> {
    let mut gz = flate2::read::GzDecoder::new(archive).take(MAX_PROGRAM * 2);
    let mut header = [0u8; 512];
    loop {
        gz.read_exact(&mut header).context("the archive ends early")?;
        if header.iter().all(|&b| b == 0) {
            bail!("{entry} is not in the archive");
        }
        let field = |a: usize, b: usize| {
            let f = &header[a..b];
            String::from_utf8_lossy(&f[..f.iter().position(|&c| c == 0).unwrap_or(f.len())]).into_owned()
        };
        let mut name = field(0, 100);
        let prefix = field(345, 500);
        if &header[257..262] == b"ustar" && !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let size = u64::from_str_radix(field(124, 136).trim(), 8).context("a broken tar header")?;
        let kind = header[156];
        let padded = size.div_ceil(512) * 512;
        if (kind == b'0' || kind == 0) && name.trim_start_matches("./") == entry {
            ensure!(size <= MAX_PROGRAM, "{entry} is too large");
            let mut out = vec![0u8; size as usize];
            gz.read_exact(&mut out).context("the archive ends early")?;
            return Ok(out);
        }
        std::io::copy(&mut (&mut gz).take(padded), &mut std::io::sink())?;
    }
}

/// One file from a zip (stored or deflated), by its path, found through the
/// central directory.
fn unzip_entry(z: &[u8], entry: &str) -> Result<Vec<u8>> {
    let u16_at = |p: usize| -> Result<usize> {
        Ok(u16::from_le_bytes(z.get(p..p + 2).ok_or_else(|| anyhow!("a broken zip"))?.try_into()?) as usize)
    };
    let u32_at = |p: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(z.get(p..p + 4).ok_or_else(|| anyhow!("a broken zip"))?.try_into()?) as usize)
    };
    let eocd = (0..z.len().saturating_sub(21)).rev().find(|&i| z[i..].starts_with(b"PK\x05\x06")).ok_or_else(|| anyhow!("not a zip"))?;
    let (count, mut p) = (u16_at(eocd + 10)?, u32_at(eocd + 16)?);
    for _ in 0..count {
        ensure!(z.get(p..p + 4) == Some(b"PK\x01\x02"), "a broken zip");
        let (method, csize, usize_, nlen, xlen, clen, local) =
            (u16_at(p + 10)?, u32_at(p + 20)?, u32_at(p + 24)?, u16_at(p + 28)?, u16_at(p + 30)?, u16_at(p + 32)?, u32_at(p + 42)?);
        let name = String::from_utf8_lossy(z.get(p + 46..p + 46 + nlen).ok_or_else(|| anyhow!("a broken zip"))?).into_owned();
        if name == entry {
            ensure!(usize_ as u64 <= MAX_PROGRAM, "{entry} is too large");
            ensure!(z.get(local..local + 4) == Some(b"PK\x03\x04"), "a broken zip");
            let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = z.get(start..start + csize).ok_or_else(|| anyhow!("a broken zip"))?;
            let out = match method {
                0 => data.to_vec(),
                8 => {
                    let mut out = Vec::with_capacity(usize_);
                    flate2::read::DeflateDecoder::new(data).take(MAX_PROGRAM + 1).read_to_end(&mut out)?;
                    out
                }
                m => bail!("{entry} is packed with method {m}"),
            };
            ensure!(out.len() == usize_, "{entry} has the wrong size");
            return Ok(out);
        }
        p += 46 + nlen + xlen + clen;
    }
    bail!("{entry} is not in the archive")
}

/// The version of the build kept for `platform`, if any.
pub fn local_version(root: &Path, platform: &str) -> Option<String> {
    std::fs::read_to_string(root.join(platform).join("VERSION")).ok().map(|v| v.trim().to_string())
}

/// Should the box fetch its own version's viewer for this client? Only when
/// the client is older than the box and nothing as new is kept already.
pub fn wants_fetch(local: Option<&str>, box_version: &str, client_version: &str) -> bool {
    let key = crate::api::ops::version_key;
    let Some(b) = key(box_version) else { return false };
    key(client_version).is_some_and(|c| c < b) && local.and_then(key).is_none_or(|l| l < b)
}

/// Put `program` in place for `platform` (written aside, then renamed), with
/// its VERSION. A build kept there that is as new or newer stays.
pub fn install(root: &Path, platform: &str, version: &str, exe: &str, program: &[u8]) -> Result<bool> {
    let key = crate::api::ops::version_key;
    if local_version(root, platform).as_deref().and_then(key).is_some_and(|l| Some(l) >= key(version)) {
        return Ok(false);
    }
    let dir = root.join(platform);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".{exe}.new"));
    std::fs::write(&tmp, program)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    // The other program name of a platform (an uploaded .exe next to a plain one) goes.
    for other in ["tapkvm-client", "tapkvm-client.exe"] {
        if other != exe {
            let _ = std::fs::remove_file(dir.join(other));
        }
    }
    std::fs::rename(&tmp, dir.join(exe))?;
    std::fs::write(dir.join("VERSION"), format!("{version}\n"))?;
    Ok(true)
}

/// Per platform: is a fetch running, and when one last failed.
type Tries = HashMap<String, (bool, Option<Instant>)>;
static TRIES: Mutex<Option<Tries>> = Mutex::new(None);

/// Starts fetching this box's viewer build for `platform` in the background,
/// unless one is running or one failed within the hour.
/// True while a fetch for it runs (started now or earlier).
pub fn fetch_later(root: &Path, platform: &str) -> bool {
    if asset_for(platform, env!("CARGO_PKG_VERSION")).is_none() {
        return false;
    }
    {
        let mut g = TRIES.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        let e = m.entry(platform.to_string()).or_insert((false, None));
        if e.0 {
            return true;
        }
        if e.1.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            return false;
        }
        e.0 = true;
    }
    // Tests never reach GitHub: the fetch is only marked as running.
    if cfg!(test) {
        return true;
    }
    let (root, platform) = (root.to_path_buf(), platform.to_string());
    tokio::spawn(async move {
        let r = fetch(&root, &platform).await;
        let mut g = TRIES.lock().unwrap();
        let e = g.get_or_insert_with(HashMap::new).entry(platform.clone()).or_insert((false, None));
        e.0 = false;
        match r {
            Ok(v) => {
                e.1 = None;
                tracing::info!("viewer build {v} for {platform} taken from the release, offered to viewers");
            }
            Err(err) => {
                e.1 = Some(Instant::now());
                tracing::warn!("viewer build for {platform}: {err:#} (tried again in an hour)");
            }
        }
    });
    true
}

/// Fetch, check and keep this box's version of the viewer for `platform`.
async fn fetch(root: &Path, platform: &str) -> Result<String> {
    let version = env!("CARGO_PKG_VERSION");
    let repo = crate::update_github::BUILT_IN_REPO;
    let (asset, entry, exe) = asset_for(platform, version).ok_or_else(|| anyhow!("no viewer build for {platform}"))?;
    let base = format!("https://github.com/{repo}/releases/download/v{version}");
    let work = root.join(format!(".fetch-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&work)?;
    let r = async {
        let get = |name: &str, max: u64| {
            let (url, out) = (format!("{base}/{name}"), work.join(name));
            async move {
                crate::update_github::curl(&url, &out, max, 600).await?;
                Ok::<_, anyhow::Error>(std::fs::read(&out)?)
            }
        };
        let sums = get("SHA256SUMS", 1 << 20).await?;
        let sig = get("SHA256SUMS.sig", 4096).await?;
        let archive = get(&asset, MAX_ARCHIVE).await?;
        let trusted = crate::update::trusted_keys();
        ensure!(!trusted.is_empty(), "this box has no release keys to check the download with");
        let program = verify_and_extract(&sums, &String::from_utf8_lossy(&sig), &trusted, &asset, &archive, &entry)?;
        install(root, platform, version, exe, &program)?;
        Ok(version.to_string())
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, data) in files {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..107].copy_from_slice(b"0000755");
            h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
            h[156] = b'0';
            h[257..263].copy_from_slice(b"ustar\0");
            h[148..156].copy_from_slice(b"        ");
            let sum: u32 = h.iter().map(|&b| b as u32).sum();
            h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
            tar.extend_from_slice(&h);
            tar.extend_from_slice(data);
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    fn zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let (mut z, mut cd) = (Vec::new(), Vec::new());
        for (name, data, deflate) in files {
            let packed = if *deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let at = z.len() as u32;
            z.extend_from_slice(b"PK\x03\x04");
            z.extend_from_slice(&[20, 0, 0, 0]);
            z.extend_from_slice(&method.to_le_bytes());
            z.extend_from_slice(&[0; 8]);
            z.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&[0, 0]);
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(&packed);
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&[0; 8]);
            cd.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 12]);
            cd.extend_from_slice(&at.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_at = z.len() as u32;
        z.extend_from_slice(&cd);
        z.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        z.extend_from_slice(&(files.len() as u16).to_le_bytes());
        z.extend_from_slice(&(files.len() as u16).to_le_bytes());
        z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        z.extend_from_slice(&cd_at.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    fn sha(b: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(b))
    }

    #[test]
    fn each_viewer_platform_has_its_release_file() {
        let a = |p: &str| asset_for(p, "1.0.15").map(|(a, e, x)| format!("{a} {e} {x}"));
        assert_eq!(
            a("linux-aarch64").unwrap(),
            "tapkvm-viewer-1.0.15-linux-aarch64.tar.gz tapkvm-viewer-1.0.15-linux-aarch64/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("linux-x86_64").unwrap(),
            "tapkvm-viewer-1.0.15-linux-x86_64.tar.gz tapkvm-viewer-1.0.15-linux-x86_64/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("linux-armv7").unwrap(),
            "tapkvm-viewer-1.0.15-linux-armv7.tar.gz tapkvm-viewer-1.0.15-linux-armv7/tapkvm-client tapkvm-client"
        );
        assert_eq!(
            a("windows-x86_64").unwrap(),
            "tapkvm-viewer-1.0.15-windows-x64.zip tapkvm-viewer-1.0.15-windows-x64/tapkvm-client.exe tapkvm-client.exe"
        );
        assert_eq!(
            a("windows-aarch64").unwrap(),
            "tapkvm-viewer-1.0.15-windows-arm64.zip tapkvm-viewer-1.0.15-windows-arm64/tapkvm-client.exe tapkvm-client.exe"
        );
        assert_eq!(
            a("linux-armv6-headless").unwrap(),
            "tapkvm-client-1.0.15-arm-unknown-linux-musleabihf.tar.gz tapkvm-client tapkvm-client"
        );
        assert_eq!(a("linux-arm-headless").unwrap(), a("linux-armv6-headless").unwrap());
        assert_eq!(
            a("linux-riscv64-headless").unwrap(),
            "tapkvm-client-1.0.15-riscv64gc-unknown-linux-musl.tar.gz tapkvm-client tapkvm-client"
        );
        // No windowed viewer for 32-bit ARMv6 or RISC-V, none for macOS in the release, junk.
        for none in ["linux-armv6", "linux-riscv64", "macos-aarch64", "macos-universal", "", "../x", "linux-x86_64/../../x"] {
            assert!(a(none).is_none(), "{none}");
        }
    }

    #[test]
    fn the_program_comes_only_from_a_signed_and_matching_archive() {
        let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let other = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let trusted = vec![key.public().to_vec()];
        let prog = b"\x7fELF the viewer".repeat(100);
        let tgz =
            tar_gz(&[("tapkvm-viewer-1.0.15-linux-aarch64/LICENSE", b"MIT"), ("tapkvm-viewer-1.0.15-linux-aarch64/tapkvm-client", &prog)]);
        let zp = zip(&[
            ("tapkvm-viewer-1.0.15-windows-x64/tapkvm.ico", b"ico", false),
            ("tapkvm-viewer-1.0.15-windows-x64/tapkvm-client.exe", &prog, true),
        ]);
        let (ta, te, _) = asset_for("linux-aarch64", "1.0.15").unwrap();
        let (za, ze, _) = asset_for("windows-x86_64", "1.0.15").unwrap();
        let sums = format!("{}  {ta}\n{}  {za}\n{}  other.deb\n", sha(&tgz), sha(&zp), "ab".repeat(32));
        let sig = hex::encode(key.sign(sums.as_bytes()));
        assert_eq!(verify_and_extract(sums.as_bytes(), &sig, &trusted, &ta, &tgz, &te).unwrap(), prog);
        assert_eq!(verify_and_extract(sums.as_bytes(), &sig, &trusted, &za, &zp, &ze).unwrap(), prog);
        let err = |r: Result<Vec<u8>>| format!("{:#}", r.unwrap_err());
        // Signed by a key the box doesn't trust, or a changed list.
        let bad_sig = hex::encode(other.sign(sums.as_bytes()));
        assert!(err(verify_and_extract(sums.as_bytes(), &bad_sig, &trusted, &ta, &tgz, &te)).contains("not signed"));
        let changed = sums.replace(&sha(&tgz), &"cd".repeat(32));
        assert!(err(verify_and_extract(changed.as_bytes(), &sig, &trusted, &ta, &tgz, &te)).contains("not signed"));
        assert!(err(verify_and_extract(sums.as_bytes(), "zz", &trusted, &ta, &tgz, &te)).contains("not a signature"));
        // An archive changed on the way, or one the list doesn't name.
        let mut tampered = tgz.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(err(verify_and_extract(sums.as_bytes(), &sig, &trusted, &ta, &tampered, &te)).contains("does not match"));
        assert!(err(verify_and_extract(sums.as_bytes(), &sig, &trusted, "x.tar.gz", &tgz, &te)).contains("not in the release"));
        // The right archive without the program.
        assert!(err(verify_and_extract(sums.as_bytes(), &sig, &trusted, &ta, &tgz, "tapkvm-client")).contains("not in the archive"));
        assert!(err(verify_and_extract(sums.as_bytes(), &sig, &trusted, &za, &zp, "x.exe")).contains("not in the archive"));
    }

    #[test]
    fn a_kept_build_is_never_replaced_by_an_older_or_equal_one() {
        let d = crate::testtmp::dir("viewer-builds-install");
        let _ = std::fs::remove_dir_all(&d);
        assert!(install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"new").unwrap());
        assert_eq!(std::fs::read(d.join("linux-aarch64/tapkvm-client")).unwrap(), b"new");
        assert_eq!(local_version(&d, "linux-aarch64").as_deref(), Some("1.0.15"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join("linux-aarch64/tapkvm-client")).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // An uploaded 1.0.16 stays; the same version is not written again.
        std::fs::write(d.join("linux-aarch64/VERSION"), "1.0.16\n").unwrap();
        assert!(!install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"older").unwrap());
        std::fs::write(d.join("linux-aarch64/VERSION"), "1.0.15\n").unwrap();
        assert!(!install(&d, "linux-aarch64", "1.0.15", "tapkvm-client", b"same").unwrap());
        assert_eq!(std::fs::read(d.join("linux-aarch64/tapkvm-client")).unwrap(), b"new");
        // An older one is replaced, and the other program name goes.
        std::fs::write(d.join("windows-x86_64/../windows-x86_64.keep"), "").ok();
        std::fs::create_dir_all(d.join("windows-x86_64")).unwrap();
        std::fs::write(d.join("windows-x86_64/tapkvm-client"), b"wrong name").unwrap();
        std::fs::write(d.join("windows-x86_64/VERSION"), "1.0.14\n").unwrap();
        assert!(install(&d, "windows-x86_64", "1.0.15", "tapkvm-client.exe", b"exe").unwrap());
        assert!(!d.join("windows-x86_64/tapkvm-client").exists());
        assert_eq!(std::fs::read(d.join("windows-x86_64/tapkvm-client.exe")).unwrap(), b"exe");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_client_older_than_the_box_starts_a_fetch() {
        assert!(wants_fetch(None, "1.0.15", "1.0.14"));
        assert!(wants_fetch(Some("1.0.14"), "1.0.15", "1.0.13"), "the kept build is older than the box");
        assert!(!wants_fetch(Some("1.0.15"), "1.0.15", "1.0.14"), "kept already");
        assert!(!wants_fetch(Some("1.0.16"), "1.0.15", "1.0.14"), "an uploaded newer one");
        assert!(!wants_fetch(None, "1.0.15", "1.0.15"), "the client is as new as the box");
        assert!(!wants_fetch(None, "1.0.15", "1.0.16"));
        assert!(!wants_fetch(None, "1.0.15", "junk"));
    }

    #[test]
    fn checksum_lists_are_read_by_name() {
        let h = "AB".repeat(32);
        let m = parse_sums(&format!("{h}  a.tar.gz\n{h} *b.zip\nnot a line\n{}  short\n", "ab"));
        assert_eq!(m.get("a.tar.gz").map(String::as_str), Some(h.to_lowercase().as_str()));
        assert!(m.contains_key("b.zip"));
        assert_eq!(m.len(), 2);
    }
}
