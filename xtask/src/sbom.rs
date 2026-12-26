//! CycloneDX 1.5 SBOM (JSON) for the TapKVM workspace.
//!
//! Sources:
//! * `Cargo.lock`: exact versions, sources and the registry SHA-256 checksums;
//! * `cargo metadata --format-version 1 --locked`: licenses, descriptions,
//!   repositories and the dependency graph.
//!
//! Every crate in Cargo.lock is listed (all platforms and features, so the GUI
//! client's macOS/Windows crates too): the SBOM is a superset of any single
//! binary. Reproducible: the serial number is derived from Cargo.lock, the
//! timestamp from `SOURCE_DATE_EPOCH` (or the current time).

use serde_json::{Map, Value, json};
use sha1::Digest as _;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

#[derive(Debug, Clone, PartialEq)]
pub struct LockPkg {
    pub name: String,
    pub version: String,
    pub source: Option<String>,
    pub checksum: Option<String>,
}

pub fn parse_lock(text: &str) -> Result<Vec<LockPkg>, String> {
    let t: toml::Table = text.parse().map_err(|e| format!("Cargo.lock: {e}"))?;
    let pkgs = t.get("package").and_then(|p| p.as_array()).ok_or("Cargo.lock has no [[package]] entries")?;
    let s = |p: &toml::Value, k: &str| p.get(k).and_then(|v| v.as_str()).map(String::from);
    pkgs.iter()
        .map(|p| {
            Ok(LockPkg {
                name: s(p, "name").ok_or_else(|| format!("Cargo.lock entry without name: {p}"))?,
                version: s(p, "version").ok_or_else(|| format!("Cargo.lock entry without version: {p}"))?,
                source: s(p, "source"),
                checksum: s(p, "checksum"),
            })
        })
        .collect()
}

/// Old-style `MIT/Apache-2.0` → SPDX `MIT OR Apache-2.0`.
pub fn spdx_expression(lic: &str) -> Option<String> {
    let parts: Vec<&str> = lic.split('/').map(str::trim).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" OR "))
}

pub fn purl(name: &str, version: &str) -> String {
    format!("pkg:cargo/{name}@{version}")
}

