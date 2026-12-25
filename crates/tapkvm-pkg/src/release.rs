//! A release's files (1.0.15): `SHA256SUMS` signed with the release key, and
//! one program taken out of a `.tar.gz` or `.zip` that the list names. Used
//! by the box (viewer builds for its viewers) and by the viewer (its own
//! update from GitHub): nothing is taken from an archive before the signed
//! list says it is the release's.

use crate::verify_detached;
use std::collections::HashMap;
use std::io::Read;

/// Largest program taken out of an archive.
pub const MAX_PROGRAM: u64 = 96 << 20;

type Result<T> = std::result::Result<T, String>;

macro_rules! ensure {
    ($c:expr, $($t:tt)*) => { if !$c { return Err(format!($($t)*)); } };
}

/// The release asset holding the client for `platform` (the client's
/// `update::platform_key`), the archive entry with the program, and the
/// program's file name. `None`: the release has no build for it (the headless
/// builds of 1.0.14 and before are not released any more, D144).
pub fn viewer_asset(platform: &str, version: &str) -> Option<(String, String, &'static str)> {
    let (name, ext, exe) = match platform {
        // D153: `-compat`, the same client linked for glibc 2.17, for older systems.
        "linux-x86_64" | "linux-aarch64" | "linux-armv7" | "linux-x86_64-compat" | "linux-aarch64-compat" | "linux-armv7-compat" => {
            (platform.to_string(), "tar.gz", "tapkvm-client")
        }
        "windows-x86_64" => ("windows-x64".into(), "zip", "tapkvm-client.exe"),
        "windows-aarch64" => ("windows-arm64".into(), "zip", "tapkvm-client.exe"),
        _ => return None,
    };
    let dir = format!("tapkvm-client-{version}-{name}");
    Some((format!("{dir}.{ext}"), format!("{dir}/{exe}"), exe))
}

/// The file name in `url` when it is exactly one of release `tag`'s own
/// downloads in `repo`: `https://github.com/<repo>/releases/download/<tag>/<name>`.
/// GitHub treats owner and repository names in any case as the same; the tag
/// and the file name must match as written. A name with `/`, `?`, `#` or `%`
/// never counts (a URL that merely starts right can leave the repository:
/// curl collapses `..`).
pub fn release_download_name<'a>(url: &'a str, repo: &str, tag: &str) -> Option<&'a str> {
    let rest = url.strip_prefix("https://github.com/")?;
    let (head, rest) = (rest.get(..repo.len())?, rest.get(repo.len()..)?);
    if !head.eq_ignore_ascii_case(repo) {
        return None;
    }
    let name = rest.strip_prefix("/releases/download/")?.strip_prefix(tag)?.strip_prefix('/')?;
    (!name.is_empty() && !name.contains(['/', '?', '#', '%'])).then_some(name)
}

/// The server and the clients (desktop and Android) have their own releases
/// (D179): tags `server-v1.4.0` and `client-v1.4.0`. A tag `v1.4.0` is a joint
/// release of both (D199).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Server,
    Client,
}

impl Part {
    pub fn prefix(self) -> &'static str {
        match self {
            Part::Server => "server-v",
            Part::Client => "client-v",
        }
    }
}

/// `x.y.z`, digits only.
fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut it = v.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten());
    let n = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(n)
}

/// The version in a release tag of `part`: its own (`server-v1.4.0`) or a joint
/// one (`v1.3.0`). `None`: the other part's tag, a pre-release, or no version.
pub fn tag_version(tag: &str, part: Part) -> Option<&str> {
    tag.strip_prefix(part.prefix()).or_else(|| tag.strip_prefix('v')).filter(|v| numbers(v).is_some())
}

/// How many tags are looked at: the newest can be a draft's, or have no release.
const CANDIDATES: usize = 5;

/// The highest release tags of `part` in GitHub's answer for
/// `git/matching-refs/tags/<prefix>`, highest first.
pub fn candidates(refs: &serde_json::Value, part: Part) -> Vec<String> {
    let mut found: Vec<([u64; 3], &str)> = refs
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let tag = r["ref"].as_str()?.strip_prefix("refs/tags/")?;
            Some((numbers(tag.strip_prefix(part.prefix())?)?, tag))
        })
        .collect();
    found.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    found.into_iter().take(CANDIDATES).map(|(_, t)| t.to_string()).collect()
}

