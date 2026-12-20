# Releasing TapKVM (D90)

One command makes a release for every CPU type, from one version number.

## Versions

- **SemVer** (`MAJOR.MINOR.PATCH`, pre-releases `1.2.0-rc.1`). The workspace version in `Cargo.toml` is the only place it is set. Every binary (`--version`), package, file name, git tag (`v1.2.0`) and `CHANGELOG.md` section follows it.
- **What bumps what:**
  - **MAJOR:** an app or device must change in step: an incompatible stream protocol (`tapkvm-proto`), a database change that can't be migrated automatically, or a removed API or setting.
  - **MINOR:** new features, new settings, new boards or distributions, new API routes.
  - **PATCH:** fixes only.
- **Pre-releases** sort before their release everywhere: `.deb` uses `1.2.0~rc.1`, `.rpm` uses `Release: 0.rc.1`. A device accepts an update package of the same or a newer version; older ones only with `admin update apply --allow-downgrade`.
- **The release itself is versioned too:**
  - `RELEASE.json` says which layout it is (`"release_format": 1`, set in `scripts/release.sh`);
  - each update package carries its own format number (`tapkvm-pkg`, `FORMAT`).

  A tool that reads either refuses a format it doesn't know instead of guessing.

## Making a release

```bash
scripts/release.sh status            # version, tag, changelog section, key
scripts/release.sh bump 0.2.0        # Cargo.toml + Cargo.lock + CHANGELOG [0.2.0] - date, commit, tag v0.2.0
scripts/release.sh build             # all targets and the clients → dist/release/0.2.0/
                                     # (with a target list: only those; clients must then already be built for this version, D123)
scripts/release.sh verify dist/release/0.2.0
```

Before tagging, test the build on every supported distribution (D142):

```bash
scripts/release.sh bump 0.2.0 --no-tag   # the release commit, not tagged yet
scripts/check.sh --distros --codeql      # every image: this commit's x86-64 build, packaged by the
                                         # stage (D146), and the upgrade from the previous dist/release/<version>/;
                                         # and code scanning as CI runs it (D164)
scripts/release.sh build --snapshot      # optional: every platform, dist/release/0.2.0-snapshot.<commit>/
scripts/release.sh tag                   # then: build, verify as above
```

- `bump` refuses a version that isn't newer, an empty `[Unreleased]` section, uncommitted changes, or an existing tag. It commits and tags locally; nothing is pushed.
- `build` refuses unless the tree is clean and `HEAD` is tagged `v<version>`, so a release can always be rebuilt from its tag. File times come from the commit time (`SOURCE_DATE_EPOCH`).
- `build --snapshot` builds anything into `dist/release/<version>-snapshot.<commit>/`, marked `"snapshot": true`. Use it for testing, never publish it.
- `--skip-build` reuses the production binaries in `dist/prod/bin/<platform>/` (CI builds those first); naming targets builds only those. The release folder holds only the published files, each in its signed `SHA256SUMS`; `scripts/check.sh` fails on anything else there (D142).

### Before tagging: GitHub's analysis of the commit (D149)

The gate runs on the PC, but GitHub's code scanning (CodeQL) and Dependabot see the code differently, so a release is not tagged until they have looked at the commit it is made from:

1. Push `main` (a fast-forward) with everything for the release finished and committed, and no tag. Only `main` is pushed at this point.
2. Wait for GitHub's CodeQL run on that commit to finish (`gh run list --workflow codeql`) and for Dependabot to refresh.
3. List the open alerts: `gh api "repos/<owner>/<repo>/code-scanning/alerts?state=open&ref=refs/heads/main" --paginate` and `gh api "repos/<owner>/<repo>/dependabot/alerts?state=open" --paginate`.
4. Fix each one in code, with a test, in plain signed commits; push `main` again and check that the alerts closed after the next analysis. An alert that cannot be fixed in code is listed with the reason for the owner. Nothing is dismissed without the owner's OK.
5. Only then run `scripts/release.sh bump` and tag (the steps above and below).

