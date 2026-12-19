// Tells the client which exact target it was built for. `std::env::consts::ARCH`
// says "arm" for both ARMv6 and ARMv7, but an ARMv7 binary crashes on an ARMv6
// Pi Zero, so self-update needs the precise target (external audit PORT-2).
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_BUILD_TARGET={target}");
    // D153: the build linked for glibc 2.17 (scripts/build-all.sh) says so, so
    // its updates are compat builds too (update::with_compat).
    println!("cargo:rerun-if-env-changed=TAPKVM_CLIENT_COMPAT");
    let compat = std::env::var("TAPKVM_CLIENT_COMPAT").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_CLIENT_COMPAT={}", if compat == "1" { "1" } else { "" });
    println!("cargo:rerun-if-changed=build.rs");
    windows_icon("tapkvm.ico");
    release_source();
}

/// 1.0.15: the GitHub repository the viewer may update from (as the box's,
/// D138: `TAPKVM_REPO`, else `PROJECT_REPO` in packaging/project.env) and the
/// release keys that sign its `SHA256SUMS` (deploy/update-keys/*.pub), built
/// in: a download from GitHub is used only when one of these keys signed it.
fn release_source() {
    println!("cargo:rerun-if-env-changed=TAPKVM_REPO");
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let file = dir.join("../../packaging/project.env");
    println!("cargo:rerun-if-changed={}", file.display());
    let repo = match std::env::var("TAPKVM_REPO") {
        Ok(r) => r,
        Err(_) => std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.trim().strip_prefix("PROJECT_REPO=").map(|v| v.trim().trim_matches('"').to_string()))
            .unwrap_or_default(),
    };
    let repo = repo.trim();
    let part = |p: &str| {
        !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let ok = repo.is_empty() || matches!(repo.split_once('/'), Some((o, n)) if part(o) && part(n));
    assert!(ok, "TAPKVM_REPO / PROJECT_REPO must be owner/name of a GitHub repository, got {repo:?}");
    println!("cargo:rustc-env=TAPKVM_REPO={repo}");
    let keys_dir = dir.join("../../deploy/update-keys");
    println!("cargo:rerun-if-changed={}", keys_dir.display());
    let mut keys: Vec<String> = std::fs::read_dir(&keys_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "pub"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .map(|k| k.trim().to_string())
        .filter(|k| k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    keys.sort();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("release_keys.rs");
    let list = keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    std::fs::write(
        out,
        format!("/// Release keys (hex) built in from deploy/update-keys.\npub const RELEASE_KEYS: &[&str] = &[{list}];\n"),
    )
    .unwrap();
}

/// D133: the program's icon inside the Windows .exe (Explorer, task bar,
/// Start menu). With Microsoft's toolchain (the release's Windows builds, D160)
/// the Windows SDK's rc.exe compiles it and the linker takes the .res; builds
/// linked by zig (cargo zigbuild) give zig the resource script. Without either
/// the .exe has no icon, so a plain local build never fails over it; CI checks
/// the release's .exe has it (scripts/lib/pe-icon.py).
fn windows_icon(name: &str) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || std::env::var_os("TAPKVM_NO_EXE_ICON").is_some() {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        msvc_icon(name);
        return;
    }
    let zig = std::process::Command::new("zig").arg("version").output().is_ok_and(|o| o.status.success());
    if !zig {
        println!("cargo:warning=zig not found: the Windows .exe is built without its icon");
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico = dir.join("../../packaging/icons").join(name);
    println!("cargo:rerun-if-changed={}", ico.display());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    // The icon sits next to the script and is named relatively: zig 0.17's
    // resource compiler fails on an absolute icon path in a script given by
    // an absolute path.
    std::fs::copy(&ico, out.join("app.ico")).expect("copy the icon");
    let rc = out.join("icon.rc");
    std::fs::write(&rc, "1 ICON \"app.ico\"\n").expect("icon.rc");
    println!("cargo:rustc-link-arg-bins={}", rc.display());
}

/// The icon for Microsoft's linker: icon.rc compiled to icon.res by rc.exe.
fn msvc_icon(name: &str) {
    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=rc.exe (Windows SDK) not found: the Windows .exe is built without its icon");
        return;
    };
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico = dir.join("../../packaging/icons").join(name);
    println!("cargo:rerun-if-changed={}", ico.display());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    std::fs::copy(&ico, out.join("app.ico")).expect("copy the icon");
    std::fs::write(out.join("icon.rc"), "1 ICON \"app.ico\"\n").expect("icon.rc");
    let res = out.join("icon.res");
    let ok = std::process::Command::new(&rc_exe)
        .current_dir(&out)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("icon.rc")
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "{} could not compile the icon", rc_exe.display());
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// rc.exe: on the PATH (a Developer prompt), else the newest Windows 10/11 SDK's
/// for this computer's processor.
fn find_rc() -> Option<std::path::PathBuf> {
    if std::process::Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some("rc.exe".into());
    }
    let host = if std::env::var("HOST").unwrap_or_default().starts_with("aarch64") { "arm64" } else { "x64" };
    let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<_> = std::fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("10.")))
        .collect();
    // Version folders (10.0.22621.0): compare their numbers, newest first.
    let key = |p: &std::path::PathBuf| -> Vec<u32> {
        p.file_name().and_then(|n| n.to_str()).unwrap_or("").split('.').map(|x| x.parse().unwrap_or(0)).collect()
    };
    versions.sort_by_key(|p| std::cmp::Reverse(key(p)));
    versions.into_iter().map(|v| v.join(host).join("rc.exe")).find(|p| p.is_file())
}
