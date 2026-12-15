//! Where a program built for the tests is (included by the server's and the
//! viewer's command-line tests).

use std::path::PathBuf;

/// The program `name` built with these tests: in the profile folder above the
/// test binary (`<target>/debug/<name>`; the test binary is in
/// `debug/build/<crate>/<hash>/out/` or, with older cargo, `debug/deps/`),
/// wherever the tests were copied to. scripts/test-distros.sh and CI run them
/// away from where they were built, where the path cargo bakes in (`built`,
/// from `env!("CARGO_BIN_EXE_<name>")`) doesn't exist. That path is used only
/// when no folder above the tests has the program.
pub fn program(name: &str, built: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test binary's path");
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    exe.ancestors().skip(1).take(5).map(|d| d.join(&file)).find(|p| p.is_file()).unwrap_or_else(|| PathBuf::from(built))
}
