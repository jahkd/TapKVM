#!/usr/bin/env bash
# Board-neutral name for the installer (same script): see scripts/setup-pi.sh --help.
exec "$(dirname "${BASH_SOURCE[0]}")/setup-pi.sh" "$@"
