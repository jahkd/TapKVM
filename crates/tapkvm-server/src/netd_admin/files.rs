//! The file manager: list, read, write, upload, delete, with path rules.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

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
