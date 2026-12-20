//! Bump every crates.io dependency in the workspace to its latest stable version.
//!
//! Run inside the pinned dev container so `cargo info` honours the pinned
//! toolchain / `rust-version` (docs/BUILD.md § Dependency updates):
//!
//! ```text
//! scripts/dev.sh cargo xtask upgrade-deps
//! scripts/dev.sh cargo update
//! scripts/dev.sh cargo test --workspace
//! ```
//!
//! Only the version requirement is changed (line by line, so comments and
//! formatting stay); features and other keys are kept. Path dependencies (our
//! own crates) are skipped. Pre-releases are never chosen.

use std::collections::HashMap;
use std::path::PathBuf;

/// The manifests to update: every crate under `crates/` plus `xtask/`.
fn manifests() -> Vec<PathBuf> {
    let root = crate::root();
    let mut v: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .collect();
    v.push(root.join("xtask/Cargo.toml"));
    v.sort();
    v
}

/// Is this `[section]` header one that lists dependencies?
pub fn is_dep_section(header: &str) -> bool {
    matches!(header, "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]") || header.starts_with("[target.")
}

/// `name = "1.2"` or `name = { version = "1.2", … }` → (name, current requirement).
/// `None` for path dependencies and anything else.
pub fn parse_dep(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let rest = rest.trim();
    if rest.contains("path =") || rest.contains("path=") || rest.contains("workspace = true") {
        return None;
    }
    fn quoted(s: &str) -> Option<&str> {
        s.strip_prefix('"')?.split('"').next()
    }
    if rest.starts_with('"') {
        return Some((name, quoted(rest)?));
    }
    let after = rest.split_once("version")?.1.trim_start().strip_prefix('=')?.trim_start();
    Some((name, quoted(after)?))
}

/// The line with its version requirement replaced by `new`.
pub fn set_version(line: &str, old: &str, new: &str) -> String {
    let from = format!("\"{old}\"");
    match line.find(&from) {
        Some(i) => format!("{}\"{new}\"{}", &line[..i], &line[i + from.len()..]),
        None => line.to_string(),
    }
}

/// Newest stable version from `cargo info` output; pre-releases are refused,
/// build metadata (`1.2.3+spec-1.1.0`) is dropped.
pub fn version_from_info(out: &str) -> Option<String> {
    let v = out.lines().find_map(|l| l.strip_prefix("version:"))?.split_whitespace().next()?;
    let v = v.split('+').next()?;
    (v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains('-')).then(|| v.to_string())
}

fn toolchain() -> Option<String> {
    let t = std::fs::read_to_string(crate::root().join("rust-toolchain.toml")).ok()?;
    let t: toml::Table = t.parse().ok()?;
    t.get("toolchain")?.get("channel")?.as_str().map(String::from)
}

/// Runs outside the workspace so the answer isn't the version already locked.
fn latest(name: &str, tc: &Option<String>, cache: &mut HashMap<String, Option<String>>) -> Option<String> {
    if let Some(v) = cache.get(name) {
        return v.clone();
    }
    let mut cmd = std::process::Command::new("cargo");
    if let Some(tc) = tc {
        cmd.arg(format!("+{tc}"));
    }
    let out = cmd.args(["info", "-q", name]).current_dir(std::env::temp_dir()).env_remove("CARGO").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v = version_from_info(&text);
    if v.is_none() && text.lines().any(|l| l.starts_with("version:")) {
        eprintln!("  = {name}: the newest version is a pre-release. The current stable line stays");
    }
    cache.insert(name.into(), v.clone());
    v
}

pub fn cli(args: &[String]) -> Result<(), String> {
    if let Some(a) = args.first() {
        return Err(format!("upgrade-deps takes no options (got {a})"));
    }
    let tc = toolchain();
    let mut cache = HashMap::new();
    let mut changed = 0;
    for mf in manifests() {
        let text = std::fs::read_to_string(&mf).map_err(|e| format!("{}: {e}", mf.display()))?;
        let mut in_deps = false;
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let s = line.trim();
            if s.starts_with('[') {
                in_deps = is_dep_section(s);
            } else if in_deps && let Some((name, old)) = parse_dep(s) {
                match latest(name, &tc, &mut cache) {
                    None => eprintln!("  ? {name}: could not determine latest version"),
                    Some(v) if v != old => {
                        println!(
                            "  {}: {name} {old} -> {v}",
                            mf.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy()
                        );
                        out.push_str(&set_version(line, old, &v));
                        changed += 1;
                        continue;
                    }
                    Some(_) => {}
                }
            }
            out.push_str(line);
        }
        std::fs::write(&mf, out).map_err(|e| format!("{}: {e}", mf.display()))?;
    }
    println!("{changed} dependency requirement(s) updated");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dependency_lines() {
        assert_eq!(parse_dep(r#"serde_json = "1.0.157""#), Some(("serde_json", "1.0.157")));
        assert_eq!(parse_dep(r#"tokio = { version = "1.48", features = ["full"] }"#), Some(("tokio", "1.48")));
        assert_eq!(parse_dep(r#"tapkvm-proto = { path = "../tapkvm-proto" }"#), None);
        assert_eq!(parse_dep(r#"tapkvm-proto = { path = "../tapkvm-proto", version = "0.1" }"#), None);
        assert_eq!(parse_dep("# a comment"), None);
        assert_eq!(parse_dep(r#"foo.workspace = true"#), None);
        assert!(is_dep_section("[dev-dependencies]") && is_dep_section("[target.'cfg(unix)'.dependencies]"));
        assert!(!is_dep_section("[package]") && !is_dep_section("[features]"));
    }

    #[test]
    fn replaces_only_the_version() {
        let l = "tokio = { version = \"1.48\", features = [\"full\"] } # async\n";
        assert_eq!(set_version(l, "1.48", "1.50.1"), "tokio = { version = \"1.50.1\", features = [\"full\"] } # async\n");
        assert_eq!(set_version("a = \"1\"\n", "1", "2.0"), "a = \"2.0\"\n");
    }

    #[test]
    fn reads_cargo_info() {
        assert_eq!(version_from_info("serde\nversion: 1.0.230\nlicense: MIT\n").as_deref(), Some("1.0.230"));
        assert_eq!(version_from_info("version: 1.2.3+spec-1.1.0").as_deref(), Some("1.2.3"));
        assert_eq!(version_from_info("version: 0.24.0-dev.3"), None);
        assert_eq!(version_from_info("nothing here"), None);
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    /// Every dependency line in our real manifests is understood: either a
    /// crates.io requirement we can bump, or one of our own path crates.
    #[test]
    fn every_real_dependency_line_is_understood() {
        let mut found = 0;
        for mf in manifests() {
            let mut in_deps = false;
            for line in std::fs::read_to_string(&mf).unwrap().lines() {
                let s = line.trim();
                if s.starts_with('[') {
                    in_deps = is_dep_section(s);
                } else if in_deps && !s.is_empty() && !s.starts_with('#') {
                    match parse_dep(s) {
                        Some((_, v)) => {
                            assert!(v.starts_with(|c: char| c.is_ascii_digit()), "{}: {s}", mf.display());
                            found += 1;
                        }
                        None => assert!(s.contains("path ="), "{}: not understood: {s}", mf.display()),
                    }
                }
            }
        }
        assert!(found > 30, "found only {found} dependencies");
    }
}
