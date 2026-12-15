//! The real binary, as built: a production build (no `dev-tools` feature,
//! D142) has no fault injection and no plain-HTTP switch, and refuses them.

use std::process::Command;

#[path = "common/program.rs"]
mod program;

const DEV_SWITCHES: [&str; 5] =
    ["--simulate-input-drop", "--simulate-stall", "--simulate-audio-toggle", "--simulate-uplink-kbps", "--dev-http-port"];

fn bin() -> Command {
    Command::new(program::program("tapkvm-server", env!("CARGO_BIN_EXE_tapkvm-server")))
}

#[cfg(not(feature = "dev-tools"))]
#[test]
fn a_production_build_refuses_the_dev_switches() {
    let help = String::from_utf8(bin().args(["serve", "--help"]).output().unwrap().stdout).unwrap();
    assert!(help.contains("--https-port"), "{help}");
    for s in DEV_SWITCHES {
        assert!(!help.contains(s), "{s} listed in a production --help");
        let out = bin().args(["serve", s, "8081"]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{s} must be refused before anything starts");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("unexpected argument"), "{s}: {err}");
    }
}

#[cfg(feature = "dev-tools")]
#[test]
fn a_dev_build_lists_the_dev_switches() {
    let help = String::from_utf8(bin().args(["serve", "--help"]).output().unwrap().stdout).unwrap();
    for s in DEV_SWITCHES {
        assert!(help.contains(s), "{s} missing from a dev build's --help");
    }
}
