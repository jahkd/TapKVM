//! Puts the memory layout of the chip where the linker looks for it, and tells
//! the code which chip it is (`chip = "rp2040"` or `"rp2350"`).
fn main() {
    println!("cargo::rustc-check-cfg=cfg(chip, values(\"rp2040\", \"rp2350\"))");
    println!("cargo::rerun-if-changed=build.rs");
    let chip = match std::env::var("TARGET").unwrap().as_str() {
        "thumbv6m-none-eabi" => "rp2040",
        "thumbv8m.main-none-eabihf" => "rp2350",
        _ => return, // the tests on a PC: the shared part only
    };
    let layout = format!("memory-{chip}.x");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::copy(&layout, out.join("memory.x")).unwrap();
    println!("cargo::rustc-cfg=chip=\"{chip}\"");
    println!("cargo::rustc-link-search={}", out.display());
    println!("cargo::rerun-if-changed={layout}");
}