/// RFC 4122 version-5 UUID (SHA-1, URL namespace): same value the old script made.
pub fn uuid5_url(name: &str) -> String {
    const NS_URL: [u8; 16] = [0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8];
    let mut h = sha1::Sha1::new();
    h.update(NS_URL);
    h.update(name.as_bytes());
    let d = h.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&d[..16]);
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &x[0..8], &x[8..12], &x[12..16], &x[16..20], &x[20..32])
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a Unix time (UTC).
pub fn rfc3339(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub fn build(lock: &[LockPkg], meta: &Value, lock_bytes: &[u8], now_unix: i64) -> Value {
    let packages = meta["packages"].as_array().cloned().unwrap_or_default();
    let by_id: HashMap<&str, &Value> = packages.iter().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let members: HashSet<&str> =
        meta["workspace_members"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let by_nv: HashMap<(&str, &str), &Value> =
        packages.iter().filter_map(|p| Some(((p["name"].as_str()?, p["version"].as_str()?), p))).collect();
    let ref_for = |id: &str| by_id.get(id).map(|p| purl(p["name"].as_str().unwrap_or(""), p["version"].as_str().unwrap_or("")));

    let mut sorted: Vec<&LockPkg> = lock.iter().collect();
    sorted.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    let mut components = vec![];
    for lp in sorted {
        let mp = by_nv.get(&(lp.name.as_str(), lp.version.as_str())).copied().unwrap_or(&Value::Null);
        let is_member = mp["id"].as_str().is_some_and(|id| members.contains(id));
        let p = purl(&lp.name, &lp.version);
        let mut c = Map::new();
        c.insert("type".into(), json!(if is_member { "application" } else { "library" }));
        c.insert("bom-ref".into(), json!(p));
        c.insert("name".into(), json!(lp.name));
        c.insert("version".into(), json!(lp.version));
        c.insert("purl".into(), json!(p));
        if let Some(d) = str_of(mp, "description") {
            c.insert("description".into(), json!(d.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
        if let Some(h) = &lp.checksum {
            c.insert("hashes".into(), json!([{ "alg": "SHA-256", "content": h }]));
        }
        if let Some(e) = str_of(mp, "license").and_then(spdx_expression) {
            c.insert("licenses".into(), json!([{ "expression": e }]));
        } else if str_of(mp, "license_file").is_some() {
            c.insert("licenses".into(), json!([{ "license": { "name": "LicenseRef-see-license-file" } }]));
        }
        let mut refs = vec![];
        match lp.source.as_deref() {
            Some(CRATES_IO) => refs.push(
                json!({ "type": "distribution", "url": format!("https://crates.io/api/v1/crates/{}/{}/download", lp.name, lp.version) }),
            ),
            Some(s) => {
                c.insert("properties".into(), json!([{ "name": "cargo:source", "value": s }]));
            }
            None => {}
        }
        if let Some(r) = str_of(mp, "repository") {
            refs.push(json!({ "type": "vcs", "url": r }));
        }
        if !refs.is_empty() {
            c.insert("externalReferences".into(), Value::Array(refs));
        }
        components.push(Value::Object(c));
    }

    let mut deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in meta["resolve"]["nodes"].as_array().into_iter().flatten() {
        let Some(r) = node["id"].as_str().and_then(ref_for) else { continue };
        let on: BTreeSet<String> =
            node["deps"].as_array().into_iter().flatten().filter_map(|d| d["pkg"].as_str().and_then(ref_for)).collect();
        deps.insert(r, on);
    }
    let dependencies: Vec<Value> = deps.into_iter().map(|(r, on)| json!({ "ref": r, "dependsOn": on })).collect();

    let mut member_ids: Vec<&&str> = members.iter().collect();
    member_ids.sort();
    let ws_version = member_ids.iter().find_map(|m| by_id.get(**m)).and_then(|p| p["version"].as_str()).unwrap_or("0.0.0");
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": format!("urn:uuid:{}", uuid5_url(&format!("tapkvm-sbom:{}", hex::encode(sha2::Sha256::digest(lock_bytes))))),
        "version": 1,
        "metadata": {
            "timestamp": rfc3339(now_unix),
            "tools": { "components": [{ "type": "application", "name": "tapkvm cargo xtask sbom", "version": "1" }] },
            "component": { "type": "application", "bom-ref": "tapkvm-workspace", "name": "tapkvm", "version": ws_version, "licenses": [{ "expression": "MIT" }] },
        },
        "components": components,
        "dependencies": dependencies,
    })
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.chars()
            .enumerate()
            .all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() && !c.is_ascii_uppercase() })
}

fn is_cargo_purl(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("pkg:cargo/") else { return false };
    let Some((name, ver)) = rest.split_once('@') else { return false };
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c))
        && !ver.is_empty()
        && !ver.chars().any(char::is_whitespace)
}

