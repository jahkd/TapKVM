# shellcheck shell=bash
# Install choices kept between installer runs (D134). Updates re-run the
# installer with only --yes, so a choice the owner made once (no USB gadget, no Wi-Fi,
# the Pi 5 camera port, no zsh, whether to move the network to NetworkManager)
# must come from somewhere: /etc/tapkvm/install.env, KEY=value lines.
# The file is read as data, never sourced. A command-line option wins and is
# saved. Sourced by scripts/setup-pi.sh; tested by scripts/lib/test-install-env.sh.

INSTALL_ENV="${INSTALL_ENV:-/etc/tapkvm/install.env}"

install_env_get() { # install_env_get KEY -> value (letters, digits, _ and - only)
  sed -n "s/^$1=\([A-Za-z0-9_-]*\)\$/\1/p" "$INSTALL_ENV" 2>/dev/null | tail -1
}

# install_env_load: fill USB_GADGET, WIFI, SERIAL_ADAPTER, PI5_PORT, TAPKVM_ZSH, NETWORK_SWITCH from
# the file unless the command line set them (SET_* = 1). Unknown values are ignored.
install_env_load() {
  local v
  [ -f "$INSTALL_ENV" ] || return 0
  v=$(install_env_get USB_GADGET); [ "${SET_USB_GADGET:-0}" = 1 ] || case "$v" in 0|1) USB_GADGET=$v ;; esac
  v=$(install_env_get WIFI); [ "${SET_WIFI:-0}" = 1 ] || case "$v" in 0|1|hotspot) WIFI=$v ;; esac
  v=$(install_env_get SERIAL_ADAPTER); [ "${SET_SERIAL_ADAPTER:-0}" = 1 ] || case "$v" in 0|1) SERIAL_ADAPTER=$v ;; esac
  v=$(install_env_get PI5_PORT); [ "${SET_PI5_PORT:-0}" = 1 ] || case "$v" in cam0|cam1) PI5_PORT=$v ;; esac
  v=$(install_env_get ZSH); if [ "${SET_ZSH:-0}" != 1 ] && [ "$v" = 0 ]; then export TAPKVM_ZSH=0; fi
  v=$(install_env_get NETWORK_SWITCH); case "$v" in yes|no) NETWORK_SWITCH=$v ;; esac
  return 0
}

install_env_save() {
  install -d -m 0755 "$(dirname "$INSTALL_ENV")"
  {
    echo "# Choices this device was installed with (D134); later installer runs and updates use them again."
    echo "USB_GADGET=${USB_GADGET:-1}"
    echo "WIFI=${WIFI:-1}"
    echo "SERIAL_ADAPTER=${SERIAL_ADAPTER:-0}"
    echo "PI5_PORT=${PI5_PORT:-cam1}"
    echo "ZSH=${TAPKVM_ZSH:-1}"
    [ -z "${NETWORK_SWITCH:-}" ] || echo "NETWORK_SWITCH=$NETWORK_SWITCH"
  } > "$INSTALL_ENV.tmp" && chmod 0644 "$INSTALL_ENV.tmp" && mv "$INSTALL_ENV.tmp" "$INSTALL_ENV"
}
