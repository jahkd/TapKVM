# shellcheck shell=bash
# Step 6: user, directories, binary, config, service files.
# Sourced by scripts/setup-pi.sh (not run on its own): shares its variables and
# the helpers in lib.sh. Steps run in file-name order.

# ----------------------------------------------------------- 6. install files
say "6/8 Installing TapKVM"
getent group tapkvm >/dev/null || groupadd --system tapkvm
id tapkvm >/dev/null 2>&1 || useradd --system --gid tapkvm --home-dir /var/lib/tapkvm --shell /usr/sbin/nologin tapkvm
usermod -aG video,audio tapkvm 2>/dev/null || true
getent group render >/dev/null && usermod -aG render tapkvm || true
install -d -m 0755 /etc/tapkvm
install -d -m 0750 -o tapkvm -g tapkvm /var/lib/tapkvm
install -d -m 0755 /usr/local/lib/tapkvm /usr/local/share/doc/tapkvm
if systemctl is-active --quiet tapkvm-server; then systemctl stop tapkvm-server; fi
install -m 0755 "$BINARY" /usr/local/bin/tapkvm-server
info "installed /usr/local/bin/tapkvm-server"
[ -f /etc/tapkvm/config.toml ] || { install -m 0644 "$REPO/deploy/config.example.toml" /etc/tapkvm/config.toml; info "installed /etc/tapkvm/config.toml"; }
install_file "$REPO/deploy/update-check.sh" /usr/local/lib/tapkvm/update-check.sh 0755 || true
install_file "$REPO/deploy/tapkvm-server.service" /etc/systemd/system/tapkvm-server.service 0644 || true
install_file "$REPO/deploy/tapkvm-netd.service" /etc/systemd/system/tapkvm-netd.service 0644 || true
cp -r "$REPO/README.md" "$REPO/docs" /usr/local/share/doc/tapkvm/ 2>/dev/null || true
systemctl daemon-reload
