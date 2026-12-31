//! Puts the memory layout of the chip where the linker looks for it, tells the code which chip
//! it is, and gives it the public keys of deploy/update-keys, which every device trusts.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(chip, values(\"rp2040\", \"rp2350\"))");
    println!("cargo::rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    let dir = "../../deploy/update-keys";
    println!("cargo::rerun-if-changed={dir}");
    let mut files: Vec<_> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "pub")).collect();
    files.sort();
    let keys: Vec<[u8; 32]> =
        files.iter().map(|p| key(&fs::read_to_string(p).unwrap()).unwrap_or_else(|| panic!("{}: not a key", p.display()))).collect();
    assert!(!keys.is_empty(), "{dir} has no public key");
    fs::write(out.join("keys.rs"), format!("pub const KEYS: [[u8; 32]; {}] = {keys:?};\n", keys.len())).unwrap();

    let chip = match env::var("TARGET").unwrap().as_str() {
        "thumbv6m-none-eabi" => "rp2040",
        "thumbv8m.main-none-eabihf" => "rp2350",
        _ => return, // the tests on a PC: the shared part only
    };
    let layout = format!("memory-{chip}.x");
    fs::copy(&layout, out.join("memory.x")).unwrap();
    println!("cargo::rustc-cfg=chip=\"{chip}\"");
    println!("cargo::rustc-link-search={}", out.display());
    println!("cargo::rerun-if-changed={layout}");
}

/// 64 hexadecimal digits.
fn key(text: &str) -> Option<[u8; 32]> {
    let t = text.trim().as_bytes();
    let bytes: Option<Vec<u8>> = t.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok()).collect();
    bytes?.try_into().ok()
}