/// Structural self-check (the subset of the CycloneDX 1.5 schema we rely on).
pub fn check(doc: &Value) -> Vec<String> {
    let mut errs = vec![];
    if doc["bomFormat"] != "CycloneDX" {
        errs.push("bomFormat must be CycloneDX".into());
    }
    if doc["specVersion"] != "1.5" {
        errs.push("specVersion must be 1.5".into());
    }
    if !doc["serialNumber"].as_str().and_then(|s| s.strip_prefix("urn:uuid:")).is_some_and(is_uuid) {
        errs.push("serialNumber must be urn:uuid:<uuid>".into());
    }
    if !doc["version"].as_u64().is_some_and(|v| v >= 1) {
        errs.push("version must be an integer >= 1".into());
    }
    let Some(comps) = doc["components"].as_array().filter(|c| !c.is_empty()) else {
        errs.push("components must be a non-empty list".into());
        return errs;
    };
    let mut refs = HashSet::new();
    for c in comps {
        let at = format!("component {}@{}", c["name"].as_str().unwrap_or("?"), c["version"].as_str().unwrap_or("?"));
        for k in ["type", "bom-ref", "name", "version", "purl"] {
            if str_of(c, k).is_none() {
                errs.push(format!("{at}: missing {k}"));
            }
        }
        if !matches!(c["type"].as_str(), Some("application" | "library" | "framework" | "file")) {
            errs.push(format!("{at}: bad type {}", c["type"]));
        }
        if !c["purl"].as_str().is_some_and(is_cargo_purl) {
            errs.push(format!("{at}: bad purl {}", c["purl"]));
        }
        for h in c["hashes"].as_array().into_iter().flatten() {
            let ok = h["alg"] == "SHA-256"
                && h["content"].as_str().is_some_and(|s| s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
            if !ok {
                errs.push(format!("{at}: bad hash {h}"));
            }
        }
        for l in c["licenses"].as_array().into_iter().flatten() {
            if l.get("expression").is_some() == l.get("license").is_some() {
                errs.push(format!("{at}: license entry needs exactly one of expression/license"));
            }
        }
        let r = c["bom-ref"].as_str().unwrap_or("").to_string();
        if !refs.insert(r) {
            errs.push(format!("{at}: duplicate bom-ref"));
        }
    }
    for d in doc["dependencies"].as_array().into_iter().flatten() {
        let r = d["ref"].as_str().unwrap_or("");
        if !refs.contains(r) {
            errs.push(format!("dependency ref {r} is not a component"));
        }
        for t in d["dependsOn"].as_array().into_iter().flatten() {
            if !t.as_str().is_some_and(|t| refs.contains(t)) {
                errs.push(format!("{r} dependsOn unknown {t}"));
            }
        }
    }
    let registry_without_hash = comps.iter().any(|c| {
        c["externalReferences"].as_array().into_iter().flatten().any(|r| r["type"] == "distribution") && c.get("hashes").is_none()
    });
    if registry_without_hash {
        errs.push("every crates.io component needs its SHA-256 from Cargo.lock".into());
    }
    errs
}

pub fn cli(args: &[String]) -> Result<(), String> {
    let (mut output, mut metadata, mut lock, mut check_path) =
        (None::<PathBuf>, None::<PathBuf>, crate::root().join("Cargo.lock"), None::<PathBuf>);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().map(PathBuf::from).ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "-o" | "--output" => output = Some(val()?),
            "--metadata" => metadata = Some(val()?),
            "--lock" => lock = val()?,
            "--check" => check_path = Some(val()?),
            _ => return Err(format!("sbom: unknown option {a}")),
        }
    }
    if let Some(p) = check_path {
        let doc: Value = serde_json::from_str(&read(&p)?).map_err(|e| format!("{}: {e}", p.display()))?;
        let errs = check(&doc);
        for e in &errs {
            eprintln!("sbom: {e}");
        }
        eprintln!("sbom: {}: {}", p.display(), if errs.is_empty() { "ok" } else { "INVALID" });
        return if errs.is_empty() { Ok(()) } else { Err("SBOM is invalid".into()) };
    }
    let lock_bytes = std::fs::read(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let pkgs = parse_lock(&String::from_utf8_lossy(&lock_bytes))?;
    let meta: Value = match metadata {
        Some(p) => serde_json::from_str(&read(&p)?).map_err(|e| format!("{}: {e}", p.display()))?,
        None => cargo_metadata(lock.canonicalize().map_err(|e| e.to_string())?.parent().unwrap())?,
    };
    let now = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(v) => v.trim().parse().map_err(|_| format!("SOURCE_DATE_EPOCH is not a number: {v}"))?,
        Err(_) => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
    };
    let doc = build(&pkgs, &meta, &lock_bytes, now);
    let errs = check(&doc);
    if !errs.is_empty() {
        for e in errs.iter().take(20) {
            eprintln!("sbom: {e}");
        }
        return Err("generated SBOM failed its self-check".into());
    }
    let text = serde_json::to_string_pretty(&doc).unwrap() + "\n";
    match output {
        Some(p) => {
            if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
            eprintln!("sbom: {}: {} components (CycloneDX 1.5)", p.display(), doc["components"].as_array().map_or(0, Vec::len));
        }
        None => print!("{text}"),
    }
    Ok(())
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn cargo_metadata(dir: &Path) -> Result<Value, String> {
    cargo_metadata_for(dir, None)
}

/// The same, with only the dependencies for one target.
pub fn cargo_metadata_for(dir: &Path, target: Option<&str>) -> Result<Value, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .args(target.iter().flat_map(|t| ["--filter-platform", t]))
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = r#"
version = 4

[[package]]
name = "tapkvm-proto"
version = "0.1.0"
dependencies = ["serde"]

[[package]]
name = "serde"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

