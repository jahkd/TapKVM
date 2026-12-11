# shellcheck shell=bash
# For scripts run on the PC (deploy, smoke test): check that the tools they
# need are here and, if not, say how to get them on this operating system.
# Nothing is installed on the PC automatically: it is your machine.
#   need_tools ssh rsync jq      (commands; `ffprobe` and `ffmpeg` come from ffmpeg)
need_tools() {
  local c missing=() pkgs=() p how
  for c in "$@"; do
    command -v "$c" >/dev/null && continue
    missing+=("$c")
    case "$c" in
      ssh) p=openssh-client; [ "$(uname -s)" = Darwin ] && p=openssh; command -v dnf >/dev/null && p=openssh-clients; command -v pacman >/dev/null && p=openssh ;;
      ffprobe|ffmpeg) p=ffmpeg ;;
      *) p=$c ;;
    esac
    case " ${pkgs[*]-} " in *" $p "*) ;; *) pkgs+=("$p") ;; esac
  done
  [ ${#missing[@]} -eq 0 ] && return 0
  if [ "$(uname -s)" = Darwin ]; then how="brew install ${pkgs[*]}"
  elif command -v apt-get >/dev/null; then how="sudo apt install ${pkgs[*]}"
  elif command -v dnf >/dev/null; then how="sudo dnf install ${pkgs[*]}"
  elif command -v pacman >/dev/null; then how="sudo pacman -S ${pkgs[*]}"
  else how="install: ${pkgs[*]}"; fi
  echo "missing on this computer: ${missing[*]}" >&2
  echo "  get them with:  $how" >&2
  return 1
}
