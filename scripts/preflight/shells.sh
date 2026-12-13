#!/usr/bin/env bash
# Preflight: shells. bash and zsh installed, zsh with Oh My Zsh as the login
# shell for root and every person's account (D88).
#   scripts/preflight/shells.sh          report only, changes nothing
#   sudo scripts/preflight/shells.sh --fix
# The installer runs the same functions on every install and update
# (scripts/install/65-shell.sh); --no-zsh there leaves the shells alone.
# shellcheck source=common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
: "${TAPKVM_USER:=tapkvm}" # TapKVM's service account (D85): never given a shell
#
# Safety:
# - Oh My Zsh is fetched with git at one pinned commit and checked against it
#   (never `curl … | sh`). It lives read-only in /usr/share/oh-my-zsh, owned by
#   root; its own auto-update is off. A newer version comes with a newer TapKVM
#   installer (change OMZ_COMMIT below, after reading the upstream changes).
# - The two extra plugins (suggestions from history, command colouring) are
#   fetched the same way, each at a pinned release commit, into Oh My Zsh's
#   custom/plugins. Not the distribution's packages: their versions and paths
#   differ between distributions, and every TapKVM device should have the same
#   shell (D88). Only bash, zsh and git come from the package manager.
# - Only accounts that can log in are changed: root and people's accounts
#   (uid 1000 and up) whose shell is a real shell. TapKVM's service account and
#   other system accounts keep their nologin shell.
# - An existing ~/.zshrc is never overwritten; new accounts get one from
#   /etc/skel.

OMZ_REPO="https://github.com/ohmyzsh/ohmyzsh.git"
OMZ_COMMIT="8e3f188f0163b652e8c899bc47aae5ba66cfce45" # master, 2026-12-11
OMZ_DIR="/usr/share/oh-my-zsh"

ZSH_PLUGINS="
zsh-autosuggestions https://github.com/zsh-users/zsh-autosuggestions.git e52ee8ca55bcc56a17c828767a3f98f22a68d4eb v0.7.1
zsh-syntax-highlighting https://github.com/zsh-users/zsh-syntax-highlighting.git db085e4661f6aafd24e5acb5b2e17e4dd5dddf3e 0.8.0
"

# pinned_git DIR REPO COMMIT LABEL: put REPO at exactly COMMIT in DIR, owned by
# root and not writable by anyone else. Fetches into a temporary folder next to
# DIR and swaps it in only after the commit checked out is the one asked for.
pinned_git() {
  local dir=$1 repo=$2 commit=$3 label=$4 tmp
  if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null)" = "$commit" ]; then
    info "shell: $label already at the pinned version"
    return 0
  fi
  command -v git >/dev/null || { warn "shell: git is missing, $label not installed"; return 1; }
  install -d -m 755 "$(dirname "$dir")"
  tmp=$(mktemp -d "$(dirname "$dir")/.tapkvm-fetch.XXXXXX") || return 1
  if git -C "$tmp" init -q &&
     git -C "$tmp" fetch -q --depth 1 "$repo" "$commit" &&
     git -C "$tmp" checkout -q --detach FETCH_HEAD &&
     [ "$(git -C "$tmp" rev-parse HEAD)" = "$commit" ]; then
    chown -R root:root "$tmp"
    chmod -R go-w "$tmp"
    chmod 755 "$tmp"
    rm -rf "$dir.old"
    [ -e "$dir" ] && mv "$dir" "$dir.old"
    mv "$tmp" "$dir"
    rm -rf "$dir.old"
    info "shell: $label installed (commit ${commit:0:12})"
  else
    rm -rf "$tmp"
    warn "shell: could not fetch $label ${commit:0:12} (no network?); zsh works without it, re-run later"
    return 1
  fi
}

# Oh My Zsh and the plugins, all at their pinned commits.
omz_install() {
  pinned_git "$OMZ_DIR" "$OMZ_REPO" "$OMZ_COMMIT" "Oh My Zsh" || return 1
  local name repo commit tag
  while read -r name repo commit tag; do
    [ -n "$name" ] || continue
    pinned_git "$OMZ_DIR/custom/plugins/$name" "$repo" "$commit" "$name $tag" || true
  done <<< "$ZSH_PLUGINS"
}