[[package]]
name = "gitdep"
version = "0.2.0"
source = "git+https://example.org/gitdep#abc"
"#;

    fn meta() -> Value {
        json!({
            "workspace_members": ["path+file:///x/crates/tapkvm-proto#0.1.0"],
            "packages": [
                { "id": "path+file:///x/crates/tapkvm-proto#0.1.0", "name": "tapkvm-proto", "version": "0.1.0", "license": "MIT", "description": "TapKVM  wire\n protocol" },
                { "id": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230", "name": "serde", "version": "1.0.230", "license": "MIT/Apache-2.0", "repository": "https://github.com/serde-rs/serde" },
                { "id": "git+https://example.org/gitdep#gitdep@0.2.0", "name": "gitdep", "version": "0.2.0", "license_file": "LICENSE" }
            ],
            "resolve": { "nodes": [
                { "id": "path+file:///x/crates/tapkvm-proto#0.1.0", "deps": [{ "pkg": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230" }] },
                { "id": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.230", "deps": [] }
            ] }
        })
    }

    #[test]
    fn builds_a_valid_sbom() {
        let pkgs = parse_lock(LOCK).unwrap();
        assert_eq!(pkgs.len(), 3);
        let doc = build(&pkgs, &meta(), LOCK.as_bytes(), 1_700_000_000);
        assert_eq!(check(&doc), Vec::<String>::new());
        let c = doc["components"].as_array().unwrap();
        assert_eq!(c.iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(), ["gitdep", "serde", "tapkvm-proto"], "sorted");
        let serde = &c[1];
        assert_eq!(serde["licenses"][0]["expression"], "MIT OR Apache-2.0");
        assert_eq!(serde["hashes"][0]["content"].as_str().unwrap().len(), 64);
        assert_eq!(serde["externalReferences"][0]["type"], "distribution");
        assert_eq!(c[2]["type"], "application");
        assert_eq!(c[2]["description"], "TapKVM wire protocol");
        assert_eq!(c[0]["licenses"][0]["license"]["name"], "LicenseRef-see-license-file");
        assert_eq!(c[0]["properties"][0]["value"], "git+https://example.org/gitdep#abc");
        assert_eq!(doc["dependencies"][1]["dependsOn"][0], "pkg:cargo/serde@1.0.230");
        assert_eq!(doc["metadata"]["timestamp"], "2023-11-14T22:13:20Z");
        assert_eq!(doc["metadata"]["component"]["version"], "0.1.0");
        // Reproducible: same lock → same serial.
        assert_eq!(build(&pkgs, &meta(), LOCK.as_bytes(), 5)["serialNumber"], doc["serialNumber"]);
    }

    #[test]
    fn check_catches_broken_documents() {
        let pkgs = parse_lock(LOCK).unwrap();
        let good = build(&pkgs, &meta(), LOCK.as_bytes(), 0);
        let mut bad = good.clone();
        bad["components"][1].as_object_mut().unwrap().remove("hashes");
        bad["components"][2]["purl"] = json!("pkg:npm/x@1");
        bad["dependencies"][0]["dependsOn"] = json!(["pkg:cargo/nope@1"]);
        bad["serialNumber"] = json!("urn:uuid:NOT");
        let e = check(&bad).join("\n");
        for want in ["needs its SHA-256", "bad purl", "dependsOn unknown", "serialNumber"] {
            assert!(e.contains(want), "{want} in {e}");
        }
        assert!(!check(&json!({})).is_empty());
        assert!(parse_lock("[[package]]\nversion = \"1\"\n").is_err());
    }

    #[test]
    fn helpers_match_the_standards() {
        // Python: uuid.uuid5(uuid.NAMESPACE_URL, "python.org") = 7af94e2b-4dd9-50f0-9c9a-8a48519bdef0
        assert_eq!(uuid5_url("python.org"), "7af94e2b-4dd9-50f0-9c9a-8a48519bdef0");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_796_860_799), "2026-12-09T23:59:59Z");
        assert_eq!(spdx_expression("MIT / Apache-2.0").as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(spdx_expression("Apache-2.0 WITH LLVM-exception").as_deref(), Some("Apache-2.0 WITH LLVM-exception"));
        assert!(is_cargo_purl("pkg:cargo/serde_json@1.0.157") && !is_cargo_purl("pkg:cargo/@1"));
    }
}
