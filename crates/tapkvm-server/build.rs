// The exact target this server was built for, written into each backup's
// manifest (D107) so a restore can say where a backup came from.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_BUILD_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
    windows_icon("tapkvm-server.ico");
    built_in_repo();
}

/// D138: the GitHub repository this build updates from by default, as
/// `TAPKVM_REPO` for the code: the `TAPKVM_REPO` environment variable (CI sets
/// it to its own repository), else `PROJECT_REPO` in packaging/project.env;
/// empty = none. Checked like the setting (owner/name), so a typo stops the
/// build instead of shipping a device that asks the wrong place.
fn built_in_repo() {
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
}

/// D133: the program's icon inside the Windows .exe (Explorer, task bar,
/// Start menu). The release builds link with zig (cargo zigbuild), which
/// compiles a resource script given on the link line; without zig the .exe
/// simply has no icon, so a plain local build never fails over it.
fn windows_icon(name: &str) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || std::env::var_os("TAPKVM_NO_EXE_ICON").is_some() {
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