# The ~/.zshrc every account gets (unless it has its own already).
zshrc_text() {
  cat <<'EOF'
# zsh with Oh My Zsh, set up by TapKVM's installer (scripts/install/shell-lib.sh).
# This file is yours: the installer never overwrites an existing ~/.zshrc.
export ZSH=/usr/share/oh-my-zsh
# Oh My Zsh is shared and read-only; its cache goes in your home.
ZSH_CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/oh-my-zsh"
ZSH_COMPDUMP="$ZSH_CACHE_DIR/.zcompdump-${HOST%%.*}"
[ -d "$ZSH_CACHE_DIR/completions" ] || mkdir -p "$ZSH_CACHE_DIR/completions"
ZSH_THEME="robbyrussell"
# Updates come with TapKVM's installer, at a checked version.
zstyle ':omz:update' mode disabled
HIST_STAMPS="yyyy-mm-dd"
# zsh-syntax-highlighting must stay last.
plugins=(git sudo history colored-man-pages command-not-found extract z zsh-autosuggestions zsh-syntax-highlighting)
if [ -r "$ZSH/oh-my-zsh.sh" ]; then
  source "$ZSH/oh-my-zsh.sh"
else
  autoload -Uz compinit && compinit -d "$ZSH_COMPDUMP"
  PROMPT='%n@%m %~ %# '
fi
EOF
}

# Accounts a person logs in with: root, and uid 1000-65533 with a real shell.
# Local accounts only (/etc/passwd): directory (LDAP, SSSD) users belong to
# their directory, usermod can't change them (D134).
login_accounts() {
  awk -F: '
    $7 ~ /(nologin|false|sync|halt|shutdown)$/ { next }
    $3 == 0 || ($3 >= 1000 && $3 < 65534) { print $1 ":" $6 }' "${PASSWD_FILE:-/etc/passwd}"
}

setup_shells() {
  if [ "${TAPKVM_ZSH:-1}" = 0 ]; then
    info "shell: left as it is (--no-zsh)"
    return 0
  fi
  local zsh
  zsh=$(command -v zsh || true)
  if [ -z "$zsh" ]; then
    warn "shell: zsh is not installed (package missing?); shells left as they are"
    return 0
  fi
  grep -qxF "$zsh" /etc/shells 2>/dev/null || echo "$zsh" >> /etc/shells
  omz_install || true

  # New accounts: zsh and the same ~/.zshrc.
  install -d -m 755 /etc/skel
  [ -e /etc/skel/.zshrc ] || { zshrc_text > /etc/skel/.zshrc; chmod 644 /etc/skel/.zshrc; }
  if [ -f /etc/default/useradd ] && grep -q '^SHELL=' /etc/default/useradd; then
    sed -i "s|^SHELL=.*|SHELL=$zsh|" /etc/default/useradd
  else
    echo "SHELL=$zsh" >> /etc/default/useradd
  fi
  [ -f /etc/adduser.conf ] && sed -i "s|^#\?DSHELL=.*|DSHELL=$zsh|" /etc/adduser.conf

  # Existing accounts, each once (D134): an account set to zsh by an earlier
  # run whose owner went back to bash keeps bash on every later run (updates
  # re-run this installer). /etc/tapkvm/zsh.done lists who was done.
  local name home changed="" done_file=/etc/tapkvm/zsh.done
  install -d -m 0755 /etc/tapkvm
  touch "$done_file"
  while IFS=: read -r name home; do
    [ "$name" = "$TAPKVM_USER" ] && continue
    grep -qxF "$name" "$done_file" && continue
    echo "$name" >> "$done_file"
    if [ -n "$home" ] && [ -d "$home" ] && [ ! -e "$home/.zshrc" ]; then
      zshrc_text > "$home/.zshrc"
      chown "$name:" "$home/.zshrc" 2>/dev/null || chown "$name" "$home/.zshrc"
      chmod 644 "$home/.zshrc"
    fi
    if [ "$(getent passwd "$name" | cut -d: -f7)" != "$zsh" ]; then
      usermod -s "$zsh" "$name" && changed="$changed $name"
    fi
  done < <(login_accounts)
  info "shell: zsh is the login shell for root and every person's account${changed:+ (changed:$changed)}"
}

