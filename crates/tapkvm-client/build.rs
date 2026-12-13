// Tells the client which exact target it was built for. `std::env::consts::ARCH`
// says "arm" for both ARMv6 and ARMv7, but an ARMv7 binary crashes on an ARMv6
// Pi Zero, so self-update needs the precise target (external audit PORT-2).
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TAPKVM_BUILD_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
    windows_icon("tapkvm.ico");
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
