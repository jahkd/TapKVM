# shellcheck shell=sh
# install_update_keys SRC DEST: after this, DEST holds exactly the *.pub keys
# that SRC holds (D89, 1.1.7 audit). It removes a key that this release does
# not ship (a retired or leaked key), and every other file in DEST. When SRC
# holds no key (a damaged copy), it removes nothing, so that updates continue
# to work.
#
# Sourced by the installer (lib.sh) and by the .deb and .rpm scriptlets, which
# run under plain sh. The caller defines info and warn.
install_update_keys() {
  _uk_n=0
  install -d -m 0755 "$2"
  for _uk in "$1"/*.pub; do
    [ -f "$_uk" ] || continue
    _uk_n=$((_uk_n + 1))
    install -m 0644 "$_uk" "$2/$(basename "$_uk")"
  done
  if [ "$_uk_n" = 0 ]; then warn "no update keys in $1: the keys in $2 stay"; return 0; fi
  for _uk in "$2"/* "$2"/.[!.]*; do
    if [ ! -e "$_uk" ] && [ ! -L "$_uk" ]; then continue; fi
    case "$_uk" in
      *.pub) if [ -f "$1/$(basename "$_uk")" ] && [ ! -L "$_uk" ]; then continue; fi ;;
    esac
    rm -rf -- "$_uk"
    info "removed $_uk (this release does not ship it)"
  done
}
