#!/usr/bin/env python3
"""CycloneDX 1.5 SBOM (JSON) for the TapKVM workspace — standard library only.

    scripts/sbom.py                          # -> stdout
    scripts/sbom.py -o dist/sbom.cdx.json    # -> file (scripts/build-all.sh does this)
    scripts/sbom.py --metadata meta.json     # use saved `cargo metadata` output
    scripts/sbom.py --check dist/sbom.cdx.json   # validate an existing SBOM's structure

Sources:
  * Cargo.lock             - exact versions, sources and the registry SHA-256 checksums
  * cargo metadata --format-version 1 --locked
                           - licenses, descriptions, repositories, dependency graph

Every crate in Cargo.lock is listed (all platforms and features: the GUI client's
macOS/Windows crates too), so the SBOM is a superset of any single binary.
Components carry name, version, purl (pkg:cargo/<name>@<version>), SHA-256 and an
SPDX license expression. Reproducible: serialNumber is derived from Cargo.lock and
the timestamp from SOURCE_DATE_EPOCH (or the current time).
See docs/BUILD.md § Supply chain.
"""

from __future__ import annotations

import argparse
import datetime as _dt
import hashlib
import json
import os
import re
import subprocess
import sys
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def parse_cargo_lock(text: str) -> list[dict]:
    """Minimal Cargo.lock reader (format v3/v4): the [[package]] tables only.

    Not tomllib, so it also runs on Python < 3.11 (old build hosts)."""
    pkgs: list[dict] = []
    cur: dict | None = None
    for raw in text.splitlines():
        line = raw.strip()
        if line == "[[package]]":
            cur = {}
            pkgs.append(cur)
            continue
        if line.startswith("["):
            cur = None
            continue
        if cur is None:
            continue
        m = re.match(r'^(name|version|source|checksum)\s*=\s*"([^"]*)"$', line)
        if m:
            cur[m.group(1)] = m.group(2)
    for p in pkgs:
        if "name" not in p or "version" not in p:
            raise ValueError(f"Cargo.lock entry without name/version: {p}")
    return pkgs


def cargo_metadata(root: Path) -> dict:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=root,
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    return json.loads(out)


def spdx_expression(lic: str | None) -> str | None:
    """Normalise old-style `MIT/Apache-2.0` to SPDX `MIT OR Apache-2.0`."""
    if not lic:
        return None
    lic = re.sub(r"\s*/\s*", " OR ", lic.strip())
    return lic


def purl(name: str, version: str) -> str:
    return f"pkg:cargo/{name}@{version}"


def build_sbom(lock_pkgs: list[dict], meta: dict, lock_bytes: bytes) -> dict:
    by_id = {p["id"]: p for p in meta["packages"]}
    members = set(meta.get("workspace_members", []))
    meta_by_nv = {(p["name"], p["version"]): p for p in meta["packages"]}

    def ref_for(pkg_id: str) -> str:
        p = by_id[pkg_id]
        return purl(p["name"], p["version"])

    components = []
    for lp in sorted(lock_pkgs, key=lambda p: (p["name"], p["version"])):
        name, version = lp["name"], lp["version"]
        mp = meta_by_nv.get((name, version), {})
        comp: dict = {
            "type": "application" if mp.get("id") in members else "library",
            "bom-ref": purl(name, version),
            "name": name,
            "version": version,
            "purl": purl(name, version),
        }
        if mp.get("description"):
            comp["description"] = " ".join(mp["description"].split())
        if lp.get("checksum"):
            comp["hashes"] = [{"alg": "SHA-256", "content": lp["checksum"]}]
        expr = spdx_expression(mp.get("license"))
        if expr:
            comp["licenses"] = [{"expression": expr}]
        elif mp.get("license_file"):
            comp["licenses"] = [{"license": {"name": "LicenseRef-see-license-file"}}]
        refs = []
        if lp.get("source") == CRATES_IO:
            refs.append({"type": "distribution", "url": f"https://crates.io/api/v1/crates/{name}/{version}/download"})
        elif lp.get("source"):
            comp["properties"] = [{"name": "cargo:source", "value": lp["source"]}]
        if mp.get("repository"):
            refs.append({"type": "vcs", "url": mp["repository"]})
        if refs:
            comp["externalReferences"] = refs
        components.append(comp)

    dependencies = []
    for node in sorted((meta.get("resolve") or {}).get("nodes", []), key=lambda n: ref_for(n["id"])):
        deps = sorted({ref_for(d["pkg"]) for d in node.get("deps", [])})
        dependencies.append({"ref": ref_for(node["id"]), "dependsOn": deps})

    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    when = _dt.datetime.fromtimestamp(int(epoch), _dt.timezone.utc) if epoch else _dt.datetime.now(_dt.timezone.utc)
    ws_version = next((by_id[m]["version"] for m in members if m in by_id), "0.0.0")
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": "urn:uuid:" + str(uuid.uuid5(uuid.NAMESPACE_URL, "tapkvm-sbom:" + hashlib.sha256(lock_bytes).hexdigest())),
        "version": 1,
        "metadata": {
            "timestamp": when.replace(microsecond=0).isoformat().replace("+00:00", "Z"),
            "tools": {"components": [{"type": "application", "name": "tapkvm scripts/sbom.py", "version": "1"}]},
            "component": {
                "type": "application",
                "bom-ref": "tapkvm-workspace",
                "name": "tapkvm",
                "version": ws_version,
                "licenses": [{"expression": "MIT"}],
            },
        },
        "components": components,
        "dependencies": dependencies,
    }


