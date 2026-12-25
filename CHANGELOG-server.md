# Changelog of the server

All notable changes to the TapKVM server: the box, the admin page, the command line and the keyboard-bridge firmware. Its releases have the tag `server-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

## [1.3.2] - 2026-12-25

### Security
- **Silent connections no longer block remote access through the tunnel (D191).** Before, 32 connections that sent nothing used all places. A person needed only the hostname to do this. Nothing was readable, and access at home was not affected. Now the box closes a connection that sends no complete request in 30 seconds. One address can have 16 of the 32 places.

## [1.3.1] - 2026-12-24

### Changed
- The server has its own releases (tags `server-v…`) and its own version number. The number can be different from the number of the apps (D190).
- A client build that you put on the box yourself (`clients/<platform>/`) needs a `VERSION` file. Without it, the box does not offer the build. Before, the box used its own version for it.

### Fixed
- The job *Check for package updates* could fail with "tapkvm-netd timed out" on a slow or busy box. The server waited 90 seconds, but the system helper can work for 12 minutes. The Lynis update and new SSH keys had the same fault. The server now waits longer than the helper can work.

### Security
- **The admin page over the internet (D185) opens for administrators only.** In 1.3.0, each account that can use the admin page could open it from away, with its own rights. Now the account needs the right to manage security, and an open page ends when the account loses that right. At home nothing changes.

### Removed
- The download `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz`. It held the server and the client together. The same files are in the newest server release and the newest client release.
