//! The file manager: list, read, write, upload, delete, with path rules.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;
use crate::page::Page;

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

/// What the file manager must not reach (D81): TapKVM's own accounts, keys and
/// audit trail. A person who may manage files is not thereby able to read
/// password hashes and authenticator secrets, or to edit the audit database.
/// Backups (which need their own permission and are audited) are the way to
/// copy that data. A backup archive is not encrypted: keep it somewhere safe.
#[derive(Debug, Default, Clone)]
pub struct Sealed {
    /// Folders and files that are out of reach, with everything inside.
    roots: Vec<PathBuf>,
    /// Folders inside a sealed one that stay reachable (disk images, app downloads).
    open: Vec<PathBuf>,
}

impl Sealed {
    pub fn new(roots: &[&Path], open: &[&Path]) -> Self {
        // Each path as written and as it resolves (a sealed folder may itself
        // be reached through a symlink, e.g. a data folder on a share).
        let both = |v: &[&Path]| {
            let mut out: Vec<PathBuf> = Vec::new();
            for p in v {
                for q in [p.to_path_buf(), resolve(p)] {
                    if !out.contains(&q) {
                        out.push(q);
                    }
                }
            }
            out
        };
        Sealed { roots: both(roots), open: both(open) }
    }

    /// The data folder (database, TLS keys) except disk images and app
    /// downloads; the configuration folder; the hotspot password; the
    /// first-run credentials file; the Cloudflare tunnel token (D159).
    pub fn for_config(cfg: &crate::config::Config) -> Self {
        let data = cfg.server.data_dir.clone();
        let media = crate::kvm::media::dir(cfg);
        let clients = data.join("clients");
        let psk = PathBuf::from(&cfg.network.hotspot_password_file);
        // The server's runtime folder too: database snapshots for backups and
        // the alert mailer's settings pass through it.
        let run = crate::app::runtime_dir();
        // Update releases keep database copies for going back (D89).
        let releases = Path::new(crate::update::BASE).join("releases");
        Sealed::new(
            &[
                &data,
                Path::new("/etc/tapkvm"),
                Path::new(crate::netd_tunnel::DIR),
                &psk,
                Path::new("/root/tapkvm-admin-credentials.txt"),
                &run,
                &releases,
                Path::new(super::restore::STAGING),
                Path::new("/var/log/tapkvm-update"),
                Path::new(crate::netd_packages::RECORDS),
            ],
            &[&media, &clients],
        )
    }

    /// Is `path` inside a sealed folder (and not inside an open one), or an
    /// TapKVM backup wherever it was written (gap G3b: scheduled backups go to a
    /// folder the owner picks, and each holds the whole database)?
    pub fn inside(&self, path: &Path) -> bool {
        [path.to_path_buf(), resolve(path)]
            .iter()
            .any(|p| is_backup_file(p) || (self.roots.iter().any(|r| p.starts_with(r)) && !self.open.iter().any(|o| p.starts_with(o))))
    }

    /// Sealed folders below `path`: moving, deleting or archiving `path`
    /// would take them along.
    pub fn below(&self, path: &Path) -> Vec<&PathBuf> {
        let r = resolve(path);
        self.roots.iter().filter(|s| s.as_path() != path && (s.starts_with(path) || s.starts_with(&r))).collect()
    }
}

/// `path` with symlinks followed as far as it exists (the rest appended).
fn resolve(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(real) = cur.canonicalize() {
            return rest.iter().rev().fold(real, |p, c| p.join(c));
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent().map(Path::to_path_buf)) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                cur = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The image in the virtual drive (D74) is in use by the source. Deleted or
/// moved, it would stay in the drive and keep its disk space with no name:
/// refused, also for a folder that holds it.
fn not_in_drive(target: &Path) -> anyhow::Result<()> {
    use crate::netd_tools::host;
    let lun = format!("{}/{}/functions/{}/lun.0/file", crate::netd_kvm::GADGET_ROOT, crate::netd_kvm::GADGET, crate::kvm::media::FUNCTION);
    let image = std::fs::read_to_string(host::path(&lun)).unwrap_or_default();
    let image = image.trim_end_matches('\n');
    anyhow::ensure!(
        image.is_empty() || !resolve(Path::new(image)).starts_with(resolve(target)),
        "{image} is in the virtual drive: eject it first (Virtual media)"
    );
    Ok(())
}

/// An TapKVM backup archive (finished or being written), by its name.
pub fn is_backup_file(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Plain (before D107) and encrypted archives, and either while being written.
    (n.starts_with("tapkvm-backup-") && (n.ends_with(".tar.gz") || n.ends_with(crate::backup_crypt::EXT)))
        || (n.starts_with(".tapkvm-backup-") && n.ends_with(".part"))
}

/// How many entries the backup search looks at before giving up.
const BACKUP_SEARCH_LIMIT: usize = 20_000;

/// What the backup search found below a folder.
#[derive(Debug, PartialEq, Eq)]
enum BackupSearch {
    Found(PathBuf),
    NotFound,
    /// More entries than [`BACKUP_SEARCH_LIMIT`]: unknown, so treated as found (D142).
    TooBig,
}

/// Look for a TapKVM backup inside `dir`. Symlinked folders are not followed
/// (a delete or move only removes the link); a folder with more entries than
/// the search looks at is `TooBig`, which used to count as "no backup".
fn backup_below(dir: &Path) -> BackupSearch {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > BACKUP_SEARCH_LIMIT {
                return BackupSearch::TooBig;
            }
            let p = e.path();
            if is_backup_file(&p) {
                return BackupSearch::Found(p);
            }
            // DirEntry::file_type doesn't follow symlinks.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            }
        }
    }
    BackupSearch::NotFound
}

static SEALED: std::sync::OnceLock<Sealed> = std::sync::OnceLock::new();

/// Set once when the root helper starts.
pub fn seal(s: Sealed) {
    let _ = SEALED.set(s);
}

