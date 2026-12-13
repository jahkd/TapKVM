#!/bin/sh
# Give the tapkvm service account access to the TPM (D140): group tss (made
# when missing), the udev rule from deploy/, applied to a TPM already present.
# Used by the installer and by package upgrades. Safe to run again.
# usage: tpm-access.sh <installer tree> [user]
set -u
TREE="${1:?installer tree}"
USR="${2:-tapkvm}"
id "$USR" >/dev/null 2>&1 || exit 0
getent group tss >/dev/null 2>&1 || groupadd --system tss 2>/dev/null || addgroup --system tss 2>/dev/null || true
if getent group tss >/dev/null 2>&1; then
  usermod -aG tss "$USR" 2>/dev/null || adduser "$USR" tss >/dev/null 2>&1 || true
fi
if [ -d /etc/udev/rules.d ] && [ -f "$TREE/deploy/60-tapkvm-tpm.rules" ]; then
  install -m 0644 "$TREE/deploy/60-tapkvm-tpm.rules" /etc/udev/rules.d/60-tapkvm-tpm.rules
  if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload >/dev/null 2>&1 || true
    udevadm trigger --subsystem-match=tpmrm >/dev/null 2>&1 || true
  fi
fi
exit 0