def check_sbom(doc: dict) -> list[str]:
    """Structural self-check (subset of the CycloneDX 1.5 JSON schema we rely on)."""
    errs = []
    if doc.get("bomFormat") != "CycloneDX":
        errs.append("bomFormat must be CycloneDX")
    if doc.get("specVersion") != "1.5":
        errs.append("specVersion must be 1.5")
    if not re.match(r"^urn:uuid:[0-9a-f-]{36}$", doc.get("serialNumber", "")):
        errs.append("serialNumber must be urn:uuid:<uuid>")
    if not isinstance(doc.get("version"), int) or doc["version"] < 1:
        errs.append("version must be an integer >= 1")
    comps = doc.get("components")
    if not isinstance(comps, list) or not comps:
        return errs + ["components must be a non-empty list"]
    refs = set()
    for c in comps:
        where = f"component {c.get('name')}@{c.get('version')}"
        for k in ("type", "bom-ref", "name", "version", "purl"):
            if not isinstance(c.get(k), str) or not c[k]:
                errs.append(f"{where}: missing {k}")
        if c.get("type") not in ("application", "library", "framework", "file"):
            errs.append(f"{where}: bad type {c.get('type')}")
        if not re.match(r"^pkg:cargo/[A-Za-z0-9_.+-]+@[^\s]+$", c.get("purl", "")):
            errs.append(f"{where}: bad purl {c.get('purl')}")
        for h in c.get("hashes", []):
            if h.get("alg") != "SHA-256" or not re.fullmatch(r"[0-9a-f]{64}", h.get("content", "")):
                errs.append(f"{where}: bad hash {h}")
        for lic in c.get("licenses", []):
            if not (("expression" in lic) ^ ("license" in lic)):
                errs.append(f"{where}: license entry needs exactly one of expression/license")
        if c.get("bom-ref") in refs:
            errs.append(f"{where}: duplicate bom-ref")
        refs.add(c.get("bom-ref"))
    for d in doc.get("dependencies", []):
        if d.get("ref") not in refs:
            errs.append(f"dependency ref {d.get('ref')} is not a component")
        for t in d.get("dependsOn", []):
            if t not in refs:
                errs.append(f"{d.get('ref')} dependsOn unknown {t}")
    registry = [c for c in comps if any(r.get("type") == "distribution" for r in c.get("externalReferences", []))]
    if any("hashes" not in c for c in registry):
        errs.append("every crates.io component needs its SHA-256 from Cargo.lock")
    return errs


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("-o", "--output", help="write here instead of stdout")
    ap.add_argument("--metadata", help="read `cargo metadata --format-version 1 --locked` JSON from this file")
    ap.add_argument("--lock", default=str(ROOT / "Cargo.lock"), help="Cargo.lock path")
    ap.add_argument("--check", metavar="SBOM", help="only validate an existing SBOM file")
    a = ap.parse_args()

    if a.check:
        errs = check_sbom(json.loads(Path(a.check).read_text()))
        for e in errs:
            print(f"sbom: {e}", file=sys.stderr)
        print(f"sbom: {a.check}: {'INVALID' if errs else 'ok'}", file=sys.stderr)
        return 1 if errs else 0

    lock_bytes = Path(a.lock).read_bytes()
    lock_pkgs = parse_cargo_lock(lock_bytes.decode())
    meta = json.loads(Path(a.metadata).read_text()) if a.metadata else cargo_metadata(Path(a.lock).resolve().parent)
    doc = build_sbom(lock_pkgs, meta, lock_bytes)
    errs = check_sbom(doc)
    if errs:
        for e in errs[:20]:
            print(f"sbom: {e}", file=sys.stderr)
        return 1
    text = json.dumps(doc, indent=2, sort_keys=False) + "\n"
    if a.output:
        Path(a.output).parent.mkdir(parents=True, exist_ok=True)
        Path(a.output).write_text(text)
        print(f"sbom: {a.output}: {len(doc['components'])} components (CycloneDX 1.5)", file=sys.stderr)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
