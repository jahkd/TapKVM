//! The client's own update from GitHub (1.0.15).
//!
//! The client asks the GitHub repository in Preferences → Updates first (the one
//! built in, as on the box, unless changed or turned off), then the box it is
//! signed in to (`update.rs`). A download is used only when a checksum list of the
//! release (`SHA256SUMS`, or `SHA256SUMS-desktop` for the Mac disk image) is signed
//! by a release key built into this program and lists the file exactly; GitHub's
//! TLS alone is not trusted with what runs here. Only these files are installed
//! without a question.
//!
//! * A copy installed by hand replaces itself (the program from the
//!   release's archive for this platform), as with an update from the box.
//! * A Mac app is replaced as a whole from the disk image, where it can be (`mac_bundle.rs`, D198).
//! * A copy from a .deb or .rpm is left to the update service of the package
//!   (`package_update.rs`, D198). Without it, the release's package is downloaded,
//!   checked, and the command to install it is given.

use crate::config::AppPrefs;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tapkvm_pkg::release::Part;

include!(concat!(env!("OUT_DIR"), "/release_keys.rs"));

/// The repository this build updates from by default (packaging/project.env).
pub const BUILT_IN_REPO: &str = env!("TAPKVM_REPO");

/// Largest file downloaded (the client packages are about 10 MB).
const MAX_DOWNLOAD: u64 = 128 << 20;

/// `owner/name`, as the box's setting.
pub fn valid_repo(r: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    matches!(r.split_once('/'), Some((o, n)) if part(o) && part(n))
}

/// The repository to ask, or `None` (turned off, or none built in).
pub fn repo_for(p: &AppPrefs) -> Option<String> {
    // TAPKVM_UPDATE_FROM_GITHUB=0 turns it off whatever Preferences say (tests, locked-down sites).
    if !p.update_from_github || std::env::var("TAPKVM_UPDATE_FROM_GITHUB").is_ok_and(|v| v == "0") {
        return None;
    }
    let r = p.update_repo.trim();
    let r = if r.is_empty() { BUILT_IN_REPO } else { r };
    valid_repo(r).then(|| r.to_string())
}

/// The release keys built in, as bytes.
pub fn trusted() -> Vec<Vec<u8>> {
    let keys = RELEASE_KEYS.iter().map(|k| k.to_string());
    // scripts/test-client-update-unit.sh signs its release with a key of its own. This code
    // is not in a released client: scripts/package.sh refuses a program that has it.
    #[cfg(feature = "test-tools")]
    let keys = keys.chain(std::env::var("TAPKVM_TEST_RELEASE_KEY"));
    keys.filter_map(|k| hex::decode(k).ok()).filter(|k| k.len() == 32).collect()
}

/// What the newest release offers this copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub version: String,
    pub repo: String,
    pub tag: String,
    /// The release file to download.
    pub asset: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// The program inside the archive (`entry`), replacing this one.
    Program { entry: String },
    /// A package for `manager` ("apt" or "dnf").
    Package { manager: &'static str },
}

impl Offer {
    pub fn url(&self) -> String {
        format!("https://github.com/{}/releases/download/{}/{}", self.repo, self.tag, self.asset)
    }
}

/// The signed checksum list of a release that names `kind`'s files. The release
/// has two: `SHA256SUMS` (the files built on Linux) and `SHA256SUMS-desktop` (the
/// Windows zips, the Mac disk image and the APK). The disk image is only in the second.
fn sums_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Package { manager: "disk-image" } => "SHA256SUMS-desktop",
        _ => "SHA256SUMS",
    }
}

/// The release file of the package `name` for `manager` ("apt" or "dnf"), with `arch` as that manager calls it.
pub fn package_file(manager: &str, name: &str, version: &str, arch: &str) -> String {
    if manager == "apt" { format!("{name}_{version}_{arch}.deb") } else { format!("{name}-{version}-1.{arch}.rpm") }
}

/// The name of the client's package. The build for older systems has its own (D153).
pub fn package_name(compat: bool) -> &'static str {
    if compat { "tapkvm-client-compat" } else { "tapkvm-client" }
}