/// Is release version `n` newer than the `running` program?
fn newer_than(n: Option<[u64; 3]>, running: &str) -> bool {
    let core = running.split(['-', '+']).next().and_then(numbers);
    // A pre-release (1.4.0-rc.1) is older than its release.
    n.is_some() && (n > core || (n == core && running.contains('-')))
}

/// GitHub's JSON for the newest release of `part` in `repo`, for a program that
/// runs `running`. `get` fetches a URL: `Ok(None)` for 404, `Err` for every
/// other failure.
///
/// The tags of the part come first: their list is short, also for a Pi Zero.
/// A list of the releases has every file of each (77 kB a release). "Latest",
/// which stays on the newest joint release, is asked when the part has nothing
/// newer or cannot be read. A later joint release thus still reaches every
/// program.
pub async fn newest_release<F>(repo: &str, part: Part, running: &str, get: impl Fn(String) -> F) -> Result<serde_json::Value>
where
    F: Future<Output = Result<Option<Vec<u8>>>>,
{
    let api = format!("https://api.github.com/repos/{repo}");
    let version = |r: &serde_json::Value| r["tag_name"].as_str().and_then(|t| tag_version(t, part)).and_then(numbers);
    let own = newest_of_part(&api, part, &get).await;
    if let Ok(Some(r)) = &own
        && newer_than(version(r), running)
    {
        return own.map(Option::unwrap_or_default);
    }
    let latest = match get(format!("{api}/releases/latest")).await {
        Ok(b) => b.map(|b| json_of(&b)).transpose(),
        Err(e) => Err(e),
    };
    match (own, latest) {
        // The part's own failure is the one to tell, unless "Latest" is an update.
        (Err(_), Ok(Some(l))) if newer_than(version(&l), running) => Ok(l),
        (Err(e), _) | (_, Err(e)) => Err(e),
        (Ok(Some(o)), Ok(l)) => Ok(l.filter(|l| version(l) > version(&o)).unwrap_or(o)),
        (Ok(None), Ok(Some(l))) => Ok(l),
        (Ok(None), Ok(None)) => Err(format!("{repo} has no release, or it is not public")),
    }
}

fn json_of(body: &[u8]) -> Result<serde_json::Value> {
    serde_json::from_slice(body).map_err(|_| "GitHub's answer was not JSON".to_string())
}

