#!/usr/bin/env bash
# Build the admin page and the Wi-Fi setup page from portal/ (Vue, docs/DECISIONS.md D225).
#
#   scripts/build-portal.sh           # build into crates/tapkvm-server/web
#   scripts/build-portal.sh --check   # lint, types, tests, then compare a new build with the
#                                     # committed one. Changes nothing in the repository
#   scripts/build-portal.sh --setup   # only install the packages of package-lock.json
#   scripts/build-portal.sh --audit   # ask the npm registry for known vulnerabilities
#
# The output is COMMITTED, so `cargo build` needs no Node, no npm and no network.
# Run this script after each change in portal/ and commit the output with the change.
# Node: the LTS version in portal/package.json ("engines"), with its npm. Homebrew's is found.
set -euo pipefail
case "${1:-}" in
  -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
  ""|--check|--setup|--audit) ;;
  *) echo "unknown option $1 (see --help)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
WEB=$PWD/crates/tapkvm-server/web
command -v node >/dev/null || PATH="/home/linuxbrew/.linuxbrew/bin:/opt/homebrew/bin:$PATH"
command -v node >/dev/null || { echo "Node.js is not installed: install the LTS version (docs/BUILD.md)" >&2; exit 1; }
cd portal
if [ "${1:-}" = "--audit" ]; then exec npm audit; fi
# The packages are installed again only after a change of the lock file.
if ! cmp -s package-lock.json node_modules/.tapkvm-lock; then
  npm ci --no-audit
  cp package-lock.json node_modules/.tapkvm-lock
fi
[ "${1:-}" = "--setup" ] && exit 0

if [ "${1:-}" = "--check" ]; then
  new=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-portal.XXXXXX")
  trap 'rm -rf -- "${new:?}"' EXIT
  # The parts do not need each other: they run at the same time.
  npx vue-tsc --build & types=$!
  npx eslint . & lint=$!
  npx vitest run --reporter=dot & tests=$!
  TAPKVM_PORTAL_OUT=$new npx vite build --logLevel error & build=$!
  bad=0
  wait "$types" || { echo "portal: the type check failed" >&2; bad=1; }
  wait "$lint" || { echo "portal: the lint check failed" >&2; bad=1; }
  wait "$tests" || { echo "portal: a test failed" >&2; bad=1; }
  wait "$build" || { echo "portal: the build failed" >&2; exit 1; }
  if ! diff -rq "$new" "$WEB" >&2; then
    echo "crates/tapkvm-server/web is out of date: run scripts/build-portal.sh and commit the output" >&2
    bad=1
  fi
  exit "$bad"
fi

npx vue-tsc --build
TAPKVM_PORTAL_OUT=$WEB npx vite build --logLevel warn
echo "wrote $WEB ($(find "$WEB" -type f | wc -l) files, $(du -sk "$WEB" | cut -f1) kB)"