/// The package of this program for `manager` and CPU `arch` (`update::arch_of_target`).
fn package_asset(manager: &str, compat: bool, arch: &str, version: &str) -> Option<String> {
    let a = match (manager, arch) {
        // macOS (D147: Apple Silicon only); audit B3.
        ("disk-image", "aarch64") => return Some(format!("TapKVM-{version}-macos-apple-silicon.dmg")),
        ("apt", "x86_64") => "amd64",
        ("apt", "aarch64") => "arm64",
        ("apt", "armv7") => "armhf",
        ("dnf", "x86_64") => "x86_64",
        ("dnf", "aarch64") => "aarch64",
        ("dnf", "armv7") => "armv7hl",
        _ => return None,
    };
    Some(package_file(manager, package_name(compat), version, a))
}

/// From GitHub's answer for the newest release: what to get for a copy on
/// `platform` (`update::platform_key`), owned by `manager` if any. `None`:
/// nothing newer than `running`, or no file for this copy. Only this
/// release's own download URLs count (as on the box, `update_github.rs`).
pub fn pick(release: &Value, repo: &str, running: &str, platform: &str, arch: &str, manager: Option<&'static str>) -> Option<Offer> {
    // D144: the headless builds of 1.0.14 and before are not released any more.
    if platform.ends_with("-headless") {
        return None;
    }
    pick_file(release, repo, running, |version| match manager {
        Some(m) => Some((package_asset(m, platform.ends_with("-compat"), arch, version)?, Kind::Package { manager: m })),
        None => {
            let (a, entry, _) = tapkvm_pkg::release::viewer_asset(platform, version)?;
            Some((a, Kind::Program { entry }))
        }
    })
}

/// [`pick`] with the name and the kind of the file from `file` (given the version).
fn pick_file(release: &Value, repo: &str, running: &str, file: impl FnOnce(&str) -> Option<(String, Kind)>) -> Option<Offer> {
    let tag = release["tag_name"].as_str()?;
    let version = tapkvm_pkg::release::tag_version(tag, Part::Client)?;
    if crate::update::Version::parse(version).is_none() || !crate::update::is_newer(version, running) {
        return None;
    }
    let (asset, kind) = file(version)?;
    let listed = |name: &str| {
        release["assets"].as_array().is_some_and(|a| {
            a.iter().any(|x| {
                x["name"].as_str() == Some(name)
                    && x["browser_download_url"].as_str().and_then(|u| tapkvm_pkg::release::release_download_name(u, repo, tag))
                        == Some(name)
            })
        })
    };
    let sums = sums_name(&kind);
    (listed(&asset) && listed(sums) && listed(&format!("{sums}.sig"))).then(|| Offer {
        version: version.to_string(),
        repo: repo.to_string(),
        tag: tag.to_string(),
        asset,
        kind,
    })
}

/// What [`install_from`] did.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// This program was replaced (restart it).
    Replaced { version: String },
    /// The package is in `path`; `command` installs it.
    Downloaded { path: PathBuf, command: String },
}

/// Check the downloaded files and put them to use: replace `exe`, or keep
/// the package in `downloads`.
pub fn install_from(
    offer: &Offer,
    sums: &[u8],
    sig: &str,
    file: &[u8],
    exe: &Path,
    downloads: &Path,
    keys: &[Vec<u8>],
) -> Result<Installed> {
    ensure!(!keys.is_empty(), "this build has no release keys to check a download with");
    match &offer.kind {
        Kind::Program { entry } => {
            let program = tapkvm_pkg::release::verify_and_extract(sums, sig, keys, &offer.asset, file, entry).map_err(|e| anyhow!(e))?;
            let mut name = exe.file_name().unwrap_or_default().to_os_string();
            name.push(".new");
            let new = exe.with_file_name(name);
            // On the disk before it takes the place of the old one: a power cut leaves a whole program.
            let written =
                std::fs::File::create(&new).and_then(|mut f| std::io::Write::write_all(&mut f, &program).and_then(|()| f.sync_all()));
            written.with_context(|| format!("cannot write {}", new.display()))?;
            if let Err(e) = crate::update::replace_exe(exe, &new) {
                let _ = std::fs::remove_file(&new);
                return Err(e);
            }
            Ok(Installed::Replaced { version: offer.version.clone() })
        }
        Kind::Package { manager } => {
            tapkvm_pkg::release::verify_listed(sums, sig, keys, &offer.asset, file).map_err(|e| anyhow!(e))?;
            std::fs::create_dir_all(downloads)?;
            let path = downloads.join(&offer.asset);
            std::fs::write(&path, file).with_context(|| format!("cannot write {}", path.display()))?;
            Ok(Installed::Downloaded { command: install_command(manager, &path), path })
        }
    }
}

