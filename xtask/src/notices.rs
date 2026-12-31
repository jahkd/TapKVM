//! `cargo xtask notices [--check]`: write `THIRD_PARTY_NOTICES.md`, the list
//! of everything TapKVM ships that others wrote, with its licence.
//!
//! * Rust crates: every package in `cargo metadata` (all platforms and
//!   features, so it is a superset of any one binary), grouped by licence,
//!   with version and source. The workspace's own crates are left out; the
//!   patched copies in the repository, if any, are marked. The crates of the
//!   keyboard-bridge firmware are in the same list.
//! * Not crates: xterm.js, the Inter font, Tailwind CSS (its generated
//!   stylesheet is embedded in the admin page) and the Android app's Kotlin
//!   libraries, listed by hand in [`OTHER`].
//!
//! `--firmware FILE` writes the full licence texts of what is linked into the
//! keyboard-bridge firmware. The release has that file next to the UF2 files,
//! which cannot hold the texts (D202).
//!
//! `--check` fails if the committed file differs from what would be written
//! (run by `scripts/check.sh`), so a dependency change can't leave it stale.
//! The exact per-crate checksums are in the CycloneDX SBOM (`cargo xtask sbom`).

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FILE: &str = "THIRD_PARTY_NOTICES.md";

/// The keyboard-bridge firmware (D202) and its starter (D248) are not in the workspace. Each has
/// its own lock file.
const FIRMWARE: [&str; 2] = ["firmware/tapkvm-hid-bridge", "firmware/tapkvm-hid-starter"];
/// The targets that it is built for: a Pico and a Pico 2.
const FIRMWARE_TARGETS: [&str; 2] = ["thumbv6m-none-eabi", "thumbv8m.main-none-eabihf"];