const SEALED_MSG: &str = "TapKVM's own data (accounts, keys, audit trail, configuration) cannot be opened or changed in the file manager. Use System → Storage & backup → Backups to copy it.";

/// Refuse a path inside a sealed folder.
pub(crate) fn not_sealed(s: Option<&Sealed>, path: &Path) -> anyhow::Result<()> {
    if let Some(s) = s {
        anyhow::ensure!(!s.inside(path), "{SEALED_MSG}");
    }
    Ok(())
}

/// Refuse a path inside a sealed folder or holding one.
pub(crate) fn not_sealed_tree(s: Option<&Sealed>, path: &Path) -> anyhow::Result<()> {
    not_sealed(s, path)?;
    if s.is_some() && path.is_dir() {
        match backup_below(path) {
            BackupSearch::Found(b) => {
                anyhow::bail!("{} holds a TapKVM backup ({}), which the file manager does not touch", path.display(), b.display())
            }
            BackupSearch::TooBig => anyhow::bail!("this folder is too large to check for TapKVM backups. Remove it through SSH."),
            BackupSearch::NotFound => {}
        }
    }
    if let Some(s) = s
        && let Some(inner) = s.below(path).first()
    {
        anyhow::bail!("{} holds TapKVM's own data ({}), which the file manager does not touch", path.display(), inner.display());
    }
    Ok(())
}

/// `tar` options that leave sealed folders below `dir` out of an archive of
/// it (member names start with `dir`'s own name).
pub(crate) fn tar_excludes(s: Option<&Sealed>, dir: &Path) -> Vec<String> {
    let (Some(s), Some(parent)) = (s, dir.parent()) else { return vec![] };
    let real_parent = resolve(dir).parent().map(Path::to_path_buf).unwrap_or_else(|| parent.to_path_buf());
    let mut out: Vec<String> = Vec::new();
    for root in s.below(dir) {
        if let Ok(rel) = root.strip_prefix(parent).or_else(|_| root.strip_prefix(&real_parent)) {
            let x = format!("--exclude={}", rel.display());
            if !out.contains(&x) {
                out.push(x);
            }
        }
    }
    if !out.is_empty() {
        out.splice(0..0, ["--anchored".to_string(), "--no-wildcards".to_string()]);
    }
    out
}

pub(crate) const PROTECTED: &[&str] =
    &["/", "/bin", "/boot", "/boot/firmware", "/dev", "/etc", "/home", "/lib", "/proc", "/root", "/run", "/sbin", "/sys", "/usr", "/var"];

