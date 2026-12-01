#!/usr/bin/env python3
"""Bump every crates.io dependency in the workspace to its latest stable version.

Run inside the pinned dev container so `cargo info` honours the pinned
toolchain / `rust-version` (docs/BUILD.md § Updating dependencies):

    scripts/dev.sh python3 scripts/upgrade-deps.py
    scripts/dev.sh cargo update
    scripts/dev.sh cargo test --workspace

Only the version requirement is changed; features and other keys are kept.
Path dependencies (our own crates) are skipped. Pre-releases are never chosen
(cargo info reports the latest stable release compatible with rust-version).
"""
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFESTS = sorted(ROOT.glob("crates/*/Cargo.toml"))

DEP_LINE = re.compile(r'^(?P<name>[A-Za-z0-9_-]+)\s*=\s*(?P<rest>.+)$')


TOOLCHAIN = re.search(r'channel\s*=\s*"([^"]+)"', (ROOT / "rust-toolchain.toml").read_text()).group(1)


def latest(name: str, cache: dict) -> str | None:
    """Newest stable release on crates.io. Runs outside the workspace so the
    answer isn't the version already locked in Cargo.lock."""
    if name in cache:
        return cache[name]
    out = subprocess.run(["cargo", f"+{TOOLCHAIN}", "info", "-q", name], cwd=tempfile.gettempdir(), capture_output=True, text=True)
    m = re.search(r"^version:\s*([0-9][^\s]*)", out.stdout, re.M)
    # "1.2.3+spec-1.1.0" is a stable release with build metadata; "0.24.0-dev.3" is a pre-release.
    v = m.group(1).split("+")[0] if m else None
    if v and "-" in v:
        print(f"  = {name}: newest is pre-release {v}; keeping the current stable line", file=sys.stderr)
        v = None
    cache[name] = v
    return v


def main() -> int:
    cache: dict = {}
    changed = 0
    for mf in MANIFESTS:
        lines = mf.read_text().splitlines(keepends=True)
        in_deps = False
        for i, line in enumerate(lines):
            s = line.strip()
            if s.startswith("["):
                in_deps = s in ("[dependencies]", "[dev-dependencies]", "[build-dependencies]") or s.startswith("[target.")
                continue
            if not in_deps:
                continue
            m = DEP_LINE.match(s)
            if not m or "path =" in m.group("rest"):
                continue
            name = m.group("name")
            v = latest(name, cache)
            if not v:
                print(f"  ? {name}: could not determine latest version", file=sys.stderr)
                continue
            rest = m.group("rest")
            if rest.startswith('"'):
                new_rest = re.sub(r'^"[^"]*"', f'"{v}"', rest)
            else:
                new_rest = re.sub(r'version\s*=\s*"[^"]*"', f'version = "{v}"', rest)
            if new_rest != rest:
                print(f"  {mf.parent.name}: {name} -> {v}")
                lines[i] = line.replace(rest, new_rest)
                changed += 1
        mf.write_text("".join(lines))
    print(f"{changed} dependency requirement(s) updated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