/// The one step left for a downloaded package: the command to install it.
fn install_command(manager: &str, path: &Path) -> String {
    match manager {
        "disk-image" => format!("open \"{}\"", path.display()),
        m => format!("sudo {m} install {}", path.display()),
    }
}

/// The package of `offer` already in `downloads` from an earlier check, if
/// it is there and matches the signed list (D170): it is not downloaded again.
pub fn checked_in_downloads(offer: &Offer, sums: &[u8], sig: &str, downloads: &Path, keys: &[Vec<u8>]) -> Option<PathBuf> {
    if keys.is_empty() || !matches!(offer.kind, Kind::Package { .. }) {
        return None;
    }
    let path = downloads.join(&offer.asset);
    let file = std::fs::read(&path).ok()?;
    tapkvm_pkg::release::verify_listed(sums, sig, keys, &offer.asset, &file).ok()?;
    Some(path)
}

fn client() -> Result<reqwest::Client> {
    ensure!(!cfg!(test), "tests never reach GitHub");
    let _ = tapkvm_reach::tls::provider().install_default();
    Ok(reqwest::Client::builder()
        .user_agent(concat!("tapkvm-client/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()?)
}

/// Is the file there? 404 is "no" (a draft, or a tag without a release); any
/// other status that is not success is a failed request.
fn found(url: &str, status: u16) -> Result<bool, String> {
    match status {
        200..=299 => Ok(true),
        404 => Ok(false),
        403 | 429 => Err(format!("GitHub refuses the request ({status}), possibly its limit of requests per hour: try again later")),
        _ => Err(format!("{url}: {status}")),
    }
}

async fn get(c: &reqwest::Client, url: &str, max: u64) -> Result<Vec<u8>> {
    get_if_there(c, url, max).await?.ok_or_else(|| anyhow!("{url}: not found (404)"))
}

/// `None` for 404.
async fn get_if_there(c: &reqwest::Client, url: &str, max: u64) -> Result<Option<Vec<u8>>> {
    // A folder in place of GitHub, by the last part of the address (see `trusted`).
    #[cfg(feature = "test-tools")]
    if let Some(d) = std::env::var_os("TAPKVM_TEST_RELEASE") {
        return Ok(std::fs::read(Path::new(&d).join(url.rsplit('/').next().unwrap_or_default())).ok());
    }
    let mut r = c.get(url).send().await?;
    if !found(url, r.status().as_u16()).map_err(|e| anyhow!(e))? {
        return Ok(None);
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        out.extend_from_slice(&chunk);
        ensure!(out.len() as u64 <= max, "{url} is larger than {max} bytes");
    }
    Ok(Some(out))
}

/// GitHub's answer for the newest client release (D179: a tag `client-v…`, or a joint
/// release `v…`), for a program that runs `running`.
async fn newest(c: &reqwest::Client, repo: &str, running: &str) -> Result<Value> {
    ensure!(valid_repo(repo), "the GitHub repository must look like owner/name");
    let get = |url: String| async move { get_if_there(c, &url, 4 << 20).await.map_err(|e| format!("{e:#}")) };
    tapkvm_pkg::release::newest_release(repo, Part::Client, running, get).await.map_err(|e| anyhow!(e))
}

/// Ask GitHub what its newest client release offers this copy.
pub async fn check(repo: &str, exe: &Path) -> Result<Option<Offer>> {
    let platform = crate::update::platform_key().ok_or_else(crate::update::no_builds)?;
    let arch = crate::update::arch_of_target(env!("TAPKVM_BUILD_TARGET"));
    let release = newest(&client()?, repo, crate::update::CURRENT_VERSION).await?;
    let manager = crate::update::package_manager_of(exe, Path::new("/"));
    Ok(pick(&release, repo, crate::update::CURRENT_VERSION, &platform, arch, manager))
}

/// For the update service of the packages (`package_update.rs`, D198): the signed list, its
/// signature and the package `name` of the newest release, all unchecked. `None`: nothing
/// newer than `running`. Only from the repository built in.
#[cfg(all(target_os = "linux", feature = "gui"))]
pub async fn package_files(manager: &'static str, name: &str, arch: &str, running: &str) -> Result<Option<[Vec<u8>; 3]>> {
    let repo = repo_for(&AppPrefs::default()).context("updates from GitHub are turned off")?;
    let c = client()?;
    let release = newest(&c, &repo, running).await?;
    let file = |v: &str| Some((package_file(manager, name, v, arch), Kind::Package { manager }));
    let Some(o) = pick_file(&release, &repo, running, file) else { return Ok(None) };
    let get = |url: String, max| {
        let c = &c;
        async move { get(c, &url, max).await }
    };
    let (sums, sig) = signed_list(&o, &get).await?;
    Ok(Some([sums, sig, get(o.url(), MAX_DOWNLOAD).await?]))
}

/// Where a package goes.
pub fn downloads() -> Option<PathBuf> {
    dirs::download_dir().or_else(dirs::home_dir)
}

/// Download and check the offer, then install it (see [`install_from`]).
pub async fn install(offer: &Offer, exe: &Path) -> Result<Installed> {
    let downloads = downloads().ok_or_else(|| anyhow!("no folder to put the package in"))?;
    install_to(offer, exe, &downloads).await
}

/// [`install`] with the folder for a package.
pub async fn install_to(offer: &Offer, exe: &Path, downloads: &Path) -> Result<Installed> {
    let c = client()?;
    install_with(offer, exe, downloads, &trusted(), move |url, max| {
        let c = c.clone();
        async move { get(&c, &url, max).await }
    })
    .await
}

/// The checksum list for `offer`, and its signature.
async fn signed_list<F: Future<Output = Result<Vec<u8>>>>(offer: &Offer, get: &impl Fn(String, u64) -> F) -> Result<(Vec<u8>, Vec<u8>)> {
    let list = format!("https://github.com/{}/releases/download/{}/{}", offer.repo, offer.tag, sums_name(&offer.kind));
    Ok((get(list.clone(), 1 << 20).await?, get(format!("{list}.sig"), 4096).await?))
}

/// [`install`] with `get` for the downloads (URL, largest size).
async fn install_with<F: Future<Output = Result<Vec<u8>>>>(
    offer: &Offer,
    exe: &Path,
    downloads: &Path,
    keys: &[Vec<u8>],
    get: impl Fn(String, u64) -> F,
) -> Result<Installed> {
    let (sums, sig) = signed_list(offer, &get).await?;
    let sig = String::from_utf8_lossy(&sig).into_owned();
    if let (Some(path), Kind::Package { manager }) = (checked_in_downloads(offer, &sums, &sig, downloads, keys), &offer.kind) {
        return Ok(Installed::Downloaded { command: install_command(manager, &path), path });
    }
    let file = get(offer.url(), MAX_DOWNLOAD).await?;
    let r = install_from(offer, &sums, &sig, &file, exe, downloads, keys);
    if let Err(e) = &r {
        bail!("update from GitHub not installed: {e:#}");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, names: &[&str]) -> Value {
        let a: Vec<Value> = names
            .iter()
            .map(|n| json!({ "name": n, "browser_download_url": format!("https://github.com/o/tapkvm/releases/download/{tag}/{n}") }))
            .collect();
        json!({ "tag_name": tag, "assets": a })
    }

    #[test]
    fn the_repository_comes_from_preferences_or_is_built_in() {
        let mut p = AppPrefs::default();
        assert!(p.update_from_github, "on by default");
        assert_eq!(repo_for(&p), valid_repo(BUILT_IN_REPO).then(|| BUILT_IN_REPO.to_string()));
        p.update_repo = " me/fork ".into();
        assert_eq!(repo_for(&p).as_deref(), Some("me/fork"));
        p.update_repo = "https://github.com/me/fork".into();
        assert_eq!(repo_for(&p), None, "not owner/name");
        p.update_repo = "me/fork".into();
        p.update_from_github = false;
        assert_eq!(repo_for(&p), None, "turned off");
        p.update_from_github = true;
        // SAFETY: tests of this module don't read it in parallel with this one.
        unsafe { std::env::set_var("TAPKVM_UPDATE_FROM_GITHUB", "0") };
        let off = repo_for(&p);
        unsafe { std::env::remove_var("TAPKVM_UPDATE_FROM_GITHUB") };
        assert_eq!(off, None, "turned off for this run");
        assert_eq!(repo_for(&p).as_deref(), Some("me/fork"));
        for bad in ["", "x", "o/", "/n", "o/n/x", "o/..", "o n/x", "o/n?x"] {
            assert!(!valid_repo(bad), "{bad}");
        }
        assert!(!trusted().is_empty(), "the release key is built in (deploy/update-keys)");
    }

    /// D179: the clients' own releases have the tag `client-v<version>`; a
    /// server release is nothing for a client, a joint one still is.
    #[test]
    fn a_client_release_is_offered_and_a_server_release_is_not() {
        let names = |v: &str| [format!("tapkvm-client-{v}-linux-aarch64.tar.gz"), "SHA256SUMS".into(), "SHA256SUMS.sig".into()];
        let of = |tag: &str, v: &str| {
            let n = names(v);
            pick(&release(tag, &n.each_ref().map(String::as_str)), "o/tapkvm", "1.2.0", "linux-aarch64", "aarch64", None)
        };
        let o = of("client-v1.4.0", "1.4.0").expect("an offer");
        assert_eq!((o.version.as_str(), o.tag.as_str()), ("1.4.0", "client-v1.4.0"));
        assert_eq!(o.url(), "https://github.com/o/tapkvm/releases/download/client-v1.4.0/tapkvm-client-1.4.0-linux-aarch64.tar.gz");
        assert_eq!(of("server-v1.9.0", "1.9.0"), None);
        assert_eq!(of("v1.3.0", "1.3.0").expect("a joint release").version, "1.3.0");
    }

    /// GitHub's request limit is a failed check, never "nothing newer".
    #[test]
    fn a_missing_release_is_not_a_failed_request() {
        assert_eq!(found("u", 200), Ok(true));
        assert_eq!(found("u", 404), Ok(false));
        for bad in [403, 429, 500] {
            assert!(found("u", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_right_file_of_a_newer_release_is_offered() {
        let names = [
            "SHA256SUMS",
            "SHA256SUMS.sig",
            "tapkvm-client-1.0.15-linux-aarch64.tar.gz",
            "tapkvm-client_1.0.15_arm64.deb",
            "tapkvm-client-1.0.15-1.armv7hl.rpm",
            "tapkvm-client_1.0.15_riscv64.deb",
            "tapkvm-client-1.0.15-windows-x64.zip",
            // A joint release has the keyboard-bridge firmware too (D202).
            "tapkvm-hid-bridge-1.0.15-pico2.uf2",
        ];
        let r = release("v1.0.15", &names);
        let p = pick(&r, "o/tapkvm", "1.0.14", "linux-aarch64", "aarch64", None).unwrap();
        assert_eq!(p.asset, "tapkvm-client-1.0.15-linux-aarch64.tar.gz");
        assert_eq!(p.kind, Kind::Program { entry: "tapkvm-client-1.0.15-linux-aarch64/tapkvm-client".into() });
        assert_eq!(p.url(), "https://github.com/o/tapkvm/releases/download/v1.0.15/tapkvm-client-1.0.15-linux-aarch64.tar.gz");
        assert_eq!(
            pick(&r, "o/tapkvm", "1.0.14", "linux-aarch64", "aarch64", Some("apt")).unwrap().asset,
            "tapkvm-client_1.0.15_arm64.deb"
        );
        assert_eq!(
            pick(&r, "o/tapkvm", "1.0.14", "linux-armv7", "armv7", Some("dnf")).unwrap().asset,
            "tapkvm-client-1.0.15-1.armv7hl.rpm"
        );
        // D144: no headless builds any more: nothing for them, from a package or not.
        assert!(pick(&r, "o/tapkvm", "1.0.14", "linux-riscv64-headless", "riscv64", Some("apt")).is_none());
        assert!(pick(&r, "o/tapkvm", "1.0.14", "linux-x86_64-headless", "x86_64", None).is_none());
        assert_eq!(pick(&r, "o/tapkvm", "1.0.14", "windows-x86_64", "x86_64", None).unwrap().asset, "tapkvm-client-1.0.15-windows-x64.zip");
        // Not newer, no file for this copy, another repository's URLs, no signed list.
        assert!(pick(&r, "o/tapkvm", "1.0.15", "linux-aarch64", "aarch64", None).is_none());
        assert!(pick(&r, "o/tapkvm", "1.0.14", "linux-x86_64", "x86_64", None).is_none());
        assert!(pick(&r, "x/tapkvm", "1.0.14", "linux-aarch64", "aarch64", None).is_none());
        // 1.0.15: the repository in another case is the same one on GitHub.
        assert_eq!(
            pick(&r, "O/TapKVM", "1.0.14", "linux-aarch64", "aarch64", None).unwrap().asset,
            "tapkvm-client-1.0.15-linux-aarch64.tar.gz"
        );
        assert!(pick(&release("v1.0.15", &names[2..]), "o/tapkvm", "1.0.14", "linux-aarch64", "aarch64", None).is_none());
        let mut moved = r.clone();
        moved["assets"][2]["browser_download_url"] = json!(
            "https://github.com/o/tapkvm/releases/download/v1.0.15/../../../../x/y/releases/download/v1.0.15/tapkvm-client-1.0.15-linux-aarch64.tar.gz"
        );
        assert!(pick(&moved, "o/tapkvm", "1.0.14", "linux-aarch64", "aarch64", None).is_none());
        for junk in [json!({}), json!({ "tag_name": "latest" }), json!({ "tag_name": "v1.0.15", "assets": "x" })] {
            assert!(pick(&junk, "o/tapkvm", "1.0.14", "linux-aarch64", "aarch64", None).is_none());
        }
    }

    /// D153, D198: a package for older systems gets its own kind again. It got the main
    /// package, which such a system cannot install.
    #[test]
    fn a_package_for_older_systems_is_updated_with_its_own_kind() {
        let names = [
            "SHA256SUMS",
            "SHA256SUMS.sig",
            "tapkvm-client_1.5.0_amd64.deb",
            "tapkvm-client-compat_1.5.0_amd64.deb",
            "tapkvm-client-compat-1.5.0-1.x86_64.rpm",
        ];
        let r = release("client-v1.5.0", &names);
        let of = |platform: &str, m: &'static str| pick(&r, "o/tapkvm", "1.4.0", platform, "x86_64", Some(m)).map(|o| o.asset);
        assert_eq!(of("linux-x86_64", "apt").as_deref(), Some("tapkvm-client_1.5.0_amd64.deb"));
        assert_eq!(of("linux-x86_64-compat", "apt").as_deref(), Some("tapkvm-client-compat_1.5.0_amd64.deb"));
        assert_eq!(of("linux-x86_64-compat", "dnf").as_deref(), Some("tapkvm-client-compat-1.5.0-1.x86_64.rpm"));
    }

    #[test]
    fn only_a_signed_and_listed_download_is_put_to_use() {
        let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let keys = vec![key.public().to_vec()];
        let d = std::env::temp_dir().join(format!("tapkvm-gh-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        use sha2::{Digest, Sha256};
        // A package: kept in the downloads folder, with the command.
        let deb = b"a client package".to_vec();
        let offer = Offer {
            version: "1.0.15".into(),
            repo: "o/tapkvm".into(),
            tag: "v1.0.15".into(),
            asset: "tapkvm-client_1.0.15_arm64.deb".into(),
            kind: Kind::Package { manager: "apt" },
        };
        let sums = format!("{}  tapkvm-client_1.0.15_arm64.deb\n", hex::encode(Sha256::digest(&deb)));
        let sig = hex::encode(key.sign(sums.as_bytes()));
        let exe = d.join("tapkvm-client");
        std::fs::write(&exe, b"old").unwrap();
        let got = install_from(&offer, sums.as_bytes(), &sig, &deb, &exe, &d.join("Downloads"), &keys).unwrap();
        let path = d.join("Downloads").join("tapkvm-client_1.0.15_arm64.deb");
        assert_eq!(got, Installed::Downloaded { path: path.clone(), command: format!("sudo apt install {}", path.display()) });
        assert_eq!(std::fs::read(&path).unwrap(), deb);
        // Changed on the way, or signed by another key: refused, nothing kept or replaced.
        let other = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(install_from(&offer, sums.as_bytes(), &sig, b"tampered", &exe, &d.join("Downloads"), &keys).is_err());
        assert!(
            install_from(&offer, sums.as_bytes(), &hex::encode(other.sign(sums.as_bytes())), &deb, &exe, &d.join("Downloads"), &keys)
                .is_err()
        );
        assert!(install_from(&offer, sums.as_bytes(), &sig, &deb, &exe, &d.join("Downloads"), &[]).is_err(), "no keys built in");
        assert!(!path.exists());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D170: a package downloaded and checked earlier is used again, never
    /// downloaded twice; a changed or partial file is not.
    #[test]
    fn a_package_checked_before_is_not_downloaded_again() {
        use sha2::{Digest, Sha256};
        let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let keys = vec![key.public().to_vec()];
        let d = std::env::temp_dir().join(format!("tapkvm-gh-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let deb = b"a client package".to_vec();
        let offer = Offer {
            version: "1.2.0".into(),
            repo: "o/tapkvm".into(),
            tag: "v1.2.0".into(),
            asset: "tapkvm-client_1.2.0_amd64.deb".into(),
            kind: Kind::Package { manager: "apt" },
        };
        let sums = format!("{}  tapkvm-client_1.2.0_amd64.deb\n", hex::encode(Sha256::digest(&deb)));
        let sig = hex::encode(key.sign(sums.as_bytes()));
        let path = d.join(&offer.asset);
        assert_eq!(checked_in_downloads(&offer, sums.as_bytes(), &sig, &d, &keys), None, "not there yet");
        std::fs::write(&path, &deb[..5]).unwrap();
        assert_eq!(checked_in_downloads(&offer, sums.as_bytes(), &sig, &d, &keys), None, "a partial file");
        std::fs::write(&path, &deb).unwrap();
        assert_eq!(checked_in_downloads(&offer, sums.as_bytes(), &sig, &d, &keys), Some(path.clone()));
        assert_eq!(checked_in_downloads(&offer, sums.as_bytes(), &sig, &d, &[]), None, "no keys, no trust");
        // A program is never taken from the Downloads folder.
        let program = Offer { kind: Kind::Program { entry: "x".into() }, ..offer };
        assert_eq!(checked_in_downloads(&program, sums.as_bytes(), &sig, &d, &keys), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The names in the two signed lists of a published release (1.1.6), at `v`.
    fn lists(v: &str) -> [(&'static str, Vec<String>); 2] {
        let n = |names: &[&str]| names.iter().map(|n| n.replace("{v}", v)).collect();
        [
            (
                "SHA256SUMS",
                n(&[
                    "tapkvm-client-{v}-linux-x86_64.tar.gz",
                    "tapkvm-client_{v}_amd64.deb",
                    "tapkvm-client-{v}-1.x86_64.rpm",
                    "tapkvm-client-{v}-windows-x64.zip",
                ]),
            ),
            (
                "SHA256SUMS-desktop",
                n(&["tapkvm-client-{v}-windows-x64.zip", "TapKVM-{v}-macos-apple-silicon.dmg", "tapkvm-android-{v}.apk"]),
            ),
        ]
    }

    /// Audit B3: a Mac was never offered an update from GitHub (no file for
    /// macos-aarch64), and writing a new program into TapKVM.app would break
    /// the bundle's signature. A copy inside an .app bundle is updated like a
    /// package: the signed disk image is downloaded, checked against the
    /// signed list and kept, and the window says to open it.
    ///
    /// The release lists the disk image only in `SHA256SUMS-desktop`; the client
    /// looked in `SHA256SUMS`, so each update on a Mac failed.
    #[tokio::test]
    async fn a_mac_gets_the_signed_disk_image_never_an_in_place_replace() {
        use sha2::{Digest, Sha256};
        let exe = Path::new("/Applications/TapKVM.app/Contents/MacOS/tapkvm-client");
        assert_eq!(crate::update::package_manager_of(exe, Path::new("/")), Some("disk-image"));
        assert_eq!(crate::update::package_manager_of(Path::new("/opt/tapkvm/tapkvm-client"), Path::new("/")), None);
        // A release as published: every file, and the two lists, each signed.
        let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
        let mut files = std::collections::BTreeMap::<String, Vec<u8>>::new();
        for (list, names) in lists("1.0.18") {
            let mut sums = String::new();
            for n in names {
                let body = format!("the file {n}").into_bytes();
                sums += &format!("{}  {n}\n", hex::encode(Sha256::digest(&body)));
                files.insert(n, body);
            }
            files.insert(format!("{list}.sig"), hex::encode(key.sign(sums.as_bytes())).into_bytes());
            files.insert(list.into(), sums.into_bytes());
        }
        let release_of = |leave_out: &str| {
            let names: Vec<&str> = files.keys().map(String::as_str).filter(|n| *n != leave_out).collect();
            release("v1.0.18", &names)
        };
        let mac = |r: &Value| pick(r, "o/tapkvm", "1.0.17", "macos-aarch64", "aarch64", Some("disk-image"));
        let p = mac(&release_of("")).unwrap();
        assert_eq!(p.asset, "TapKVM-1.0.18-macos-apple-silicon.dmg");
        assert_eq!(p.kind, Kind::Package { manager: "disk-image" });
        // No disk image in the release: nothing offered (never a bare program).
        assert!(mac(&release_of("TapKVM-1.0.18-macos-apple-silicon.dmg")).is_none());
        let d = std::env::temp_dir().join(format!("tapkvm-gh-dmg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let keys = [key.public().to_vec()];
        let get = |url: String, _max: u64| {
            let name = tapkvm_pkg::release::release_download_name(&url, "o/tapkvm", "v1.0.18").expect("a file of this release");
            std::future::ready(files.get(name).cloned().ok_or_else(|| anyhow!("404 {name}")))
        };
        let got = install_with(&p, exe, &d, &keys, get).await.unwrap();
        let path = d.join("TapKVM-1.0.18-macos-apple-silicon.dmg");
        assert_eq!(got, Installed::Downloaded { path: path.clone(), command: format!("open \"{}\"", path.display()) });
        assert_eq!(std::fs::read(&path).unwrap(), files["TapKVM-1.0.18-macos-apple-silicon.dmg"]);
        // The list of the disk image, or its signature, is missing: not offered.
        assert!(mac(&release_of("SHA256SUMS-desktop")).is_none());
        assert!(mac(&release_of("SHA256SUMS-desktop.sig")).is_none());
        // Windows and Linux files stay with SHA256SUMS.
        let r = release_of("SHA256SUMS-desktop");
        for (platform, manager) in
            [("windows-x86_64", None), ("linux-x86_64", None), ("linux-x86_64", Some("apt")), ("linux-x86_64", Some("dnf"))]
        {
            let p = pick(&r, "o/tapkvm", "1.0.17", platform, "x86_64", manager).unwrap_or_else(|| panic!("{platform} {manager:?}"));
            assert_eq!(sums_name(&p.kind), "SHA256SUMS", "{platform}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
