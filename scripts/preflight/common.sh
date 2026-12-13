# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Shared by the preflight utilities. Each utility works two ways:
#   * run on its own, to see what is wrong before (or without) installing:
#       scripts/preflight/clock.sh          report only, changes nothing
#       sudo scripts/preflight/clock.sh --fix
#   * sourced by the installer (scripts/install/), which calls its functions.
# So they define the message helpers only if the installer hasn't already.

# Package runs started from these scripts never stop to ask (D119): apt's
# debconf questions, needrestart's "restart which services?" (it must not
# restart TapKVM or the network mid-install) and apt-listbugs' "install
# anyway?" have no one to answer them here.
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l NEEDRESTART_SUSPEND=1 APT_LISTBUGS_FRONTEND=none
declare -F say  >/dev/null || say()  { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
declare -F info >/dev/null || info() { printf '    %s\n' "$*"; }
declare -F warn >/dev/null || warn() { printf '    \033[33mwarning:\033[0m %s\n' "$*"; }
declare -F die  >/dev/null || die()  { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
# Package manager of this system (the installer sets PM from the OS profile).
pf_pm() {
  if [ -n "${PM:-}" ]; then echo "$PM"
  elif command -v apt-get >/dev/null; then echo apt
  elif command -v dnf >/dev/null || command -v yum >/dev/null; then echo dnf
  elif command -v zypper >/dev/null; then echo zypper
  elif command -v pacman >/dev/null; then echo pacman
  else echo unknown; fi
}
pf_need_root() { [ "$(id -u)" -eq 0 ] || die "--fix changes the system: run with sudo"; }
# True when the file was started as a program, not sourced.
pf_is_main() { [ "${BASH_SOURCE[1]}" = "$0" ]; }
# The dnf family: `dnf` where it exists, else `yum` (Enterprise Linux 7, Amazon
# Linux 2). Same commands and options for what TapKVM uses.
DNF=$(command -v dnf 2>/dev/null || command -v yum 2>/dev/null || echo dnf)
# zypper without questions; never auto-trusting new repository keys.
ZYPPER=(zypper --non-interactive)
