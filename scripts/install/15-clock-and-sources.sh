# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Step 1b: a sane clock, working package sources, the installer's own tools,
# current certificates.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.
#
# Boards without a battery-backed clock boot with an old date, and images that
# sat on an SD card for a year have old certificates and sometimes expired
# package-signing keys. Any of these makes the package step fail with errors
# that don't say what is wrong. The work is done by the small utilities in
# scripts/preflight/ (each also runs on its own: scripts/preflight.sh), which
# never turn signature or certificate checking off.

say "1b/8 Clock, certificates and package sources"
# The date can't be earlier than the moment this program was built.
CLOCK_FLOOR=$(stat -c %Y "$BINARY" 2>/dev/null || echo 0)
fix_clock

PM=$TAPKVM_OS_PM
if [ "$SKIP_APT" = 1 ]; then
  info "package sources: not touched (--skip-packages)"
  preflight_tools "$PM"
else
  refresh_package_lists "$PM" fix
  preflight_tools "$PM"
  ca_certificates "$PM"
  [ "$PKG_LISTS_OK" != 1 ] || info "package sources: OK"
fi
