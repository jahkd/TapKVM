# shellcheck shell=bash
# The installer and its steps share one shell (setup-pi.sh sources them in a
# loop shellcheck can't follow): variables set here are read in other files.
# shellcheck disable=SC2034
# Step 2: packages from distros/<os>/packages; NetworkManager.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# --------------------------------------------------------------- 2. packages
say "2/8 Installing packages"
if [ "$SKIP_APT" = 1 ]; then
  info "skipped (--skip-apt)"
else
  # What TapKVM needs, in each distribution's names (distros/*/packages). Packages a
  # distribution doesn't have are skipped with a note (never a failed install).
  #   base:  GStreamer + plugins (capture, hardware and software H.264, audio),
  #          v4l-utils, ALSA, NetworkManager, iw, rfkill, avahi (tapkvm.local), SSH,
  #          curl/jq/tar/gzip, ping + modprobe (Wi-Fi self-repair, D61)
  #   x264:  software encoder: boards without a hardware one (Pi 5, most RISC-V)
  #          and the automatic fallback (input.rs, SW_FALLBACK_AFTER)
  #   shares: NFS/SMB mount helpers (D55)   lynis: Security checks page (D52)
  #   gpu:   VA-API drivers + vainfo on x86 (D48); NVIDIA's driver is installed
  #          the distribution's way, TapKVM finds NVENC itself
  PM=$TAPKVM_OS_PM
  case "$PM" in
    apt) command -v apt-get >/dev/null ;;
    dnf) command -v dnf >/dev/null || command -v yum >/dev/null ;;
    zypper|pacman) command -v "$PM" >/dev/null ;;
    *) false ;;
  esac || die "package manager '$PM' is not usable here: install the packages in distros/$TAPKVM_OS_PACKAGES/packages by hand and re-run with --skip-packages"
  info "package manager: $PM$( [ "$PM" = dnf ] && [ "$(basename "$DNF")" = yum ] && echo ' (yum)')"
  # Extra repositories the OS profile asks for (distros/*/os.toml `extra_repos`).
  # Only the distribution's own, signed ones: on Enterprise Linux, EPEL (from
  # the distribution's extras repository, so its key is already trusted) and
  # CRB/PowerTools, which EPEL needs.
  case " ${TAPKVM_OS_REPOS:-} " in
    *" epel "*)
      if ! rpm -q epel-release >/dev/null 2>&1; then
        if "$DNF" "${DNF_OPTS[@]}" -q info epel-release >/dev/null 2>&1; then
          info "enabling EPEL (Extra Packages for Enterprise Linux)"
          "$DNF" "${DNF_OPTS[@]}" -q -y install epel-release < /dev/null >/dev/null || warn "could not install epel-release"
        else
          warn "EPEL is not offered by this system's repositories (RHEL: enable it as in https://docs.fedoraproject.org/en-US/epel/); some packages will be skipped"
        fi
      fi
      for repo in crb powertools; do
        if "$DNF" repolist --all 2>/dev/null | grep -qi "^$repo "; then
          command -v dnf >/dev/null && dnf -q config-manager --set-enabled "$repo" >/dev/null 2>&1 \
            || { "$DNF" -q -y install dnf-plugins-core < /dev/null >/dev/null 2>&1 && dnf -q config-manager --set-enabled "$repo" >/dev/null 2>&1; } || true
        fi
      done
      "$DNF" "${DNF_OPTS[@]}" -q makecache < /dev/null >/dev/null 2>&1 || true ;;
  esac
  # The list is distros/<os>/packages: one name per line, `name @condition`
  # for packages only some machines need.
  # shellcheck disable=SC2153 # REPO is set by setup-pi.sh
  PKG_FILE="$REPO/distros/$TAPKVM_OS_PACKAGES/packages"
  [ -r "$PKG_FILE" ] || die "package list $PKG_FILE not found"
  wanted() { # does condition $1 hold on this machine?
    case "$1" in
      "") true ;;
      @x86_64) [ "$ARCH" = x86_64 ] ;;
      @rockchip) grep -qi rockchip /proc/device-tree/compatible 2>/dev/null ;;
      @imx8) grep -qi 'fsl,imx8' /proc/device-tree/compatible 2>/dev/null ;;
      @no-zram) ! have_zram_swap ;;
      # D121: once per device; after that the admin page decides (an update
      # must not reinstall a tool an admin removed).
      @security-tools) [ "${SECURITY_TOOLS:-1}" = 1 ] && [ ! -e "$SECURITY_TOOLS_MARK" ] ;;
      @security-tools-debian) [ "${SECURITY_TOOLS:-1}" = 1 ] && [ ! -e "$SECURITY_TOOLS_MARK" ] && [ "${TAPKVM_OS_ID:-}" != ubuntu ] ;;
      *) warn "unknown condition $1 in $PKG_FILE"; false ;;
    esac
  }
  PKGS=()
  while read -r name cond _; do
    case "$name" in ""|\#*) continue ;; esac
    if wanted "$cond"; then PKGS+=("$name"); fi
  done < "$PKG_FILE"
  available() { # is package $1 known to the package manager?
    case "$PM" in
      apt) apt-cache show "$1" >/dev/null 2>&1 ;;
      dnf) "$DNF" "${DNF_OPTS[@]}" -q info "$1" >/dev/null 2>&1 ;;
      # exit 104: no such package
      zypper) "${ZYPPER[@]}" -q search --match-exact -t package "$1" >/dev/null 2>&1 ;;
      pacman) pacman -Si "$1" >/dev/null 2>&1 ;;
    esac
  }
  # The package lists were refreshed (and repaired if needed) in step 1b.
  # D119: no prompts from debconf, needrestart or apt-listbugs (see preflight/common.sh).
  [ "$PM" = apt ] && export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l NEEDRESTART_SUSPEND=1 APT_LISTBUGS_FRONTEND=none
  WANT=(); SKIPPED=()
  # rpm systems: something already provides it (Rocky/Alma ship curl-minimal,
  # which provides "curl" and conflicts with the full curl package).
  provided() {
    case "$PM" in
      dnf|zypper) rpm -q --whatprovides "$1" >/dev/null 2>&1 ;;
      *) false ;;
    esac
  }
  for p in "${PKGS[@]}"; do if provided "$p"; then continue; elif available "$p"; then WANT+=("$p"); else SKIPPED+=("$p"); fi; done
  [ ${#SKIPPED[@]} -eq 0 ] || warn "not available here, skipped: ${SKIPPED[*]}"
  install_pkgs() {
    case "$PM" in
      apt) apt-get install -y -q --no-install-recommends "$@" ;;
      dnf) "$DNF" "${DNF_OPTS[@]}" install -y -q "$@" < /dev/null ;;
      zypper) "${ZYPPER[@]}" -q install --no-recommends "$@" ;;
      # -Syu: Arch does not support partial upgrades (refreshed lists + -S can
      # pull a library newer than the rest of the system) (D134).
      pacman) pacman -Syu --needed --noconfirm "$@" ;;
    esac
  }
  # All at once first. If that fails (rolling distributions sometimes ship a
  # package with a broken dependency), one by one: a broken optional package
  # is skipped and named; what TapKVM can't run without is checked right after.
  if [ ${#WANT[@]} -gt 0 ] && ! install_pkgs "${WANT[@]}"; then
    warn "installing the packages together failed; trying them one by one"
    BROKEN=()
    for p in "${WANT[@]}"; do install_pkgs "$p" >/dev/null 2>&1 || BROKEN+=("$p"); done
    [ ${#BROKEN[@]} -eq 0 ] || warn "could not be installed (skipped): ${BROKEN[*]}"
  fi
  # Without these TapKVM can't run at all: stop here rather than half-install.
  for c in gst-launch-1.0 v4l2-ctl nmcli iw; do command -v "$c" >/dev/null || die "$c is still missing after installing packages"; done
  # Test hook (scripts/test-installer.sh): stop after the package step in a container.
  [ -z "${TAPKVM_SETUP_STOP_AFTER_PACKAGES:-}" ] || { info "packages OK (stopping: TAPKVM_SETUP_STOP_AFTER_PACKAGES)"; exit 0; }
  # nfs-common pulls in rpcbind, which listens on port 111 on every interface.
  # NFS 4 never needs it and NFS 3 shares are mounted with nolock (D55): keep it off.
  systemctl disable --now rpcbind.service rpcbind.socket >/dev/null 2>&1 || true
  systemctl mask rpcbind.service rpcbind.socket >/dev/null 2>&1 || true
fi
# TapKVM sets up Wi-Fi and the hotspot through NetworkManager. What to do when it
# is not the one running the network depends on what is:
#   dhcpcd (older Raspberry Pi OS)  switching is safe and well trodden: offered;
#   systemd-networkd, ifupdown, connman, netplan with networkd: switching by
#     script can cut the device off (static addresses, bridges, VLANs live in
#     that service's own files), so the network is left alone. TapKVM then runs
#     without Wi-Fi setup and hotspot; the root helper notices by itself.
if ! systemctl is-active --quiet NetworkManager; then
  OTHER_NET=""
  # wicked: openSUSE Leap's default (D134).
  for svc in systemd-networkd connman wicked networking; do
    systemctl is-active --quiet "$svc" 2>/dev/null && OTHER_NET="$svc" && break
  done
  # "networking" (ifupdown) is active on many images with only "lo" in it.
  if [ "$OTHER_NET" = networking ] && ! grep -rqsE "^\s*iface\s+[^l]" /etc/network/interfaces /etc/network/interfaces.d; then OTHER_NET=""; fi
  if [ -n "$OTHER_NET" ] && ! systemctl is-enabled --quiet dhcpcd 2>/dev/null; then
    warn "this system's network is run by $OTHER_NET, not NetworkManager."
    info "left as it is: TapKVM works over the network you have, without Wi-Fi setup and the setup hotspot."
    info "to get those, move the network to NetworkManager yourself, then re-run this installer."
  else
    warn "NetworkManager is not active (older images use dhcpcd)."
    # D134: the owner's earlier answer stands; an unattended re-run (an
    # update) never switches the network by itself.
    if [ "$NETWORK_SWITCH" = no ]; then
      info "left as it is (answered no before; re-run with the question to change it: remove NETWORK_SWITCH from /etc/tapkvm/install.env)"
    elif [ "$ASSUME_YES" = 1 ] && [ -f /etc/tapkvm/config.toml ] && [ "$NETWORK_SWITCH" != yes ]; then
      info "left as it is: an unattended re-run doesn't switch the network (run the installer without --yes to be asked)"
    elif ask "Switch networking to NetworkManager now? (needed for Wi-Fi management; an SSH session may drop briefly)" y; then
      NETWORK_SWITCH=yes
      systemctl enable --now NetworkManager
      if systemctl is-enabled --quiet dhcpcd 2>/dev/null; then systemctl disable dhcpcd; NEED_REBOOT=1; fi
    else
      NETWORK_SWITCH=no
    fi
  fi
fi
