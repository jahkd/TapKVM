#!/usr/bin/env bash
# Point git at the versioned hooks in .githooks/ (pre-commit: fmt; pre-push: scripts/check.sh).
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
chmod +x .githooks/*
git config core.hooksPath .githooks
echo "    git hooks active (.githooks): pre-commit = fmt check, pre-push = scripts/check.sh"
