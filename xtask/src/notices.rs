//! `cargo xtask notices [--check]`: write `THIRD_PARTY_NOTICES.md`, the list
//! of everything TapKVM ships that others wrote, with its licence.
//!
//! * Rust crates: every package in `cargo metadata` (all platforms and
//!   features, so it is a superset of any one binary), grouped by licence,
//!   with version and source. The workspace's own crates are left out; the
//!   two patched IronRDP crates in `third_party/` are marked.
//! * Not crates: xterm.js, the Inter font, Tailwind CSS (its generated
//!   stylesheet is embedded in the admin page) and the Android app's Kotlin
//!   libraries, listed by hand in [`OTHER`].
//!
//! `--check` fails if the committed file differs from what would be written
//! (run by `scripts/check.sh`), so a dependency change can't leave it stale.
//! The exact per-crate checksums are in the CycloneDX SBOM (`cargo xtask sbom`).

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const FILE: &str = "THIRD_PARTY_NOTICES.md";

/// Components that aren't Rust crates: (name, version, licence, where, what for).
const OTHER: &[(&str, &str, &str, &str, &str)] = &[
    ("xterm.js (`@xterm/xterm`)", "6.0.0", "MIT", "`crates/tapkvm-server/web/lib/xterm/` (with its LICENSE)", "the web terminal (D66)"),
    ("xterm.js fit add-on (`@xterm/addon-fit`)", "0.11.0", "MIT", "`crates/tapkvm-server/web/lib/xterm/`", "the web terminal (D66)"),
    (
        "Inter typeface",
        "4.x (variable)",
        "OFL-1.1",
        "`crates/tapkvm-server/web/fonts/` (with Inter-LICENSE.txt)",
        "the admin page's font (D96)",
    ),
    (
        "Tailwind CSS",
        "v4.3.5",
        "MIT",
        "generated `crates/tapkvm-server/web/app.css` (the CLI is a build tool, not shipped)",
        "the admin page's styles",
    ),
    (
        "Jetpack Compose, Material 3 and its icons, AndroidX Activity, Lifecycle and Core (Google)",
        "Compose BOM 2026.12.00 (android/gradle/libs.versions.toml)",
        "Apache-2.0",
        "the Android app's APK",
        "the Android app's screens (D166)",
    ),
    (
        "Kotlin standard library and kotlinx.coroutines (JetBrains)",
        "Kotlin 2.5.0",
        "Apache-2.0",
        "the Android app's APK",
        "the Android app's code (D166)",
    ),
];

/// One crate's line.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    name: String,
    version: String,
    origin: String,
}

/// The file's text from `cargo metadata` output.
pub fn render(meta: &Value) -> String {
    let members: BTreeSet<&str> = meta["workspace_members"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut by_licence: BTreeMap<String, BTreeSet<Row>> = BTreeMap::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        let id = p["id"].as_str().unwrap_or_default();
        if members.contains(id) {
            continue;
        }
        let name = p["name"].as_str().unwrap_or_default().to_string();
        let source = p["source"].as_str().unwrap_or_default();
        let origin = if source.starts_with("registry+") {
            "crates.io".to_string()
        } else if source.starts_with("git+") {
            source.split('#').next().unwrap_or(source).trim_start_matches("git+").to_string()
        } else {
            "patched copy in `third_party/` (see its README)".to_string()
        };
        let licence = p["license"]
            .as_str()
            .map(|l| l.replace('/', " OR ").split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_else(|| "see the crate's licence file".into());
        by_licence.entry(licence).or_default().insert(Row { name, version: p["version"].as_str().unwrap_or_default().to_string(), origin });
    }
    let total: usize = by_licence.values().map(BTreeSet::len).sum();
    let mut out = String::new();
    out += "# Third-party notices\n\n";
    out += "TapKVM is MIT-licensed (see `LICENSE`). TapKVM uses and ships the work of\n";
    out += "others. This file lists that work with its licences. `cargo xtask notices`\n";
    out += "makes this file from `Cargo.lock`. Do not edit it by hand. The CycloneDX SBOM\n";
    out += "(`sbom.cdx.json` in each release) also has the exact version and checksum of\n";
    out += "each crate.\n\n";
    out += "The full licence text of each crate is in its source package (`cargo vendor` or\n";
    out += "crates.io). If a crate gives a choice of licences, TapKVM uses it under MIT.\n\n";
    out += "## Not Rust crates\n\n| Component | Version | Licence | In TapKVM | Used for |\n|---|---|---|---|---|\n";
    for (n, v, l, w, f) in OTHER {
        out += &format!("| {n} | {v} | {l} | {w} | {f} |\n");
    }
    out += &format!("\n## Rust crates ({total})\n");
    for (licence, rows) in &by_licence {
        out += &format!("\n### {licence} ({})\n\n| Crate | Version | From |\n|---|---|---|\n", rows.len());
        for r in rows {
            out += &format!("| `{}` | {} | {} |\n", r.name, r.version, r.origin);
        }
    }
    out
}

pub fn cli(args: &[String]) -> Result<(), String> {
    let check = args.iter().any(|a| a == "--check");
    let root = crate::root();
    let meta = crate::sbom::cargo_metadata(&root)?;
    let text = render(&meta);
    let path = root.join(FILE);
    if check {
        let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
        if on_disk != text {
            return Err(format!("{FILE} is out of date: run cargo xtask notices"));
        }
        eprintln!("notices: {FILE} is up to date");
        return Ok(());
    }
    std::fs::write(&path, &text).map_err(|e| format!("{FILE}: {e}"))?;
    eprintln!("notices: wrote {FILE}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crates_are_grouped_by_licence_and_our_own_left_out() {
        let meta = json!({
            "workspace_members": ["path+file:///w/crates/tapkvm-server#0.9.0"],
            "packages": [
                { "id": "path+file:///w/crates/tapkvm-server#0.9.0", "name": "tapkvm-server", "version": "0.9.0", "source": null, "license": "MIT" },
                { "id": "a", "name": "serde", "version": "1.0.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "MIT OR Apache-2.0" },
                { "id": "b", "name": "ring", "version": "0.17.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "Apache-2.0 AND ISC" },
                { "id": "c", "name": "ironrdp-server", "version": "0.13.0", "source": null, "license": "MIT/Apache-2.0" },
            ],
        });
        let t = render(&meta);
        assert!(!t.contains("`tapkvm-server`"), "our own crates aren't third-party");
        assert!(t.contains("## Rust crates (3)"));
        assert!(t.contains("### MIT OR Apache-2.0 (2)"), "old slash syntax normalised: {t}");
        assert!(t.contains("| `ironrdp-server` | 0.13.0 | patched copy in `third_party/`"));
        assert!(t.contains("| `ring` | 0.17.0 | crates.io |"));
        assert!(t.contains("| xterm.js (`@xterm/xterm`) | 6.0.0 | MIT |"));
        assert_eq!(t, render(&meta), "deterministic");
    }
}