pub(crate) fn mode_string(m: u32) -> String {
    let mut s = String::new();
    for shift in [6, 3, 0] {
        let b = (m >> shift) & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

pub fn list_dir(p: &str, page: Page) -> Res {
    list_dir_with(SEALED.get(), p, page)
}

/// [`list_dir`] with the sealed paths `s` (the helper's: [`seal`]). Folders come first. Only the
/// rows of the page are examined: a folder can have a hundred thousand files.
pub(crate) fn list_dir_with(s: Option<&Sealed>, p: &str, page: Page) -> Res {
    use std::os::unix::fs::MetadataExt;
    let path = clean_path(p)?;
    not_sealed(s, &path)?;
    let mut names = vec![];
    for e in std::fs::read_dir(&path)? {
        let e = e?;
        let Ok(ty) = e.file_type() else { continue };
        let dir = if ty.is_symlink() { std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()) } else { ty.is_dir() };
        let name = e.file_name();
        names.push((!dir, name.to_string_lossy().to_lowercase(), name));
    }
    names.sort();
    let (total, rows) = (names.len(), page.of(names.len()));
    let users = passwd();
    let owner = |uid: u32| users.iter().find(|u| u.uid == uid).map(|u| u.name.clone()).unwrap_or_else(|| uid.to_string());
    let mut entries = vec![];
    for (_, _, name) in &names[rows.clone()] {
        let file = std::path::Path::new(&path).join(name);
        // Deleted since the list was read.
        let Ok(lmd) = file.symlink_metadata() else { continue };
        let is_link = lmd.file_type().is_symlink();
        let md = if is_link { std::fs::metadata(&file).unwrap_or(lmd.clone()) } else { lmd.clone() };
        let kind = if md.is_dir() {
            "dir"
        } else if md.is_file() {
            "file"
        } else {
            "other"
        };
        entries.push(json!({
            "name": name.to_string_lossy(),
            "kind": kind,
            "link": is_link.then(|| std::fs::read_link(&file).ok().map(|t| t.to_string_lossy().into_owned())).flatten(),
            "size": md.len(),
            "mtime": md.mtime(),
            "mode": mode_string(md.mode()),
            "owner": owner(md.uid()),
        }));
    }
    Ok(json!({ "path": path, "entries": entries, "offset": rows.start, "total": total }))
}

pub fn mkdir(p: &str) -> Res {
    mkdir_with(SEALED.get(), p)
}

pub(crate) fn mkdir_with(s: Option<&Sealed>, p: &str) -> Res {
    let path = clean_path(p)?;
    not_sealed(s, &path)?;
    std::fs::create_dir_all(&path)?;
    Ok(json!({ "path": path }))
}

pub fn rename(from: &str, to: &str) -> Res {
    rename_with(SEALED.get(), from, to)
}

pub(crate) fn rename_with(s: Option<&Sealed>, from: &str, to: &str) -> Res {
    let (f, t) = (clean_path(from)?, clean_path(to)?);
    anyhow::ensure!(!PROTECTED.contains(&f.to_str().unwrap_or("")), "refusing to rename {}", f.display());
    not_sealed_tree(s, &f)?;
    not_sealed(s, &t)?;
    anyhow::ensure!(!t.exists(), "{} already exists", t.display());
    if !f.is_symlink() {
        not_in_drive(&f)?;
    }
    std::fs::rename(&f, &t)?;
    Ok(json!({ "path": t }))
}

pub fn delete(p: &str, recursive: bool) -> Res {
    delete_with(SEALED.get(), p, recursive)
}

pub(crate) fn delete_with(sealed: Option<&Sealed>, p: &str, recursive: bool) -> Res {
    let path = clean_path(p)?;
    anyhow::ensure!(!PROTECTED.contains(&path.to_str().unwrap_or("")), "refusing to delete {}", path.display());
    // The path's own place is checked before looking at it, so the answer
    // doesn't depend on whether a sealed file exists right now (the database
    // is briefly moved aside on every save) and doesn't tell whether it does.
    if let Some(s) = sealed {
        let at = path.parent().map(resolve).unwrap_or_default().join(path.file_name().unwrap_or_default());
        anyhow::ensure!(!s.roots.iter().any(|r| at.starts_with(r)) || s.open.iter().any(|o| at.starts_with(o)), "{SEALED_MSG}");
    }
    let md = path.symlink_metadata()?;
    // A symlink is removed as a link (its target is untouched), so its place
    // is all that matters; anything else is checked with what it holds.
    if !md.file_type().is_symlink() {
        not_sealed_tree(sealed, &path)?;
        not_in_drive(&path)?;
    }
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

pub(crate) async fn write_header<W: AsyncWrite + Unpin>(w: &mut W, r: NetdResponse) -> std::io::Result<()> {
    let mut line = serde_json::to_string(&r).unwrap_or_default();
    line.push('\n');
    w.write_all(line.as_bytes()).await
}

/// Stream a child process's stdout (e.g. `tar czf -`) after an OK header.
pub(crate) async fn stream_cmd<W: AsyncWrite + Unpin>(w: &mut W, header: Value, prog: &str, args: &[&str]) -> std::io::Result<()> {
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
    download_with(SEALED.get(), p, w).await
}

pub(crate) async fn download_with<W: AsyncWrite + Unpin>(sealed: Option<&Sealed>, p: &str, w: &mut W) -> std::io::Result<()> {
    let path = match clean_path(p) {
        Ok(p) => p,
        Err(e) => return write_header(w, NetdResponse::err(e)).await,
    };
    if let Err(e) = not_sealed(sealed, &path) {
        return write_header(w, NetdResponse::err(e)).await;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "root".into());
    match std::fs::metadata(&path) {
        Ok(md) if md.is_dir() => {
            let parent = path.parent().unwrap_or(Path::new("/")).to_string_lossy().into_owned();
            // A folder that holds TapKVM's own data is archived without it (D81).
            let skip = tar_excludes(sealed, &path);
            let mut args: Vec<&str> = skip.iter().map(String::as_str).collect();
            // And TapKVM backups wherever they are in it (gap G3b).
            if sealed.is_some() {
                args.extend([
                    "--wildcards",
                    "--no-anchored",
                    "--exclude=tapkvm-backup-*.tar.gz",
                    "--exclude=tapkvm-backup-*.tapkvmbak",
                    "--exclude=.tapkvm-backup-*.part",
                ]);
            }
            args.extend(["-C", &parent, "-czf", "-", &name]);
            stream_cmd(w, json!({ "name": format!("{name}.tar.gz"), "size": null }), "tar", &args).await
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

/// A file to show in the browser (item 9): the same path rules as a
/// download, the link resolved first and opened without following a link
/// again, so a link swapped in meanwhile can't lead into sealed data.
/// Returns the open file, its size and its name.
pub(crate) fn open_for_view(sealed: Option<&Sealed>, p: &str) -> anyhow::Result<(std::fs::File, u64, String)> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = clean_path(p)?;
    not_sealed(sealed, &path)?;
    let real = path.canonicalize()?;
    not_sealed(sealed, &real)?;
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(&real)?;
    let md = f.metadata()?;
    anyhow::ensure!(md.is_file(), "{} is not a file", path.display());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((f, md.len(), name))
}

/// Stream the part of a file a `Range` header asks for: a header with the
/// file's name and size and the plan (`crate::httprange`), then exactly the
/// bytes it names (none when the range is unsatisfiable).
pub async fn view<W: AsyncWrite + Unpin>(p: &str, range: Option<&str>, w: &mut W) -> std::io::Result<()> {
    view_with(SEALED.get(), p, range, w).await
}

pub(crate) async fn view_with<W: AsyncWrite + Unpin>(
    sealed: Option<&Sealed>,
    p: &str,
    range: Option<&str>,
    w: &mut W,
) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let (mut f, total, name) = match open_for_view(sealed, p) {
        Ok(x) => x,
        Err(e) => return write_header(w, NetdResponse::err(e)).await,
    };
    let plan = crate::httprange::parse_range(range, total);
    let (offset, len) = match plan {
        crate::httprange::Plan::Full => (0, total),
        crate::httprange::Plan::Part { offset, len } => (offset, len),
        crate::httprange::Plan::Unsatisfiable => (0, 0),
    };
    write_header(w, NetdResponse::ok(json!({ "name": name, "size": total, "plan": plan }))).await?;
    f.seek(SeekFrom::Start(offset))?;
    tokio::io::copy(&mut tokio::fs::File::from_std(f).take(len), w).await?;
    w.flush().await
}

/// Receive exactly `size` bytes into `dest` atomically (temp file + rename).
pub(crate) async fn receive<R: AsyncBufRead + Unpin>(r: &mut R, size: u64, dest: &Path) -> anyhow::Result<()> {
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
pub(crate) async fn drain<R: AsyncBufRead + Unpin>(r: &mut R, size: u64) {
    let _ = tokio::io::copy(&mut r.take(size), &mut tokio::io::sink()).await;
}

pub async fn upload<R: AsyncBufRead + Unpin>(r: &mut R, p: &str, size: u64, overwrite: bool) -> Res {
    upload_with(SEALED.get(), r, p, size, overwrite).await
}

pub(crate) async fn upload_with<R: AsyncBufRead + Unpin>(sealed: Option<&Sealed>, r: &mut R, p: &str, size: u64, overwrite: bool) -> Res {
    let path = match clean_path(p) {
        Ok(p) => p,
        Err(e) => {
            drain(r, size).await;
            return Err(e);
        }
    };
    if let Err(e) = not_sealed(sealed, &path) {
        drain(r, size).await;
        return Err(e);
    }
    if path.exists() && !overwrite {
        drain(r, size).await;
        anyhow::bail!("{} already exists", path.display());
    }
    if path.is_dir() {
        drain(r, size).await;
        anyhow::bail!("{} is a directory", path.display());
    }
    if path.exists()
        && let Err(e) = not_in_drive(&path)
    {
        drain(r, size).await;
        return Err(e);
    }
    receive(r, size, &path).await?;
    Ok(json!({ "path": path, "size": size }))
}

#[cfg(test)]
mod sealed_tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("sealed-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["var/tapkvm/media", "var/tapkvm/clients", "var/other", "etc/tapkvm", "home/u"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        std::fs::write(d.join("var/tapkvm/tapkvm.db"), b"db").unwrap();
        d.canonicalize().unwrap()
    }

    fn sealed(d: &Path) -> Sealed {
        Sealed::new(
            &[&d.join("var/tapkvm"), &d.join("etc/tapkvm"), &d.join("etc/hotspot.psk")],
            &[&d.join("var/tapkvm/media"), &d.join("var/tapkvm/clients")],
        )
    }

    /// The image in the virtual drive is in use by the source: it, and every
    /// folder above it, stays until it is ejected.
    #[tokio::test]
    async fn the_image_in_the_drive_is_not_deleted_moved_or_replaced() {
        use crate::netd_tools::host::script::{Script, machine, put};
        let d = tree("drive");
        let (img, other) = (d.join("var/other/isos/a.iso"), d.join("var/other/b.iso"));
        std::fs::create_dir_all(img.parent().unwrap()).unwrap();
        std::fs::write(&img, b"iso").unwrap();
        std::fs::write(&other, b"iso").unwrap();
        std::os::unix::fs::symlink(img.parent().unwrap(), d.join("link")).unwrap();
        let lun = "/sys/kernel/config/usb_gadget/tapkvm/functions/mass_storage.usb0/lun.0/file";
        let (fk, _, root) = machine("files-drive", Script::new());
        put(&root, lun, &format!("{}\n", img.display()));
        crate::netd_tools::host::with(fk, async {
            let text = |p: &Path| p.to_string_lossy().into_owned();
            let refused = |r: Res| assert!(r.unwrap_err().to_string().contains("eject"));
            for p in [&img, &d.join("link/a.iso"), &d.join("var/other/isos"), &d.join("var/other")] {
                refused(delete_with(None, &text(p), true));
                refused(rename_with(None, &text(p), &text(&d.join("moved"))));
            }
            refused(upload_with(None, &mut &b"new"[..], &text(&img), 3, true).await);
            assert_eq!(std::fs::read(&img).unwrap(), b"iso");
            // Another file, and a link to the folder: only the link goes.
            delete_with(None, &text(&other), false).unwrap();
            delete_with(None, &text(&d.join("link")), false).unwrap();
            // Ejected.
            put(&root, lun, "\n");
            delete_with(None, &text(&d.join("var/other/isos")), true).unwrap();
        })
        .await;
        assert!(!img.exists());
    }

    #[test]
    fn own_data_is_out_of_reach_but_images_and_downloads_are_not() {
        let d = tree("reach");
        let s = sealed(&d);
        for p in
            ["var/tapkvm", "var/tapkvm/tapkvm.db", "var/tapkvm/key.pem", "var/tapkvm/new/file", "etc/tapkvm/config.toml", "etc/hotspot.psk"]
        {
            assert!(s.inside(&d.join(p)), "{p} must be sealed");
            assert!(not_sealed(Some(&s), &d.join(p)).is_err());
        }
        for p in [
            "var/tapkvm/media",
            "var/tapkvm/media/a.iso",
            "var/tapkvm/clients/app.zip",
            "var/other",
            "var",
            "etc",
            "home/u/x",
            "var/tapkvm2",
        ] {
            assert!(!s.inside(&d.join(p)), "{p} must stay reachable");
        }
        // Nothing is sealed before the helper has set it up (tests, other tools).
        assert!(not_sealed(None, &d.join("var/tapkvm/tapkvm.db")).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 1.0.15 (e2e, once): deleting the database while a flush had just
    /// moved it aside (tapkvm.db → .prev, then the new file renamed in)
    /// answered "No such file or directory": the delete looked the path up
    /// before checking it was sealed. The answer must not depend on whether a
    /// sealed file exists at that moment (nor tell anyone whether it does).
    #[test]
    fn a_sealed_path_is_refused_whether_or_not_it_exists() {
        let d = tree("missing");
        let s = sealed(&d);
        // As during a flush: the database is moved aside for a moment.
        std::fs::rename(d.join("var/tapkvm/tapkvm.db"), d.join("var/tapkvm/tapkvm.db.prev")).unwrap();
        std::os::unix::fs::symlink(d.join("var/tapkvm"), d.join("home/u/data")).unwrap();
        for p in ["var/tapkvm/tapkvm.db", "var/tapkvm/not-there", "etc/tapkvm/gone.toml", "home/u/data/not-there"] {
            let path = d.join(p);
            assert!(!path.exists(), "{p} must be missing for this test");
            let e = delete_with(Some(&s), path.to_str().unwrap(), false).unwrap_err().to_string();
            assert!(e.contains("file manager"), "delete {p}: {e}");
            let e = rename_with(Some(&s), path.to_str().unwrap(), d.join("home/u/x").to_str().unwrap()).unwrap_err().to_string();
            assert!(e.contains("file manager"), "rename {p}: {e}");
        }
        // Outside the sealed folders a missing file is still just missing.
        let e = delete_with(Some(&s), d.join("home/u/not-there").to_str().unwrap(), false).unwrap_err().to_string();
        assert!(e.contains("No such file"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_symlink_does_not_get_around_it() {
        let d = tree("link");
        let s = sealed(&d);
        std::os::unix::fs::symlink(d.join("var/tapkvm"), d.join("home/u/data")).unwrap();
        std::os::unix::fs::symlink(d.join("var/tapkvm/tapkvm.db"), d.join("home/u/db")).unwrap();
        std::os::unix::fs::symlink(d.join("var"), d.join("home/u/v")).unwrap();
        for p in ["home/u/data", "home/u/data/tapkvm.db", "home/u/db", "home/u/v/tapkvm/tapkvm.db", "home/u/data/not-there-yet"] {
            assert!(s.inside(&d.join(p)), "{p} reaches sealed data through a link");
        }
        assert!(!s.inside(&d.join("home/u/v/other")), "a link to somewhere else is fine");
        assert!(!s.inside(&d.join("home/u/data/media/a.iso")), "the open folder stays open through a link");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn folders_that_hold_it_cannot_be_moved_or_deleted_and_are_archived_without_it() {
        let d = tree("below");
        let s = sealed(&d);
        assert!(not_sealed_tree(Some(&s), &d.join("var")).is_err(), "moving var would move the data");
        assert!(not_sealed_tree(Some(&s), &d.join("etc")).is_err());
        assert!(not_sealed_tree(Some(&s), &d.join("var/other")).is_ok());
        assert!(not_sealed_tree(Some(&s), &d.join("var/tapkvm/media")).is_ok());
        assert!(not_sealed_tree(Some(&s), &d.join("home")).is_ok());

        assert_eq!(tar_excludes(Some(&s), &d.join("var")), ["--anchored", "--no-wildcards", "--exclude=var/tapkvm"]);
        assert_eq!(
            tar_excludes(Some(&s), &d.join("etc")),
            ["--anchored", "--no-wildcards", "--exclude=etc/tapkvm", "--exclude=etc/hotspot.psk"]
        );
        assert!(tar_excludes(Some(&s), &d.join("home")).is_empty());
        assert!(tar_excludes(None, &d.join("var")).is_empty());

        // The real tar honours them.
        let out = std::process::Command::new("tar")
            .args(tar_excludes(Some(&s), &d.join("var")))
            .args(["-C", d.to_str().unwrap(), "-cf", "-", "var"])
            .output()
            .unwrap();
        let list = std::process::Command::new("tar")
            .args(["-tf", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        list.stdin.as_ref().unwrap().write_all(&out.stdout).unwrap();
        let names = String::from_utf8(list.wait_with_output().unwrap().stdout).unwrap();
        assert!(names.contains("var/other/"), "{names}");
        assert!(!names.contains("tapkvm"), "sealed data in the archive: {names}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn backups_in_the_owners_folder_are_sealed_too() {
        let d = tree("backups");
        let s = sealed(&d);
        std::fs::create_dir_all(d.join("mnt/usb/tapkvm")).unwrap();
        std::fs::write(d.join("mnt/usb/tapkvm/tapkvm-backup-box-1700000000.tar.gz"), b"x").unwrap();
        std::fs::write(d.join("mnt/usb/notes.txt"), b"x").unwrap();
        assert!(not_sealed(Some(&s), &d.join("mnt/usb/tapkvm/tapkvm-backup-box-1700000000.tar.gz")).is_err());
        assert!(s.inside(&d.join("mnt/usb/tapkvm/.tapkvm-backup-box-1.tar.gz.part")));
        // Encrypted backups (D107) are sealed the same way, finished or being written.
        std::fs::create_dir_all(d.join("mnt/nas")).unwrap();
        std::fs::write(d.join("mnt/nas/tapkvm-backup-box-1700000001.tapkvmbak"), b"x").unwrap();
        assert!(not_sealed(Some(&s), &d.join("mnt/nas/tapkvm-backup-box-1700000001.tapkvmbak")).is_err());
        assert!(s.inside(&d.join("mnt/nas/.tapkvm-backup-box-2.tapkvmbak.part")));
        assert!(not_sealed_tree(Some(&s), &d.join("mnt/nas")).is_err(), "nor the folder holding one");
        assert!(not_sealed(Some(&s), &d.join("mnt/usb/notes.txt")).is_ok(), "other files on the stick stay reachable");
        assert!(not_sealed_tree(Some(&s), &d.join("mnt/usb")).is_err(), "the folder holding a backup can't be moved or deleted");
        std::fs::create_dir_all(d.join("mnt/other")).unwrap();
        assert!(not_sealed_tree(Some(&s), &d.join("mnt/other")).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D142: the backup search gave up after 20 000 entries and reported "no
    /// backup", so a big folder with a backup deep inside could be deleted or
    /// moved. Now it is refused; symlinked folders are not followed.
    /// The backup is inside the big folder: its subfolders are searched after
    /// the whole folder is listed, which passes the limit first, whatever
    /// order the filesystem lists entries in (a sibling folder came first on
    /// GitHub's runners and in their containers, and was found instead).
    #[test]
    fn a_folder_too_big_to_search_is_refused() {
        let d = tree("too-big");
        let s = sealed(&d);
        let big = d.join("mnt/usb/photos");
        std::fs::create_dir_all(&big).unwrap();
        for i in 0..=BACKUP_SEARCH_LIMIT {
            std::fs::File::create(big.join(format!("img-{i:05}.jpg"))).unwrap();
        }
        let deep = big.join("zz/tapkvm");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("tapkvm-backup-box-1700000000.tapkvmbak"), b"x").unwrap();
        assert_eq!(backup_below(&d.join("mnt/usb")), BackupSearch::TooBig);
        let e = not_sealed_tree(Some(&s), &d.join("mnt/usb")).unwrap_err().to_string();
        assert!(e.contains("too large to check"), "{e}");
        // A folder of only the many photos is refused too: it can't be checked.
        assert!(not_sealed_tree(Some(&s), &big).is_err());
        // A link to the folder holding the backup is not followed.
        std::fs::create_dir_all(d.join("home/me")).unwrap();
        std::os::unix::fs::symlink(&deep, d.join("home/me/link")).unwrap();
        assert_eq!(backup_below(&d.join("home/me")), BackupSearch::NotFound);
        assert!(matches!(backup_below(&big.join("zz")), BackupSearch::Found(_)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn config_decides_what_is_sealed() {
        let mut cfg = crate::config::Config::default();
        cfg.server.data_dir = "/var/lib/tapkvm".into();
        let s = Sealed::for_config(&cfg);
        assert!(s.inside(Path::new("/var/lib/tapkvm/tapkvm.db")));
        assert!(s.inside(Path::new("/etc/tapkvm/config.toml")));
        assert!(s.inside(Path::new("/var/lib/tapkvm-updates/records/run-1.log")), "D197: its lines can have sign-in data");
        assert!(s.inside(Path::new("/var/lib/tapkvm-restore/x/tapkvm-data/tapkvm.db")), "a prepared restore");
        assert!(s.inside(Path::new("/etc/tapkvm/hotspot.psk")));
        assert!(s.inside(Path::new("/root/tapkvm-admin-credentials.txt")));
        assert!(!s.inside(Path::new("/var/lib/tapkvm/media/disk.img")));
        assert!(!s.inside(Path::new("/var/lib/tapkvm/clients/x")));
        assert!(!s.inside(Path::new("/etc/hostname")));
    }

    /// 1.2.0 audit: the Cloudflare tunnel token is a secret TapKVM keeps.
    #[test]
    fn the_tunnel_token_is_sealed() {
        let s = Sealed::for_config(&crate::config::Config::default());
        for p in ["/etc/tapkvm-tunnel/token", "/etc/tapkvm-tunnel", "/etc/tapkvm-tunnel/resolv.conf"] {
            assert!(not_sealed(Some(&s), Path::new(p)).is_err(), "{p}");
        }
        assert!(not_sealed(Some(&s), Path::new("/etc/tapkvm-tunnel-other")).is_ok(), "a name that only starts the same");
    }
}

/// The file manager's jobs on a folder of the test's own, with and without
/// sealed paths (D81).
#[cfg(test)]
mod manager_tests {
    use super::*;

    fn tree(name: &str) -> (PathBuf, Sealed) {
        let d = crate::testtmp::dir(&format!("files-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["data/media", "pub/sub"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        std::fs::write(d.join("data/tapkvm.db"), b"db").unwrap();
        std::fs::write(d.join("pub/Readme.txt"), b"read me").unwrap();
        std::fs::write(d.join("pub/a.txt"), b"a").unwrap();
        let d = d.canonicalize().unwrap();
        let s = Sealed::new(&[&d.join("data")], &[&d.join("data/media")]);
        (d, s)
    }

    fn p(d: &Path, rel: &str) -> String {
        d.join(rel).to_string_lossy().into_owned()
    }

    /// The viewer's answer: header line, then the bytes.
    async fn viewed(s: &Sealed, path: &str, range: Option<&str>) -> (Value, Vec<u8>) {
        let mut out = Vec::new();
        view_with(Some(s), path, range, &mut out).await.unwrap();
        let nl = out.iter().position(|b| *b == b'\n').unwrap();
        (serde_json::from_slice(&out[..nl]).unwrap(), out[nl + 1..].to_vec())
    }

    /// Item 9: the viewer reads only the bytes asked for, under the same
    /// rules as a download, and a link into sealed data is refused even though
    /// the link's own path is not sealed.
    #[tokio::test]
    async fn the_viewer_reads_ranges_under_the_download_rules() {
        let (d, s) = tree("view");
        let (h, body) = viewed(&s, &p(&d, "pub/Readme.txt"), Some("bytes=2-4")).await;
        assert_eq!((h["ok"].as_bool(), h["data"]["size"].as_u64(), body.as_slice()), (Some(true), Some(7), &b"ad "[..]));
        assert_eq!(h["data"]["plan"], json!({ "Part": { "offset": 2, "len": 3 } }));
        let (h, body) = viewed(&s, &p(&d, "pub/Readme.txt"), None).await;
        assert_eq!((h["data"]["plan"].as_str(), body.as_slice()), (Some("Full"), &b"read me"[..]));
        let (h, body) = viewed(&s, &p(&d, "pub/Readme.txt"), Some("bytes=100-")).await;
        assert_eq!((h["data"]["plan"].as_str(), body.len()), (Some("Unsatisfiable"), 0), "past the end: nothing");
        // Open-ended ranges come in chunks.
        std::fs::write(d.join("pub/big.mkv"), vec![7u8; (crate::httprange::OPEN_CHUNK + 10) as usize]).unwrap();
        let (h, body) = viewed(&s, &p(&d, "pub/big.mkv"), Some("bytes=0-")).await;
        assert_eq!(
            (body.len() as u64, h["data"]["size"].as_u64()),
            (crate::httprange::OPEN_CHUNK, Some(crate::httprange::OPEN_CHUNK + 10))
        );
        // Refused: a folder, sealed data, a way out, a link into sealed data.
        std::os::unix::fs::symlink(d.join("data/tapkvm.db"), d.join("pub/link")).unwrap();
        for (path, why) in [
            (p(&d, "pub"), "not a file"),
            (p(&d, "data/tapkvm.db"), "TapKVM's own data"),
            (format!("{}/../data/tapkvm.db", p(&d, "pub")), "'..'"),
            (p(&d, "pub/link"), "TapKVM's own data"),
            ("relative.txt".into(), "absolute"),
        ] {
            let (h, body) = viewed(&s, &path, Some("bytes=0-1")).await;
            assert_eq!(h["ok"], false, "{path}");
            assert!(h["error"].as_str().unwrap().contains(why), "{path}: {h}");
            assert!(body.is_empty(), "{path}: nothing sent");
        }
        // The open media folder inside the sealed one stays viewable.
        std::fs::write(d.join("data/media/a.txt"), b"img").unwrap();
        assert_eq!(viewed(&s, &p(&d, "data/media/a.txt"), None).await.1, b"img");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_listing_shows_folders_first_then_names_without_case_and_what_links_point_at() {
        let (d, s) = tree("list");
        std::os::unix::fs::symlink(d.join("pub/a.txt"), d.join("pub/link")).unwrap();
        std::os::unix::fs::symlink(d.join("pub/gone"), d.join("pub/dangling")).unwrap();
        let fifo = std::ffi::CString::new(p(&d, "pub/fifo")).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let v = list_dir_with(Some(&s), &p(&d, "pub"), Page::default()).unwrap();
        let e = v["entries"].as_array().unwrap();
        let names: Vec<&str> = e.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["sub", "a.txt", "dangling", "fifo", "link", "Readme.txt"]);
        let get = |n: &str| e.iter().find(|x| x["name"] == n).unwrap().clone();
        assert_eq!(
            (get("sub")["kind"].as_str(), get("a.txt")["kind"].as_str(), get("fifo")["kind"].as_str()),
            (Some("dir"), Some("file"), Some("other"))
        );
        assert_eq!(get("link")["kind"], "file", "a link is shown as what it points at");
        assert_eq!(get("link")["link"], p(&d, "pub/a.txt"));
        assert_eq!(get("dangling")["link"], p(&d, "pub/gone"));
        assert!(get("a.txt")["link"].is_null());
        assert_eq!((get("Readme.txt")["size"].as_u64(), get("Readme.txt")["mode"].as_str().map(str::len)), (Some(7), Some(9)));
        assert!(get("a.txt")["owner"].as_str().is_some_and(|o| !o.is_empty()));
        assert_eq!(v["path"], p(&d, "pub"));
        assert!(list_dir_with(Some(&s), &p(&d, "data"), Page::default()).unwrap_err().to_string().contains("cannot be opened or changed"));
        assert!(list_dir_with(None, "relative/path", Page::default()).is_err());
        assert!(list_dir_with(None, &p(&d, "missing"), Page::default()).is_err());
        assert_eq!(mode_string(0o754), "rwxr-xr--");
    }

    #[test]
    fn folders_are_made_renamed_and_deleted_inside_the_rules() {
        let (d, s) = tree("change");
        let s = Some(&s);
        assert_eq!(mkdir_with(s, &p(&d, "pub/new/deep")).unwrap()["path"], p(&d, "pub/new/deep"));
        assert!(mkdir_with(s, &p(&d, "data/x")).is_err(), "sealed");
        assert!(mkdir_with(s, &p(&d, "data/media/isos")).is_ok(), "the open folder inside");
        // Rename: never a system folder, never into or out of sealed data, never over a file.
        assert!(rename_with(s, "/etc", &p(&d, "etc")).unwrap_err().to_string().contains("refusing to rename /etc"));
        assert!(rename_with(s, &p(&d, "pub/a.txt"), &p(&d, "pub/Readme.txt")).unwrap_err().to_string().contains("already exists"));
        assert!(rename_with(s, &p(&d, "pub/a.txt"), &p(&d, "data/a.txt")).is_err());
        assert!(rename_with(s, &p(&d, "data/tapkvm.db"), &p(&d, "pub/db")).is_err());
        assert!(rename_with(s, &p(&d, "pub/a.txt"), &p(&d, "pub/b.txt")).is_ok());
        assert!(d.join("pub/b.txt").exists() && !d.join("pub/a.txt").exists());
        // Delete: a folder needs "recursive" unless it is empty; system folders never.
        assert!(delete_with(s, "/usr", true).unwrap_err().to_string().contains("refusing to delete /usr"));
        let e = delete_with(s, &p(&d, "pub/new"), false).unwrap_err().to_string();
        assert!(e.contains("tick 'recursive'"), "{e}");
        assert!(delete_with(s, &p(&d, "pub/new/deep"), false).is_ok(), "an empty folder");
        assert!(delete_with(s, &p(&d, "pub/new"), true).is_ok());
        assert!(delete_with(s, &p(&d, "pub/b.txt"), false).is_ok());
        assert!(delete_with(s, &p(&d, "data/tapkvm.db"), false).is_err());
        assert!(delete_with(s, &p(&d, "pub/missing"), false).is_err());
        assert!(d.join("data/tapkvm.db").exists());
    }

    /// A symlink is removed as a link: one pointing into sealed data may go,
    /// a link that sits inside the sealed folder may not.
    #[test]
    fn deleting_a_link_depends_on_where_the_link_is() {
        let (d, s) = tree("links");
        std::os::unix::fs::symlink(d.join("data/tapkvm.db"), d.join("pub/db-link")).unwrap();
        std::os::unix::fs::symlink(d.join("pub"), d.join("data/pub-link")).unwrap();
        std::os::unix::fs::symlink(d.join("pub"), d.join("data/media/pub-link")).unwrap();
        delete_with(Some(&s), &p(&d, "pub/db-link"), false).unwrap();
        assert!(!d.join("pub/db-link").exists() && d.join("data/tapkvm.db").exists(), "only the link went");
        assert!(delete_with(Some(&s), &p(&d, "data/pub-link"), false).is_err());
        delete_with(Some(&s), &p(&d, "data/media/pub-link"), false).unwrap();
        assert!(d.join("pub/Readme.txt").exists());
        // Without sealing (before the helper set it up) a link is just removed.
        delete_with(None, &p(&d, "data/pub-link"), false).unwrap();
    }

    async fn fetch(s: Option<&Sealed>, path: &str) -> (NetdResponse, Vec<u8>) {
        let mut out: Vec<u8> = vec![];
        download_with(s, path, &mut out).await.unwrap();
        let end = out.iter().position(|b| *b == b'\n').unwrap();
        (serde_json::from_slice(&out[..end]).unwrap(), out[end + 1..].to_vec())
    }

    #[tokio::test]
    async fn downloads_send_a_file_or_a_folder_as_a_tar_without_sealed_data() {
        let (d, s) = tree("down");
        let (h, body) = fetch(Some(&s), &p(&d, "pub/Readme.txt")).await;
        assert_eq!((h.ok, h.data["name"].as_str(), h.data["size"].as_u64()), (true, Some("Readme.txt"), Some(7)));
        assert_eq!(body, b"read me");
        // A folder: a .tar.gz of it, sealed data and backups left out.
        std::fs::write(d.join("pub/sub/tapkvm-backup-x-1.tapkvmbak"), b"backup").unwrap();
        std::fs::write(d.join("pub/sub/keep.txt"), b"k").unwrap();
        let (h, body) = fetch(Some(&s), &p(&d, "")).await;
        assert!(h.ok && h.data["size"].is_null());
        let name = d.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(h.data["name"], format!("{name}.tar.gz"));
        let tgz = d.join("../down.tar.gz");
        std::fs::write(&tgz, &body).unwrap();
        let list = std::process::Command::new("tar").args(["-tzf", &tgz.to_string_lossy()]).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout).into_owned();
        assert!(list.contains("pub/sub/keep.txt"), "{list}");
        assert!(!list.contains("tapkvm.db") && !list.contains("tapkvmbak"), "{list}");
        let _ = std::fs::remove_file(&tgz);
        // Refusals are a header with the reason, and nothing else.
        for bad in ["relative", &p(&d, "data/tapkvm.db"), &p(&d, "pub/missing")] {
            let (h, body) = fetch(Some(&s), bad).await;
            assert!(!h.ok && body.is_empty(), "{bad}");
        }
        // A file that can't be opened (a folder can't be read as a file: a FIFO with no writer would block).
        if unsafe { libc::geteuid() } != 0 {
            std::fs::write(d.join("pub/secret"), b"x").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(d.join("pub/secret"), std::fs::Permissions::from_mode(0o000)).unwrap();
            let (h, _) = fetch(None, &p(&d, "pub/secret")).await;
            assert!(!h.ok);
        }
        // A program that isn't there: an error header instead of a stream.
        let mut out: Vec<u8> = vec![];
        stream_cmd(&mut out, json!({}), "/nonexistent/tapkvm-tar", &[]).await.unwrap();
        let h: NetdResponse = serde_json::from_slice(&out[..out.len() - 1]).unwrap();
        assert!(h.error.unwrap().starts_with("/nonexistent/tapkvm-tar: "));
    }

    #[tokio::test]
    async fn uploads_are_atomic_and_refused_where_they_must_not_land() {
        let (d, s) = tree("up");
        let s = Some(&s);
        let mut body: &[u8] = b"new file";
        let r = upload_with(s, &mut body, &p(&d, "pub/new.txt"), 8, false).await.unwrap();
        assert_eq!((r["size"].as_u64(), std::fs::read(d.join("pub/new.txt")).unwrap()), (Some(8), b"new file".to_vec()));
        // Each refusal reads the upload to the end, so the sender isn't stuck.
        for (path, overwrite, want) in [
            ("relative", false, "absolute"),
            (&*p(&d, "data/x"), false, "cannot be opened"),
            (&*p(&d, "pub/new.txt"), false, "already exists"),
            (&*p(&d, "pub/sub"), true, "is a directory"),
        ] {
            let mut body: &[u8] = b"12345";
            let e = upload_with(s, &mut body, path, 5, overwrite).await.unwrap_err().to_string();
            assert!(e.contains(want), "{path}: {e}");
            assert!(body.is_empty(), "{path}: drained");
        }
        let mut body: &[u8] = b"replaced";
        upload_with(s, &mut body, &p(&d, "pub/new.txt"), 8, true).await.unwrap();
        assert_eq!(std::fs::read(d.join("pub/new.txt")).unwrap(), b"replaced");
        // Cut short: nothing is left, not even the temporary file.
        let mut body: &[u8] = b"abc";
        let e = upload_with(s, &mut body, &p(&d, "pub/short.txt"), 10, false).await.unwrap_err().to_string();
        assert!(e.contains("upload incomplete (3 of 10 bytes)"), "{e}");
        let left: Vec<_> = std::fs::read_dir(d.join("pub")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(!left.iter().any(|n| n.to_string_lossy().starts_with(".tapkvm-upload-") || n == "short.txt"), "{left:?}");
        assert!(receive(&mut &b""[..], 0, Path::new("/")).await.unwrap_err().to_string().contains("bad destination"));
    }

    /// A page of a big folder: folders first, the same order on each page, and the total.
    #[test]
    fn a_big_folder_comes_in_pages() {
        let d = std::env::temp_dir().join(format!("tapkvm-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("zz-folder")).unwrap();
        (0..250).for_each(|i| std::fs::write(d.join(format!("f{i:03}")), "x").unwrap());
        let list = |offset, limit| list_dir_with(None, d.to_str().unwrap(), Page { offset, limit }).unwrap();
        let names = |v: &serde_json::Value| {
            v["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        let first = list(0, Some(100));
        assert_eq!((names(&first).len(), &names(&first)[0][..], &names(&first)[1][..]), (100, "zz-folder", "f000"));
        assert_eq!((&first["total"], &first["offset"]), (&json!(251), &json!(0)));
        let last = list(200, Some(100));
        assert_eq!((names(&last).len(), &names(&last)[0][..]), (51, "f199"));
        assert_eq!(list(900, Some(100))["offset"], 200, "after the end: the last page");
        assert_eq!(names(&list(0, None)).len(), 200, "without a limit the answer is not endless");
        std::fs::remove_dir_all(d).unwrap();
    }
}