## Publishing: GitHub builds, a draft first (D160)

GitHub builds and signs every file of a release; nothing is built on the PC for it.

1. `scripts/release.sh bump <version>` makes the release commit and the signed tag; push `main` and wait for CI to pass on that commit. It updates README's bold version marks itself; if any other doc line still names the old version (HANDOVER's state line, for example), it stops before the commit with the lines named and the changes kept: reword them, `git commit -am "Release <version>"`, then `scripts/release.sh tag`.
2. Push the tag (`git push origin v<version>`). CI builds everything (Linux and Raspberry Pi packages, Windows, macOS, the Android APK signed with the Android key), signs the checksum lists with the release key, and creates a **draft** release. Devices updating from GitHub never see a draft.
3. Download the draft's files (`gh release download v<version> -D <folder>`), check them (`scripts/release.sh verify <folder>`, `cargo xtask verify-sig` on `SHA256SUMS-desktop`), and install them on the devices (`docs/HANDOVER.md` names them).
4. When the devices work, publish it: `gh release edit v<version> --draft=false --latest`. Then clean up older releases (below).

A draft that shows a fault is deleted with its tag (with the owner's OK), the fault is fixed, and the next version is released.

## What a release folder holds

| File | What |
|---|---|
| `tapkvm-<v>-<target>.tapkvmpkg` | Signed update package per CPU type (*System → Maintenance → Update TapKVM*, `admin update apply`; D89) |
| `tapkvm-server_<v>_<arch>.deb` | The server for Debian, Ubuntu, Raspberry Pi OS: amd64, arm64, armhf (ARMv6 build, runs on every ARM board with a 32-bit OS), riscv64 |
| `tapkvm-server-<v>-<rel>.<arch>.rpm` | The server for Fedora and Enterprise Linux: x86_64, aarch64, armv7hl, riscv64 |
| `tapkvm-client_<v>_<arch>.deb`, `tapkvm-client-<v>-1.<arch>.rpm` | The client (a window program, D144) as a package, with the full-screen launcher `tapkvm-client-kiosk` (D131): deb amd64, arm64, armhf; rpm x86_64, aarch64, armv7hl. Needs glibc 2.36 or newer (Debian 12 bookworm or newer). `tapkvm-client-compat_<v>_<arch>.deb` and `tapkvm-client-compat-<v>-1.<arch>.rpm` are the same client linked for glibc 2.17, for older systems (D153: Rocky Linux 8, Ubuntu 18.04, Debian 10 and newer); the two replace each other. It replaces 1.0.14's `tapkvm-viewer` package and keeps its settings. No client for ARMv6 or RISC-V |
| `tapkvm-client-<v>-linux-x86_64.tar.gz`, `…-linux-aarch64.tar.gz`, `…-linux-armv7.tar.gz` | The Linux client alone, no install (folder `tapkvm-client-<v>-linux-<arch>/`): x64 and ARM cross-built in the build container (glibc 2.36+); `…-linux-<arch>-compat.tar.gz` the same linked for glibc 2.17 (D153) |
| `tapkvm-client-<v>-windows-x64.zip`, `…-windows-arm64.zip` | The Windows client: `tapkvm-client.exe`, `install.ps1`, icon, notices (D126; called `tapkvm-viewer-…` from 1.0.8 to 1.0.14) |
| `tapkvm-<v>-raspberry-pi-3b-and-up.tar.gz` | Server .deb, update package, client .deb and client tarball for a Pi 3B, 3B+, 4, 5 and Zero 2 W, 64-bit and 32-bit, in one download (D130). The same files as elsewhere in the folder |
| `PLATFORMS.md` | Which file is for which device |
| `TapKVM-<v>-macos-apple-silicon.dmg` | The macOS client app, Apple Silicon only (D147: no Intel or universal build; `release.sh` and `macos-release-files.sh` stop on such a folder). Only when `dist/prod/bin/macos-*/` hold this version, made on a Mac with `scripts/build-macos.sh` and copied to the release machine before `release.sh build` (or build the release on the Mac) |
| `tapkvm-<v>-sbom.cdx.json` | CycloneDX list of every crate |
| `RELEASE-NOTES.md` | The version's `CHANGELOG.md` section |
| `RELEASE.json` | Version, tag, commit, time, release format, and every file with kind, target, size and SHA-256 |
| `SHA256SUMS`, `SHA256SUMS.sig` | Checksums, signed with the release key (`cargo xtask verify-sig`) |

All three package kinds carry the same files. The server packages install the complete installer tree into `/usr/share/tapkvm/`: the scripts with their steps, `deploy/`, the board and OS profiles, the update keys and the docs (`cargo xtask release-tree`). So `sudo /usr/share/tapkvm/setup-pi.sh` works the same from a .deb, an .rpm or a checkout. The desktop apps (macOS, Windows, Linux GUI) are built natively by CI and attached next to the folder.

## The signing key

- `cargo xtask release-key` makes it once: the private key goes to `~/.config/tapkvm/release-key.pk8` (0600); the public key goes to `deploy/update-keys/tapkvm-release-<id>.pub`, which is committed and installed on every device.
- The same key signs update packages and `SHA256SUMS`.
- **Keep the private key offline and backed up.** Whoever has it can make updates every device installs.
- CI reads it from the secret `TAPKVM_RELEASE_KEY_B64` (`base64 -w0 ~/.config/tapkvm/release-key.pk8`), or locally from `TAPKVM_RELEASE_KEY=/path`.
- **Changing the key:** add the new `.pub`, make a release signed with the **old** key (so devices learn the new one), then remove the old `.pub` in a later release.
- Someone building TapKVM for themselves makes their own key the same way; their devices then trust only their builds.
- **Made automatically when missing (D118):** `scripts/release.sh bump` and `build` run `cargo xtask release-key` if there is no key (never in CI), commit the new public key with the release, and refuse a key that doesn't match a committed public key. Back the new private key up at once.
- **Current key:** `260d2e28c178dc3c` (made 2026-12-12 for 1.0.0). The key from before the rename (`ec760ce87d39cd4e`) is retired: no longer trusted by anything built since; its private half is kept at `~/.config/tapkvm/retired/` and can be deleted.

## The Android key (D160)

The APK in a release is signed with the project's Android key. Android installs an update of the app only when it is signed with the same key as the installed one, so this key is the app's identity for good: losing it means every phone has to uninstall the app before taking a new release.

- The owner makes it once, on their own computer, and chooses its password (keytool asks for it twice):

  ```bash
  keytool -genkeypair -keystore ~/.config/tapkvm/android-release.keystore -storetype PKCS12 -alias tapkvm -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=TapKVM"
  ```

- Back up the keystore file and its password together, offline.
- CI signs with it on a tag. The owner gives it to CI as two repository secrets (the second command asks for the password):

  ```bash
  base64 -w0 ~/.config/tapkvm/android-release.keystore | gh secret set TAPKVM_ANDROID_KEYSTORE_B64 -R jahkd/TapKVM
  ```

  ```bash
  gh secret set TAPKVM_ANDROID_KEYSTORE_PASS -R jahkd/TapKVM
  ```

- Without the secrets a tag's `android` job fails and nothing is published; branches and pull requests keep using a test key.
- Locally, `TAPKVM_ANDROID_KEYSTORE=~/.config/tapkvm/android-release.keystore` and `TAPKVM_ANDROID_KEYSTORE_PASS` make `scripts/build-android.sh` sign with it (`VARIANT` then says `signed=release`).

## Checks

- `scripts/package.sh verify-deb amd64` and `verify-rpm amd64` install the packages in clean Debian and Rocky Linux containers, check the units, users and the complete installer tree, then remove them.
- `scripts/test-distros.sh` does that on every supported distribution (`scripts/lib/distro-images.txt`): the unit tests on the plain image, the .deb, .rpm or update package, the upgrade from the previous release with settings and data kept, and the installer's package step. CI runs it as a matrix (`distros`), the release waits for it.
- `scripts/release.sh verify DIR` also runs `scripts/lib/check-versions.sh --release DIR`: one version in every binary, package and manifest, and LICENSE and the notices in every package.
- `scripts/release.sh verify DIR` re-checks every checksum, the signature and the release format.
- CI does all of this on every push; on a tag it also builds the signed folder and publishes it (`.github/workflows/ci.yml`).

## Publishing on GitHub (D133)

Devices can update from the project's GitHub releases (System → Maintenance → Update TapKVM → *From GitHub releases*). For that a release must be tagged `v<version>` and carry the `.tapkvmpkg` files from the release folder under their own names (`tapkvm-<version>-<target>.tapkvmpkg`); a device picks the one for its exact target. The packages are signed as usual: devices check the signature, not GitHub.

### Cleaning up older releases (temporary policy, D149)

While the project stabilises, only the latest release is kept. After a release is published and verified (its file list, `cargo xtask verify-sig` on `SHA256SUMS` and `SHA256SUMS-desktop`, and the checksums of the downloaded files), delete every older GitHub release and every older tag, on GitHub and in the local clone:

- list them first (`gh release list`, `git ls-remote --tags origin`) and keep the list for the devlog;
- `gh release delete <tag> --cleanup-tag --yes` for each release, `git push origin --delete <tag>` for a tag with no release, `git tag -d <tag>` locally;
- never the newest tag, and never `main`.

This stays until the owner says otherwise; then this section changes.

### macOS files built on a Mac

CI builds the macOS files on GitHub's macOS runners (job `macos-arm64`, the Apple Silicon set). When GitHub gives no macOS runner (as on a CI run before 1.0.15: "The job was not acquired by Runner of type hosted even after multiple attempts"), the owner may decide to build them on a Mac for that one release; the next release goes back to CI.

Such a build ends as `abandoned` (GitHub shows it as cancelled), and the job `macos` fails and says that GitHub gave it no runner (D151). Re-running the failed jobs later works when a runner is given; setting the variable and re-running the same tag does not publish, because the release job does not run when a job it needs was skipped (D148).

1. Before pushing the tag, set the repository variable that skips the macOS build: `gh variable set MACOS_BUILT_LOCALLY --body 1`. The release then waits for everything but macOS (the job `macos` passes and says so). The release job runs although the macOS build was skipped (D148); it still stops when any job it needs failed, was cancelled, was skipped or ended abandoned (GitHub gave it no runner, D151), and the workflow test checks that condition.
2. Push the tag. CI publishes the release without the macOS files; `SHA256SUMS-desktop` lists the Windows zips only.
3. On the Mac, in a checkout of the tag (`git fetch --tags && git checkout v<version>`):
   - `scripts/build-macos.sh --check`
   - `scripts/build-macos.sh` (builds the Apple Silicon set of the client (D147), starts it, checks the signature and disk image; no server on macOS, D143)
   - `scripts/macos-release-files.sh <folder>`: the one disk image, `TapKVM-<version>-macos-apple-silicon.dmg` (D147), under the name the release lists, the same script CI runs.
4. Copy the disk image to the machine with the release key (`~/.config/tapkvm/release-key.pk8`).
5. There, in a folder with the disk image:
   - `gh release download v<version> -p SHA256SUMS-desktop`
   - `sha256sum -- TapKVM-*-macos-*.dmg >> SHA256SUMS-desktop`
   - `cargo xtask sign "$PWD/SHA256SUMS-desktop"`, then `cargo xtask verify-sig "$PWD/SHA256SUMS-desktop"` (run from the checkout)
   - `gh release upload v<version> TapKVM-*-macos-*.dmg SHA256SUMS-desktop SHA256SUMS-desktop.sig --clobber`
6. Delete the variable: `gh variable delete MACOS_BUILT_LOCALLY`, so the next release builds macOS on GitHub again.

The build provenance (`gh attestation verify`) covers only the files CI built; the macOS files of such a release are covered by the signed `SHA256SUMS-desktop`.