/// The newest published release with a tag of `part`'s own, if there is one.
async fn newest_of_part<F>(api: &str, part: Part, get: &impl Fn(String) -> F) -> Result<Option<serde_json::Value>>
where
    F: Future<Output = Result<Option<Vec<u8>>>>,
{
    let Some(refs) = get(format!("{api}/git/matching-refs/tags/{}", part.prefix())).await? else { return Ok(None) };
    for tag in candidates(&json_of(&refs)?, part) {
        // 404: a draft, or a tag whose build was given up.
        let Some(body) = get(format!("{api}/releases/tags/{tag}")).await? else { continue };
        let r = json_of(&body)?;
        ensure!(r["tag_name"].as_str() == Some(tag.as_str()), "GitHub's answer for {tag} is of another release");
        if r["prerelease"].as_bool() != Some(true) && r["draft"].as_bool() != Some(true) {
            return Ok(Some(r));
        }
    }
    Ok(None)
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

/// Checks the signed `SHA256SUMS` lists exactly these bytes as `asset`.
pub fn verify_listed(sums: &[u8], sig_hex: &str, trusted: &[Vec<u8>], asset: &str, bytes: &[u8]) -> Result<()> {
    let sig = hex::decode(sig_hex.trim()).map_err(|_| "SHA256SUMS.sig is not a signature".to_string())?;
    ensure!(verify_detached(sums, &sig, trusted).is_some(), "SHA256SUMS is not signed by a key this program trusts");
    let list = parse_sums(std::str::from_utf8(sums).map_err(|_| "SHA256SUMS is not text".to_string())?);
    let want = list.get(asset).ok_or_else(|| format!("{asset} is not in the release's SHA256SUMS"))?;
    use sha2::{Digest, Sha256};
    ensure!(hex::encode(Sha256::digest(bytes)) == *want, "{asset} does not match its checksum");
    Ok(())
}

/// The program from `archive` (the release file `asset`), after checking
/// the signed `SHA256SUMS` lists exactly this archive.
pub fn verify_and_extract(sums: &[u8], sig_hex: &str, trusted: &[Vec<u8>], asset: &str, archive: &[u8], entry: &str) -> Result<Vec<u8>> {
    verify_listed(sums, sig_hex, trusted, asset, archive)?;
    if asset.ends_with(".zip") { unzip_entry(archive, entry) } else { untar_gz_entry(archive, entry) }
}

/// One regular file from a gzip-compressed tar (ustar/GNU), by its path.
pub fn untar_gz_entry(archive: &[u8], entry: &str) -> Result<Vec<u8>> {
    let mut gz = flate2::read::GzDecoder::new(archive).take(MAX_PROGRAM * 2);
    let mut header = [0u8; 512];
    loop {
        gz.read_exact(&mut header).map_err(|_| "the archive ends early".to_string())?;
        if header.iter().all(|&b| b == 0) {
            return Err(format!("{entry} is not in the archive"));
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
        let size = u64::from_str_radix(field(124, 136).trim(), 8).map_err(|_| "a broken tar header".to_string())?;
        let kind = header[156];
        let padded = size.div_ceil(512) * 512;
        if (kind == b'0' || kind == 0) && name.trim_start_matches("./") == entry {
            ensure!(size <= MAX_PROGRAM, "{entry} is too large");
            let mut out = vec![0u8; size as usize];
            gz.read_exact(&mut out).map_err(|_| "the archive ends early".to_string())?;
            return Ok(out);
        }
        std::io::copy(&mut (&mut gz).take(padded), &mut std::io::sink()).map_err(|e| e.to_string())?;
    }
}

/// One file from a zip (stored or deflated), by its path, found through the
/// central directory.
pub fn unzip_entry(z: &[u8], entry: &str) -> Result<Vec<u8>> {
    let u16_at = |p: usize| -> Result<usize> {
        Ok(u16::from_le_bytes(
            z.get(p..p + 2).ok_or_else(|| "a broken zip".to_string())?.try_into().map_err(|_| "a broken zip".to_string())?,
        ) as usize)
    };
    let u32_at = |p: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(
            z.get(p..p + 4).ok_or_else(|| "a broken zip".to_string())?.try_into().map_err(|_| "a broken zip".to_string())?,
        ) as usize)
    };
    let eocd = (0..z.len().saturating_sub(21)).rev().find(|&i| z[i..].starts_with(b"PK\x05\x06")).ok_or_else(|| "not a zip".to_string())?;
    let (count, mut p) = (u16_at(eocd + 10)?, u32_at(eocd + 16)?);
    for _ in 0..count {
        ensure!(z.get(p..p + 4) == Some(b"PK\x01\x02"), "a broken zip");
        let (method, csize, usize_, nlen, xlen, clen, local) =
            (u16_at(p + 10)?, u32_at(p + 20)?, u32_at(p + 24)?, u16_at(p + 28)?, u16_at(p + 30)?, u16_at(p + 32)?, u32_at(p + 42)?);
        let name = String::from_utf8_lossy(z.get(p + 46..p + 46 + nlen).ok_or_else(|| "a broken zip".to_string())?).into_owned();
        if name == entry {
            ensure!(usize_ as u64 <= MAX_PROGRAM, "{entry} is too large");
            ensure!(z.get(local..local + 4) == Some(b"PK\x03\x04"), "a broken zip");
            let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = z.get(start..start + csize).ok_or_else(|| "a broken zip".to_string())?;
            let out = match method {
                0 => data.to_vec(),
                8 => {
                    let mut out = Vec::with_capacity(usize_);
                    flate2::read::DeflateDecoder::new(data).take(MAX_PROGRAM + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
                    out
                }
                m => return Err(format!("{entry} is packed with method {m}")),
            };
            ensure!(out.len() == usize_, "{entry} has the wrong size");
            return Ok(out);
        }
        p += 46 + nlen + xlen + clen;
    }
    Err(format!("{entry} is not in the archive"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn compat_clients_have_their_own_files() {
        // D153: the Linux client for older systems (glibc 2.17) is its own file.
        let a = |p: &str| viewer_asset(p, "1.0.18").map(|(a, e, x)| format!("{a} {e} {x}"));
        assert_eq!(
            a("linux-x86_64-compat").as_deref(),
            Some("tapkvm-client-1.0.18-linux-x86_64-compat.tar.gz tapkvm-client-1.0.18-linux-x86_64-compat/tapkvm-client tapkvm-client")
        );
        assert_eq!(
            a("linux-armv7-compat").as_deref(),
            Some("tapkvm-client-1.0.18-linux-armv7-compat.tar.gz tapkvm-client-1.0.18-linux-armv7-compat/tapkvm-client tapkvm-client")
        );
        assert!(a("linux-aarch64-compat").is_some());
        assert_eq!(a("windows-x86_64-compat"), None);
        assert_eq!(a("linux-riscv64-compat"), None);
    }

    /// 1.0.15: a download counts only from the repository's own release
    /// downloads; GitHub's names are case-insensitive ("jahkd/tapkvm" is the
    /// repository GitHub writes as "jahkd/TapKVM"), the tag and file are not.
    #[test]
    fn a_download_counts_only_from_the_repositorys_own_release() {
        let u = "https://github.com/jahkd/TapKVM/releases/download/v1.0.15/x.tar.gz";
        assert_eq!(release_download_name(u, "jahkd/TapKVM", "v1.0.15"), Some("x.tar.gz"));
        assert_eq!(release_download_name(u, "jahkd/tapkvm", "v1.0.15"), Some("x.tar.gz"), "the repository in another case");
        assert_eq!(release_download_name(u, "jahkd/other", "v1.0.15"), None);
        assert_eq!(release_download_name(u, "jahkd/TapKVM", "v1.0.14"), None, "another tag");
        assert_eq!(release_download_name(u, "jahkd/TapKVM", "V1.0.15"), None, "the tag as written");
        for bad in [
            "http://github.com/jahkd/TapKVM/releases/download/v1.0.15/x.tar.gz",
            "https://github.com/jahkd/TapKVM.evil/releases/download/v1.0.15/x.tar.gz",
            "https://github.com/jahkd/TapKVM/releases/download/v1.0.15/../../../../x/y/releases/download/v1.0.15/x.tar.gz",
            "https://github.com/jahkd/TapKVM/releases/download/v1.0.15/x.tar.gz?y=1",
            "https://github.com/jahkd/TapKVM/releases/download/v1.0.15/",
            "https://evil.example/jahkd/TapKVM/releases/download/v1.0.15/x.tar.gz",
        ] {
            assert_eq!(release_download_name(bad, "jahkd/TapKVM", "v1.0.15"), None, "{bad}");
        }
    }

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
    fn the_program_comes_only_from_a_signed_and_matching_archive() {
        let key = crate::Key::from_pkcs8(&crate::Key::generate().unwrap()).unwrap();
        let other = crate::Key::from_pkcs8(&crate::Key::generate().unwrap()).unwrap();
        let trusted = vec![key.public().to_vec()];
        let prog = b"\x7fELF the viewer".repeat(100);
        let tgz =
            tar_gz(&[("tapkvm-client-1.0.15-linux-aarch64/LICENSE", b"MIT"), ("tapkvm-client-1.0.15-linux-aarch64/tapkvm-client", &prog)]);
        let zp = zip(&[
            ("tapkvm-client-1.0.15-windows-x64/tapkvm.ico", b"ico", false),
            ("tapkvm-client-1.0.15-windows-x64/tapkvm-client.exe", &prog, true),
        ]);
        let (ta, te, _) =
            ("tapkvm-client-1.0.15-linux-aarch64.tar.gz".to_string(), "tapkvm-client-1.0.15-linux-aarch64/tapkvm-client".to_string(), ());
        let (za, ze, _) =
            ("tapkvm-client-1.0.15-windows-x64.zip".to_string(), "tapkvm-client-1.0.15-windows-x64/tapkvm-client.exe".to_string(), ());
        let sums = format!("{}  {ta}\n{}  {za}\n{}  other.deb\n", sha(&tgz), sha(&zp), "ab".repeat(32));
        let sig = hex::encode(key.sign(sums.as_bytes()));
        assert_eq!(verify_and_extract(sums.as_bytes(), &sig, &trusted, &ta, &tgz, &te).unwrap(), prog);
        assert_eq!(verify_and_extract(sums.as_bytes(), &sig, &trusted, &za, &zp, &ze).unwrap(), prog);
        let err = |r: Result<Vec<u8>>| r.unwrap_err();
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
    fn checksum_lists_are_read_by_name() {
        let h = "AB".repeat(32);
        let m = parse_sums(&format!("{h}  a.tar.gz\n{h} *b.zip\nnot a line\n{}  short\n", "ab"));
        assert_eq!(m.get("a.tar.gz").map(String::as_str), Some(h.to_lowercase().as_str()));
        assert!(m.contains_key("b.zip"));
        assert_eq!(m.len(), 2);
    }
}

#[cfg(test)]
#[path = "release_lookup_tests.rs"]
mod lookup_tests;
