//! Temporary files and folders for tests.
//!
//! `cargo test` has no "after all tests" hook, and a failing test never reaches
//! its own clean-up, so folders made with `temp_dir()` piled up by the
//! thousand. Instead every test path lives under one folder per test process,
//! `<temp>/tapkvm-tests/<pid>/`, and the first call in a process removes the
//! folders of test processes that have ended. At most the last run's files
//! stay behind.

use std::path::{Path, PathBuf};
use std::sync::Once;

fn root() -> PathBuf {
    std::env::temp_dir().join("tapkvm-tests")
}

/// Is that process still running? Without `/proc`, assume yes (keep its files).
fn alive(pid: u32) -> bool {
    let proc = Path::new("/proc");
    !proc.is_dir() || proc.join(pid.to_string()).exists()
}

fn sweep() {
    let Ok(entries) = std::fs::read_dir(root()) else { return };
    for e in entries.flatten() {
        let ended = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()).is_some_and(|pid| pid != std::process::id() && !alive(pid));
        if ended {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// A path for this test's files: `<temp>/tapkvm-tests/<pid>/<name>`. The parent
/// exists; the path itself is not created (a test may want a file there).
pub fn dir(name: &str) -> PathBuf {
    static SWEEP: Once = Once::new();
    SWEEP.call_once(sweep);
    let base = root().join(std::process::id().to_string());
    let _ = std::fs::create_dir_all(&base);
    base.join(name)
}

/// The path of `tool`, which a test runs for real. A tool TapKVM's installer
/// installs (distros/*/packages) or the test setup provides is required, never
/// skipped (D142): the test fails with what to install. scripts/test-distros.sh
/// runs the tests on images with the installer's packages.
pub fn need_tool(tool: &str) -> PathBuf {
    find_tool(tool).unwrap_or_else(|| {
        panic!(
            "this test runs `{tool}`, which is not installed: install it (the installer does: distros/*/packages; scripts/test-distros.sh)"
        )
    })
}

/// Where `tool` is, if anywhere: PATH, then the usual system directories.
pub fn find_tool(tool: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).chain(["/usr/sbin", "/sbin", "/usr/bin", "/bin"].map(PathBuf::from));
    dirs.map(|d| d.join(tool)).find(|p| p.is_file())
}

/// The one way to skip a test, and only for hardware that isn't there (a
/// capture chip, a TPM, a USB controller). Said on stderr and, when
/// TAPKVM_TEST_SKIPS names a file, written there: scripts/check.sh's full run
/// fails if anything was skipped (D142).
#[allow(dead_code)] // no test needs it today; kept for hardware-only tests
pub fn skip_hardware(test: &str, missing: &str) {
    eprintln!("note: {test} skipped: no {missing} here (hardware)");
    if let Some(f) = std::env::var_os("TAPKVM_TEST_SKIPS") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(f, "{test}: no {missing}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths_are_per_process_and_ended_runs_are_removed() {
        let stale = super::root().join("4294967294"); // no such process
        std::fs::create_dir_all(stale.join("x")).unwrap();
        // The sweep runs once per process; call it directly for the check.
        super::sweep();
        assert!(!stale.exists(), "an ended run's folder is removed");
        let p = super::dir("probe");
        assert!(p.parent().unwrap().ends_with(std::process::id().to_string()));
        assert!(p.parent().unwrap().is_dir());
    }
}