/// Components that aren't Rust crates: (name, version, licence, where, what for).
const OTHER: &[(&str, &str, &str, &str, &str)] = &[
    ("Vue (`vue`)", "3.5.48", "MIT", "the server program, built from `portal/` (licence text in `/licenses.txt`)", "the admin page (D225)"),
    (
        "Vue Router (`vue-router`)",
        "5.7.7",
        "MIT",
        "the server program, built from `portal/` (licence text in `/licenses.txt`)",
        "the addresses of the admin page (D225)",
    ),
    (
        "xterm.js (`@xterm/xterm`)",
        "6.0.0",
        "MIT",
        "the server program, built from `portal/` (licence text in `/licenses.txt`)",
        "the web terminal (D66)",
    ),
    (
        "xterm.js fit add-on (`@xterm/addon-fit`)",
        "0.11.0",
        "MIT",
        "the server program, built from `portal/` (licence text in `/licenses.txt`)",
        "the web terminal (D66)",
    ),
    (
        "Inter typeface",
        "4.x (variable)",
        "OFL-1.1",
        "the server program, built from `portal/` (licence text in `/licenses.txt`)",
        "the admin page's font (D96)",
    ),
    (
        "Tailwind CSS",
        "4.3.5",
        "MIT",
        "the server program, built from `portal/` (licence text in `/licenses.txt`)",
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

/// The file's text from the `cargo metadata` output of each lock file.
pub fn render(metas: &[Value]) -> String {
    let all = |key: &'static str| metas.iter().flat_map(move |m| m[key].as_array().into_iter().flatten());
    let members: BTreeSet<&str> = all("workspace_members").filter_map(Value::as_str).collect();
    let mut by_licence: BTreeMap<String, BTreeSet<Row>> = BTreeMap::new();
    for p in all("packages") {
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
            "patched copy in the repository".to_string()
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
    out += "The crates of the keyboard-bridge firmware are in this file, but not in the\n";
    out += "SBOM. Their exact versions and checksums are in\n";
    out += "`firmware/tapkvm-hid-bridge/Cargo.lock` and `firmware/tapkvm-hid-starter/Cargo.lock`.\n\n";
    out += "Most crates have the full licence text in their source package (`cargo vendor` or\n";
    out += "crates.io). Some only name their licence. If a crate gives a choice of licences,\n";
    out += "TapKVM uses it under MIT. The licence texts of the firmware are in the server\n";
    out += "release, in `tapkvm-hid-bridge-<version>-licenses.txt`.\n\n";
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

/// The MIT licence without its copyright line, for crates that only name it.
const MIT: &str = "\
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.";

/// The BSD 3-clause licence without its copyright lines.
const BSD3: &str = "\
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS \"AS IS\"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.";

/// The copyright lines in the sources of the BSD crates that have no licence file.
const BSD_HOLDERS: &[(&str, &str)] = &[
    ("rp2040-boot2", "Copyright (c) 2019-2022 Raspberry Pi (Trading) Ltd."),
    ("rp2040-pac", "Copyright (c) 2020 Raspberry Pi (Trading) Ltd."),
    ("rp235x-pac", "Copyright (c) 2024 Raspberry Pi Ltd."),
];

/// The packages that are linked into the program of `meta`'s root: its normal dependencies,
/// but no procedural macros and nothing that only those use.
fn linked(meta: &Value) -> Vec<&Value> {
    let list = |v: &'static str| meta[v].as_array().into_iter().flatten();
    let pkgs: BTreeMap<&str, &Value> = list("packages").filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let nodes: BTreeMap<&str, &Value> =
        meta["resolve"]["nodes"].as_array().into_iter().flatten().filter_map(|n| Some((n["id"].as_str()?, n))).collect();
    let mut todo: Vec<&str> = list("workspace_members").filter_map(Value::as_str).collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        let is_macro = pkgs.get(id).is_some_and(|p| p["targets"].as_array().into_iter().flatten().any(|t| t["kind"][0] == "proc-macro"));
        if is_macro || !seen.insert(id) {
            continue;
        }
        for d in nodes.get(id).and_then(|n| n["deps"].as_array()).into_iter().flatten() {
            if d["dep_kinds"].as_array().into_iter().flatten().any(|k| k["kind"].is_null()) {
                todo.extend(d["pkg"].as_str());
            }
        }
    }
    seen.into_iter().filter_map(|id| pkgs.get(id).copied()).collect()
}

/// The licence files in the folder of a crate. If one is the MIT text, the other choices are left out.
fn licence_files(dir: &Path) -> Result<Vec<String>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = read.flatten().filter(|e| e.path().is_file()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.retain(|n| ["LICEN", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"].iter().any(|p| n.to_uppercase().starts_with(p)));
    names.sort();
    if names.iter().any(|n| n.to_uppercase().contains("MIT")) {
        names.retain(|n| !["APACHE", "UNLICENSE", "COPYING", "BSD"].iter().any(|p| n.to_uppercase().contains(p)));
    }
    names.iter().map(|n| std::fs::read_to_string(dir.join(n)).map_err(|e| format!("{n}: {e}"))).collect()
}

/// The licence text of one crate: its own files, or the text that its manifest names.
fn licence_text(p: &Value) -> Result<String, String> {
    let name = p["name"].as_str().unwrap_or_default();
    let dir = Path::new(p["manifest_path"].as_str().unwrap_or_default()).parent().unwrap_or(Path::new("")).to_path_buf();
    let files = licence_files(&dir)?;
    if !files.is_empty() {
        let clean = |t: &String| t.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_matches('\n').to_string();
        return Ok(files.iter().map(clean).collect::<Vec<_>>().join("\n\n"));
    }
    let licence = p["license"].as_str().unwrap_or_default();
    if licence.replace('/', " ").split_whitespace().any(|l| l == "MIT") && !licence.contains("AND") {
        // Names only: no e-mail addresses.
        let who: Vec<&str> = p["authors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|a| a.split('<').next().unwrap_or(a).trim())
            .collect();
        let who = if who.is_empty() { format!("the authors of {name}") } else { who.join(", ") };
        return Ok(format!("Copyright (c) {who}\n\n{MIT}"));
    }
    match BSD_HOLDERS.iter().find(|(n, _)| *n == name) {
        Some((_, c)) if licence == "BSD-3-Clause" => Ok(format!("{c}\n\n{BSD3}")),
        _ => Err(format!("{name} has no licence file, and xtask/src/notices.rs has no text for it ({licence})")),
    }
}

/// The licence texts of the firmware, from its `cargo metadata` output for each target. Crates with the same text share it.
pub fn firmware_licences(metas: &[Value], ours: &str) -> Result<String, String> {
    let mut by_text: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in metas.iter().flat_map(linked) {
        if !p["source"].is_null() {
            let id = format!("{} {}", p["name"].as_str().unwrap_or_default(), p["version"].as_str().unwrap_or_default());
            by_text.entry(licence_text(p)?).or_default().insert(id);
        }
    }
    by_text
        .entry(format!("Copyright (c) The Rust Project Contributors\n\n{MIT}"))
        .or_default()
        .insert("core and compiler_builtins, the core library of Rust".into());
    let mut parts: Vec<(Vec<String>, String)> = by_text.into_iter().map(|(t, n)| (n.into_iter().collect(), t)).collect();
    parts.sort();
    let mut out = format!(
        "The TapKVM keyboard-bridge firmware (tapkvm-hid-bridge-*.uf2) has this licence:\n\n{}\n\nIt contains the parts below. Each part has its own licence.\n",
        ours.trim()
    );
    for (names, text) in parts {
        out += &format!("\n{}\n{}\n\n{text}\n", "=".repeat(78), names.join("\n"));
    }
    Ok(out)
}

pub fn cli(args: &[String]) -> Result<(), String> {
    if let Some(i) = args.iter().position(|a| a == "--firmware") {
        let file = args.get(i + 1).ok_or("--firmware needs a file name")?;
        let root = crate::root();
        let ours = std::fs::read_to_string(root.join("LICENSE")).map_err(|e| format!("LICENSE: {e}"))?;
        let each = FIRMWARE.iter().flat_map(|f| FIRMWARE_TARGETS.map(|t| crate::sbom::cargo_metadata_for(&root.join(f), Some(t))));
        let text = firmware_licences(&each.collect::<Result<Vec<_>, _>>()?, &ours)?;
        return std::fs::write(file, text).map_err(|e| format!("{file}: {e}"));
    }
    let check = args.iter().any(|a| a == "--check");
    let root = crate::root();
    let dirs = [root.clone(), root.join(FIRMWARE[0]), root.join(FIRMWARE[1])];
    let metas = dirs.iter().map(|d| crate::sbom::cargo_metadata(d)).collect::<Result<Vec<_>, _>>()?;
    let text = render(&metas);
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

    /// A package folder with `files`, and its entry in the metadata.
    fn package(root: &Path, name: &str, licence: &str, kind: &str, files: &[(&str, &str)]) -> Value {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for (f, t) in files {
            std::fs::write(dir.join(f), t).unwrap();
        }
        json!({ "id": name, "name": name, "version": "1.0.0", "source": "registry+x", "license": licence, "authors": ["Ann <ann@example.com>"],
                "manifest_path": dir.join("Cargo.toml"), "targets": [{ "kind": [kind] }] })
    }

    #[test]
    fn the_firmware_licences_have_the_text_of_each_linked_part() {
        let dir = std::env::temp_dir().join(format!("tapkvm-notices-{}", std::process::id()));
        let own = json!({ "id": "own", "name": "own", "version": "1.0.0", "source": null, "license": "MIT", "manifest_path": "/x/Cargo.toml", "targets": [{ "kind": ["bin"] }] });
        let both = [("LICENSE-MIT", "Copyright Bob\r\nMIT text\r\n"), ("LICENSE-APACHE", "Apache text")];
        let mut meta = json!({
            "workspace_members": ["own"],
            "packages": [
                own,
                package(&dir, "both", "MIT OR Apache-2.0", "lib", &both),
                package(&dir, "same", "MIT OR Apache-2.0", "lib", &both),
                package(&dir, "names-mit", "MIT/Apache-2.0", "lib", &[]),
                package(&dir, "rp2040-boot2", "BSD-3-Clause", "lib", &[]),
                package(&dir, "a-macro", "GPL-3.0", "proc-macro", &[]),
                package(&dir, "of-the-macro", "GPL-3.0", "lib", &[]),
                package(&dir, "a-build-tool", "GPL-3.0", "lib", &[]),
            ],
            "resolve": { "nodes": [
                { "id": "own", "deps": [
                    { "pkg": "both", "dep_kinds": [{ "kind": null }] },
                    { "pkg": "names-mit", "dep_kinds": [{ "kind": null }] },
                    { "pkg": "a-macro", "dep_kinds": [{ "kind": null }] },
                    { "pkg": "a-build-tool", "dep_kinds": [{ "kind": "build" }] },
                ]},
                { "id": "both", "deps": [{ "pkg": "same", "dep_kinds": [{ "kind": null }] }, { "pkg": "rp2040-boot2", "dep_kinds": [{ "kind": null }] }] },
                { "id": "a-macro", "deps": [{ "pkg": "of-the-macro", "dep_kinds": [{ "kind": null }] }] },
            ]},
        });
        let t = firmware_licences(&[meta.clone(), meta.clone()], "Our licence").unwrap();
        assert!(t.contains("Our licence") && t.contains("core library of Rust"), "{t}");
        assert!(
            t.contains("both 1.0.0\nsame 1.0.0\n\nCopyright Bob\nMIT text\n") && !t.contains("Apache text"),
            "one shared text, the MIT choice: {t}"
        );
        assert!(t.contains("names-mit 1.0.0\n\nCopyright (c) Ann\n\nPermission is hereby granted") && !t.contains("ann@"), "{t}");
        assert!(
            t.contains("rp2040-boot2 1.0.0\n\nCopyright (c) 2019-2022 Raspberry Pi (Trading) Ltd.\n\nRedistribution")
                && t.contains("Redistributions in binary form"),
            "{t}"
        );
        assert!(!t.contains("own 1.0.0") && !t.contains("macro") && !t.contains("a-build-tool"), "only what is in the program: {t}");
        assert!(!t.contains(dir.to_str().unwrap()), "no folder of this PC");
        // A new part whose text we do not have stops the build.
        meta["packages"][3]["license"] = json!("Zlib");
        let e = firmware_licences(&[meta], "").unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(e.contains("names-mit has no licence file"), "{e}");
    }

    #[test]
    fn crates_are_grouped_by_licence_and_our_own_left_out() {
        let meta = json!({
            "workspace_members": ["path+file:///w/crates/tapkvm-server#0.9.0"],
            "packages": [
                { "id": "path+file:///w/crates/tapkvm-server#0.9.0", "name": "tapkvm-server", "version": "0.9.0", "source": null, "license": "MIT" },
                { "id": "a", "name": "serde", "version": "1.0.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "MIT OR Apache-2.0" },
                { "id": "b", "name": "ring", "version": "0.17.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "Apache-2.0 AND ISC" },
                { "id": "c", "name": "patched", "version": "0.13.0", "source": null, "license": "MIT/Apache-2.0" },
            ],
        });
        // The firmware has its own lock file (D202). Our shared crate is a member of the first list only.
        let firmware = json!({
            "workspace_members": ["path+file:///w/firmware/bridge#0.9.0"],
            "packages": [
                { "id": "path+file:///w/firmware/bridge#0.9.0", "name": "bridge", "version": "0.9.0", "source": null, "license": "MIT" },
                { "id": "path+file:///w/crates/tapkvm-server#0.9.0", "name": "tapkvm-server", "version": "0.9.0", "source": null, "license": "MIT" },
                { "id": "a", "name": "serde", "version": "1.0.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "MIT OR Apache-2.0" },
                { "id": "d", "name": "rp2040-boot2", "version": "0.3.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "license": "BSD-3-Clause" },
            ],
        });
        let both = render(&[meta.clone(), firmware]);
        assert!(both.contains("## Rust crates (4)") && both.contains("| `rp2040-boot2` | 0.3.0 | crates.io |"), "{both}");
        assert!(!both.contains("`tapkvm-server`") && !both.contains("`bridge`"), "our own crates aren't third-party");
        let meta = [meta];
        let t = render(&meta);
        assert!(!t.contains("`tapkvm-server`"), "our own crates aren't third-party");
        assert!(t.contains("## Rust crates (3)"));
        assert!(t.contains("### MIT OR Apache-2.0 (2)"), "old slash syntax normalised: {t}");
        assert!(t.contains("| `patched` | 0.13.0 | patched copy in the repository |"));
        assert!(t.contains("| `ring` | 0.17.0 | crates.io |"));
        assert!(t.contains("| xterm.js (`@xterm/xterm`) | 6.0.0 | MIT |"));
        assert_eq!(t, render(&meta), "deterministic");
    }
}
