//! Project tooling, in Rust like the rest of TapKVM. Run from anywhere in the repo:
//!
//! ```text
//! cargo xtask sbom [-o FILE] [--metadata FILE] [--lock FILE]   # CycloneDX 1.5 SBOM
//! cargo xtask sbom --check FILE                                # validate an SBOM
//! cargo xtask notices [--check]                             # THIRD_PARTY_NOTICES.md
//! cargo xtask upgrade-deps                                     # bump deps to latest stable
//! cargo xtask zip OUT.zip DIR                                  # reproducible .zip (Windows package)
//! cargo xtask release-key [--key PATH] [--pub-dir DIR]        # update signing key (D89)
//! cargo xtask bundle --target TRIPLE --binary P --version V -o F [--key P]  # signed update package
//! cargo xtask release-tree DIR                               # installer tree for .deb/.rpm
//! cargo xtask sign FILE [--key P] / verify-sig FILE [--keys DIR]  # detached signature
//! cargo xtask firmware sign|same pico|pico2 ELF X.Y.Z …           # signed image of that firmware (D248)
//! cargo xtask uf2 make pico|pico2 STARTER.elf OUT.uf2 / uf2 check FILE…  # keyboard-bridge firmware (D202)
//! ```
//!
//! (`cargo xtask` is an alias in `.cargo/config.toml`.) See docs/BUILD.md.

mod bundle;
mod firmware;
mod icons;
mod notices;
mod sbom;
mod uf2;
mod upgrade;
mod zip;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  cargo xtask sbom [-o FILE] [--metadata FILE] [--lock FILE]
  cargo xtask sbom --check FILE
  cargo xtask notices [--check]
  cargo xtask notices --firmware FILE           # licence texts of the keyboard-bridge firmware
  cargo xtask upgrade-deps
  cargo xtask zip OUT.zip DIR
  cargo xtask release-key [--key PATH] [--pub-dir DIR]
  cargo xtask bundle --target TRIPLE --binary PATH --version X.Y.Z -o FILE [--key PATH] [--keys DIR]
  cargo xtask release-tree DIR
  cargo xtask sign FILE [--key PATH]
  cargo xtask verify-sig FILE [--keys DIR]
  cargo xtask pkg-info FILE.tapkvmpkg [--keys DIR] [--extract DIR]   # signed manifest: version, target, files (--extract unpacks them)
  cargo xtask firmware sign pico|pico2 ELF X.Y.Z OUT.bin [--key PATH]   # signed firmware image
  cargo xtask firmware same pico|pico2 ELF X.Y.Z   # is firmware/signed/ made from this program?
  cargo xtask uf2 make pico|pico2 STARTER.elf OUT.uf2   # starter and signed firmware, for the USB drive of the board
  cargo xtask uf2 check FILE-pico.uf2|FILE-pico2.uf2 ...
  cargo xtask icons";

/// Repository root (the directory above this crate).
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the repo").to_path_buf()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("bundle") => bundle::bundle_cli(&args[1..]),
        Some("icons") => icons::cli(&args[1..]),
        Some("release-key") => bundle::key_cli(&args[1..]),
        Some("release-tree") => bundle::tree_cli(&args[1..]),
        Some("sign") => bundle::sign_cli(&args[1..]),
        Some("verify-sig") => bundle::verify_sig_cli(&args[1..]),
        Some("notices") => notices::cli(&args[1..]),
        Some("pkg-info") => bundle::pkg_info_cli(&args[1..]),
        Some("sbom") => sbom::cli(&args[1..]),
        Some("firmware") => firmware::cli(&args[1..]),
        Some("uf2") => uf2::cli(&args[1..]),
        Some("upgrade-deps") => upgrade::cli(&args[1..]),
        Some("zip") => zip::cli(&args[1..]),
        Some("-h" | "--help" | "help") | None => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command {other}\n{USAGE}")),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}
