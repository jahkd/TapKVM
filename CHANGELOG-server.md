# Changelog of the server

All notable changes to the TapKVM server: the box, the admin page, the command line and the keyboard-bridge firmware. Its releases have the tag `server-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

### Changed
- The server has its own releases (tags `server-v…`) and its own version number. The number can be different from the number of the apps (D190).
- A client build that you put on the box yourself (`clients/<platform>/`) needs a `VERSION` file. Without it, the box does not offer the build. Before, the box used its own version for it.

### Removed
- The download `tapkvm-<version>-raspberry-pi-3b-and-up.tar.gz`. It held the server and the client together. The same files are in the newest server release and the newest client release.