# Packages: the two shells and git (to fetch Oh My Zsh and the plugins). The
# names are the same on Debian/Ubuntu, Fedora/Enterprise Linux, openSUSE and Arch.
SHELL_PACKAGES="bash zsh git"

# shells_packages PM: install what is missing. A package the distribution
# doesn't have is reported, never fatal.
shells_packages() {
  local pm=$1 p missing=()
  for p in $SHELL_PACKAGES; do
    case "$pm" in
      apt) dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q "install ok installed" || missing+=("$p") ;;
      dnf|zypper) rpm -q "$p" >/dev/null 2>&1 || missing+=("$p") ;;
      pacman) pacman -Q "$p" >/dev/null 2>&1 || missing+=("$p") ;;
      *) warn "shell: unknown package manager, install yourself: $SHELL_PACKAGES"; return 0 ;;
    esac
  done
  [ ${#missing[@]} -eq 0 ] && { info "shell: bash, zsh and git are installed"; return 0; }
  info "shell: installing ${missing[*]}"
  for p in "${missing[@]}"; do
    case "$pm" in
      apt) DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "$p" >/dev/null 2>&1 ;;
      dnf) "$DNF" -q -y install "$p" < /dev/null >/dev/null 2>&1 ;;
      zypper) "${ZYPPER[@]}" -q install --no-recommends "$p" >/dev/null 2>&1 ;;
      pacman) pacman -Syu --needed --noconfirm "$p" >/dev/null 2>&1 ;;
    esac || warn "shell: $p could not be installed (not in this distribution's sources?)"
  done
}

# What is in place, changing nothing. Returns 1 when something is missing.
shells_report() {
  local bad=0 zsh name
  if command -v bash >/dev/null; then info "bash: $(bash -c 'echo $BASH_VERSION')"; else warn "bash is not installed"; bad=1; fi
  zsh=$(command -v zsh || true)
  if [ -n "$zsh" ]; then info "zsh: $(zsh -c 'echo $ZSH_VERSION')"; else warn "zsh is not installed"; bad=1; fi
  if [ "$(git -C "$OMZ_DIR" rev-parse HEAD 2>/dev/null)" = "$OMZ_COMMIT" ]; then
    info "Oh My Zsh: pinned version (${OMZ_COMMIT:0:12})"
  else
    warn "Oh My Zsh: not installed at the pinned version"; bad=1
  fi
  local pn _pr pc pt
  while read -r pn _pr pc pt; do
    [ -n "$pn" ] || continue
    if [ "$(git -C "$OMZ_DIR/custom/plugins/$pn" rev-parse HEAD 2>/dev/null)" = "$pc" ]; then
      info "plugin $pn: $pt"
    else
      warn "plugin $pn: not installed at the pinned version ($pt)"; bad=1
    fi
  done <<< "$ZSH_PLUGINS"
  if [ -n "$zsh" ]; then
    local others=() kept=()
    while IFS=: read -r name _; do
      [ "$name" = "$TAPKVM_USER" ] && continue
      [ "$(getent passwd "$name" | cut -d: -f7)" = "$zsh" ] && continue
      # Set once, then changed back by its owner: their choice (D134).
      if grep -qxF "$name" /etc/tapkvm/zsh.done 2>/dev/null; then kept+=("$name"); else others+=("$name"); fi
    done < <(login_accounts)
    [ ${#kept[@]} -eq 0 ] || info "login shell: ${kept[*]} chose another shell after the install (kept)"
    if [ ${#others[@]} -eq 0 ]; then info "login shell: zsh for every account"; else warn "login shell not zsh for: ${others[*]}"; bad=1; fi
  fi
  return $bad
}

if pf_is_main; then
  set -uo pipefail
  case "${1:-}" in
    --fix) pf_need_root; shells_packages "$(pf_pm)"; setup_shells; shells_report ;;
    ""|--report) shells_report ;;
    *) sed -n '2,7p' "$0"; exit 2 ;;
  esac
fi
