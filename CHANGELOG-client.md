# Changelog of the clients

All notable changes to the TapKVM clients: the desktop client and the Android app, which have one version. Its releases have the tag `client-v<version>`. The changes up to 1.3.0 are in [CHANGELOG.md](CHANGELOG.md).

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versioning: [SemVer](https://semver.org/).
- Add entries under **[Unreleased]** in the same change that makes them.
- Sections: Added / Changed / Fixed / Security / Removed.
- The reasons are in `docs/DECISIONS.md` (D-numbers).

## [Unreleased]

### Fixed
- **A box with a new IP address is found again (D192).** Before, the apps kept the old address. The box was then offline, or the app used the internet at home. Now the desktop client and the Android app look for the certificate of the box on the network and save the new address. The name, the sign-in and the settings stay.
- **A box saved by a hostname that no longer exists is found too (D193).** The app then saves its address. A hostname that works stays.
- The unencrypted video (off by default) goes only to an address that you saved or that the box itself gave.
- In the Android app, one box that is off no longer delays the status of the others.
- The list of boxes on the network showed a saved box as a new one after its address changed.

### Added
- The apps save the private addresses that the box tells them, and try them over a VPN, where a search does not work. This needs a box with the server 1.3.3 or newer.

## [1.3.2] - 2026-12-23

Version 1.3.1 has a tag, but it was not published: its build on GitHub stopped.

### Changed
- The desktop client and the Android app have their own releases (tags `client-v…`) and their own version number. The number can be different from the number of the box. The apps show their updates in the same place as before (D190).
