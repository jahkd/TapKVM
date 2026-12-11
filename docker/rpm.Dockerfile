# rpm builder for scripts/package.sh rpm (D90): Rocky Linux 9 (supported to 2032) with rpm-build, built
# once and reused (image tapkvm-rpm:el9), so a slow package mirror can't
# stall every package build. Only used when the host has no rpmbuild.
FROM rockylinux:9
RUN dnf -y --setopt=install_weak_deps=False install rpm-build && dnf clean all
