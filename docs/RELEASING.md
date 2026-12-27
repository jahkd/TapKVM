# Release process for TapKVM (D90)

The server and the clients have separate releases (D179, D190). One command makes a release of one part, for every CPU type. If both parts have the same version, a third release has the files of both ([The joint release](#the-joint-release-d199)).

| | Server | Clients |
|---|---|---|
| What | the server, the admin page, the command line, the keyboard-bridge firmware | the desktop client and the Android app |
| The version is in | `crates/tapkvm-server/Cargo.toml` (the firmware has the same) | `crates/tapkvm-client/Cargo.toml` and `android/Cargo.toml` (always equal) |
| Tag | `server-v1.4.0` | `client-v1.4.0` |
| Changelog | `CHANGELOG-server.md` | `CHANGELOG-client.md` |
| Folder | `dist/release/server-1.4.0/` | `dist/release/client-1.4.0/` |

`scripts/lib/version.sh server` (or `client`) prints the version. The shared crates (`tapkvm-proto`, `tapkvm-reach`, `tapkvm-pkg` and others) stay at 1.3.0: they are in no file name, and no program shows them.

**When a change is in shared code**, find which programs change. Write an entry in the changelog of each part that changes. Release both parts if both need the change.

## Versions

- **SemVer** (`MAJOR.MINOR.PATCH`, pre-releases `1.2.0-rc.1`). Every binary (`--version`), package, file name, tag and changelog section of a part follows its version. `scripts/lib/check-versions.sh` checks this.
- **What bumps what:**
  - **MAJOR:** an app and a box must change at the same time. Then release both parts. Examples: an incompatible stream protocol (`tapkvm-proto`), a database change that cannot migrate automatically, or a removed API or setting.
  - **MINOR:** new features, new settings, new boards or distributions, new API routes.
  - **PATCH:** fixes only.
- **Pre-releases** sort before their release everywhere: `.deb` uses `1.2.0~rc.1`, `.rpm` uses `Release: 0.rc.1`. A device accepts an update package of the same or a newer version. It accepts an older one only with `admin update apply --allow-downgrade`.
- **The release itself has a version too:**
  - `RELEASE.json` tells which layout it is (`"release_format": 1`, set in `scripts/release.sh`).
  - Each update package has its own format number (`tapkvm-pkg`, `FORMAT`).

  A tool that reads either one refuses a format that it does not know. It does not guess.

## Make a release

`PART` is `server` or `client`.

```bash
scripts/release.sh status                # both parts: version, tag, changelog section, key
scripts/release.sh bump PART 1.4.0       # version, lock files, changelog [1.4.0] - date, commit, tag PART-v1.4.0
scripts/release.sh build PART            # every platform of the part → dist/release/PART-1.4.0/
scripts/release.sh verify dist/release/PART-1.4.0
```

Before you tag, test the build on every supported distribution (D142):

```bash
scripts/release.sh bump PART 1.4.0 --no-tag   # the release commit, not tagged yet
scripts/check.sh --distros --codeql           # every image: this commit's x86-64 build, packaged by the
                                              # stage (D146), and the upgrade from the previous release of each
                                              # part in dist/release/; and code scanning as CI runs it (D164)
scripts/release.sh build PART --snapshot      # optional: dist/release/PART-1.4.0-snapshot.<commit>/
scripts/release.sh tag PART                   # then push the tag ("Publication", below)
```

- `bump` refuses a version that is not newer, an empty `[Unreleased]` section, uncommitted changes, or an existing tag. It changes only its part. It commits and tags locally. It pushes nothing.
- `build` refuses unless the tree is clean and `HEAD` has the tag of the part and version. Thus you can always build a release again from its tag. File times come from the commit time (`SOURCE_DATE_EPOCH`).
- `scripts/check.sh` compares the tests with the last release tag (docs/TESTING.md §1b). After a tag, remove the lines in `scripts/lib/test-exceptions.txt`. If the second part gets its tag on a later commit, remove them before that tag.
- `build --snapshot` builds anything, marked `"snapshot": true`. Use it for tests. Never publish it.
- `--skip-build` uses the production binaries in `dist/prod/bin/<platform>/` again (CI builds those first). If you name targets (server only), it builds only those. The release folder holds only the published files, each in its signed `SHA256SUMS`. `scripts/check.sh` fails on all other files there (D142).

### Before you tag: the GitHub analysis of the commit (D149)

The gate runs on the PC. But the GitHub code scanning (CodeQL) and Dependabot see the code differently. Thus you tag a release only after they examine its commit:

1. Push `main` (a fast-forward) with all work for the release committed, and no tag. Push only `main` at this point.
2. Wait until the GitHub CodeQL run on that commit is complete (`gh run list --workflow codeql`) and the Dependabot refresh is complete.
3. List the open alerts: `gh api "repos/<owner>/<repo>/code-scanning/alerts?state=open&ref=refs/heads/main" --paginate` and `gh api "repos/<owner>/<repo>/dependabot/alerts?state=open" --paginate`.
4. Fix each alert in code, with a test, in plain signed commits. Push `main` again. Make sure that the alerts closed after the next analysis. If you cannot fix an alert in code, list it with the reason for the owner. Dismiss no alert without the OK of the owner.
5. Only then tag (the steps below).

**The checks of CI, on the computer first (D184).** The gate of a push does not have these. Do them before the tag, because a tag that fails costs a full build on GitHub:

- `scripts/check.sh --coverage --no-deny`
- `scripts/build-all.sh`, then `scripts/package.sh all`
- `scripts/test-distros.sh --pkgs dist/prod/packages --prev <folder with the last release of each part>`
- `scripts/test-client-floor.sh` (client only)
- `scripts/test-arm-packages.sh`: the ARM packages of the server and the client
- the end-to-end suite, `tests/e2e/split-updates.sh` and `tests/e2e/moved-box.sh` (docs/TESTING.md)
- each fuzz target for 30 seconds (`fuzz/`)

The tests of the client on Windows and macOS run only on GitHub, on the tag. On this computer, that code only compiles (`scripts/lib/check-windows.sh`, `check-macos.sh`). If a change touches it, run `cargo test -p tapkvm-client` on a Mac or a Windows computer first.

## Publication: GitHub builds, a draft first (D160)

GitHub builds and signs every file of a release. The PC builds nothing for it. It builds the production variant only. Development builds (`--variant dev`) are for local tests, and no release has them (D181).

1. `scripts/release.sh bump PART <version> --no-tag` makes the release commit. Do the checks of CI on the computer ("Before you tag", above). Then push `main`, wait for code scanning, and make the tag with `scripts/release.sh tag PART` (Git signs it only if `tag.gpgSign` is on). `bump` updates the bold version marks in README itself. If another doc line still names the old version (for example the state line in HANDOVER), it stops before the commit. It names the lines and keeps the changes. Change these lines, run `git commit -am "Release PART <version>"`, then run `scripts/release.sh tag PART`.

   `tag` refuses if other work came after the release commit, because the release would not have it. Do these steps:
   - Move the entries from `[Unreleased]` into the section of the version, and correct its date.
   - Do the checks again.
   - Commit with the subject `Release PART <version>`. If there is nothing to change, use `git commit --allow-empty`.
   - Run `tag` again.
2. Push the tag (`git push origin PART-v<version>`). For a server tag, CI does not run the jobs that make only client files (Windows, macOS, Android). For a client tag, it runs all jobs, and signs the Android APK with the Android key. CI signs the checksum lists with the release key and creates a **draft** release. Devices that update from GitHub never see a draft.
3. Download the files of the draft (`gh release download PART-v<version> -D <folder>`). Check them (`scripts/release.sh verify <folder>`). Install them on the devices (`docs/HANDOVER.md` names them).
4. When the devices work, publish the release: `scripts/release.sh publish PART`. The command leaves "Latest" on the newest joint release (below) and stops with an error if it is not there. The older releases stay (below).

If a draft shows a fault, delete it with its tag (with the OK of the owner). Then fix the fault and release the next version.

## The joint release (D199)

If the server and the clients have the same version, make one more release with the files of both. Its tag is `v<version>`, and GitHub shows it as "Latest". Nothing is built for it. The script takes the two releases from GitHub, which can still be drafts.

1. Finish the drafts of both parts and check them ("Publication", above). To do the checks only one time, make the two release commits directly one after the other:
   1. `scripts/release.sh bump server <version> --no-tag`
   2. `scripts/release.sh bump client <version> --no-tag`
   3. Do the checks, push `main` and wait for code scanning.
   4. `scripts/release.sh tag server` and `scripts/release.sh tag client`. Each tag goes on the release commit of its part.
2. Make the tag: `scripts/release.sh tag joint`. It goes on the newer commit of the two parts.
3. Push the tag: `git push origin v<version>`. It starts no build.
4. Make the draft: `scripts/release.sh joint <version>`. The script does these steps:
   1. It compares the three tags here and at GitHub.
   2. It downloads both releases, and checks the checksums, signatures, versions and commits.
   3. It copies the files byte for byte into `dist/release/<version>/`.
   4. It writes the notes, `RELEASE.json` and `SHA256SUMS`, and signs the list with the release key.
   5. It makes the draft at GitHub.
5. Download that draft into a new folder and check it: `scripts/release.sh verify <folder>`.
6. Publish the parts: `scripts/release.sh publish server` and `scripts/release.sh publish client`.
7. Publish the joint release: `scripts/release.sh publish joint`. This makes it "Latest". The command refuses a draft if its files are not those of the two parts at GitHub now.

The script refuses two different versions, and a pre-release. It also refuses a file that no signed list names, and two different files with one name.

If you make a part again while the joint release is a draft, make the joint release again too. Never do this after it is public:

1. Delete the joint draft at GitHub: `gh release delete v<version>`.
2. Delete the folder `dist/release/<version>/`.
3. If the newer part is on another commit now, delete the joint tag here and at GitHub: `git tag -d v<version>` and `git push origin :refs/tags/v<version>`. Then do steps 2 and 3 above again.
4. Continue with step 4 above.

A later release of one part gets no joint release. "Latest" then stays where it is.

## What a release folder holds

The update packages and the `tapkvm-server` files are in a server release. The other packages, archives and the disk image are in a client release. Both have the last five rows of the table.

| File | What |
|---|---|
| `tapkvm-<v>-<target>.tapkvmpkg` | Signed update package per CPU type (*System → Maintenance → Update TapKVM*, `admin update apply`, D89) |
| `tapkvm-server_<v>_<arch>.deb` | The server for Debian, Ubuntu, Raspberry Pi OS: amd64, arm64, armhf (ARMv7 and newer, D194), riscv64 |
| `tapkvm-server-<v>-<rel>.<arch>.rpm` | The server for Fedora and Enterprise Linux: x86_64, aarch64, armv7hl, riscv64 |
| `tapkvm-hid-bridge-<v>-pico.uf2`, `…-pico2.uf2` | The keyboard and mouse bridge for a Raspberry Pi Pico and a Pico 2 (D202), with the version of the server. `scripts/build-firmware.sh` makes them. After 1.4.0, `release.sh verify` refuses a server or joint release without both files |
| `tapkvm-hid-bridge-<v>-licenses.txt` | The licence texts of the parts in the bridge firmware. The UF2 files must have it with them |
| `tapkvm-client_<v>_<arch>.deb`, `tapkvm-client-<v>-1.<arch>.rpm` | The client (a window program, D144) as a package, with the full-screen launcher `tapkvm-client-kiosk` (D131). The deb is for amd64, arm64, armhf, the rpm for x86_64, aarch64, armv7hl. Needs glibc 2.35 or newer (Debian 12, Ubuntu 22.04 or newer). `tapkvm-client-compat_<v>_<arch>.deb` and `tapkvm-client-compat-<v>-1.<arch>.rpm` are the same client linked for glibc 2.17, for older systems. These are Rocky Linux 8, Ubuntu 18.04, Debian 10 and newer (D153). Each of the two replaces the other. It replaces the `tapkvm-viewer` package of 1.0.14 and keeps its settings. No client for ARMv6 or RISC-V |
| `tapkvm-client-<v>-linux-x86_64.tar.gz`, `…-linux-aarch64.tar.gz`, `…-linux-armv7.tar.gz` | The Linux client alone, no install (folder `tapkvm-client-<v>-linux-<arch>/`). x64 and ARM are cross-built in the build container (glibc 2.35 or newer). `…-linux-<arch>-compat.tar.gz` is the same, linked for glibc 2.17 (D153) |
| `tapkvm-client-<v>-windows-x64.zip`, `…-windows-arm64.zip` | The Windows client: `tapkvm-client.exe`, `install.ps1`, icon, notices (D126). From 1.0.8 to 1.0.14 the name was `tapkvm-viewer-…` |
| `TapKVM-<v>-macos-apple-silicon.dmg` | The macOS client app, Apple Silicon only (D147: no Intel or universal build). `release.sh` and `macos-release-files.sh` stop on such a folder. Only when `dist/prod/bin/macos-*/` hold this version. A Mac makes them with `scripts/build-macos.sh`. Copy them to the release machine before `release.sh build` (or build the release on the Mac, with the GNU versions of `tar`, `install`, `du` and `sed`) |
| `PLATFORMS.md` | Which file is for which device |
| `tapkvm-<part>-<v>-sbom.cdx.json` | CycloneDX list of every crate |
| `RELEASE-NOTES.md` | The section of the version in the changelog of the part |
| `RELEASE.json` | Part, version, tag, commit, time, release format, and every file with kind, target, size and SHA-256 |
| `SHA256SUMS`, `SHA256SUMS.sig` | Checksums, signed with the release key (`cargo xtask verify-sig`) |

All three package kinds have the same files. The server packages install the complete installer tree into `/usr/share/tapkvm/`. This tree has the scripts with their steps, `deploy/`, the board and OS profiles, the update keys and the docs (`cargo xtask release-tree`). So `sudo /usr/share/tapkvm/setup-pi.sh` works the same from a .deb, an .rpm or a checkout. For a client, CI adds the macOS disk image and the Android APK next to the folder: `tapkvm-android-<v>.apk` (D160).

A second signed list, `SHA256SUMS-desktop`, covers these files and the Windows zips.

## The signing key

- `cargo xtask release-key` makes it once. The private key goes to `~/.config/tapkvm/release-key.pk8` (0600). The public key goes to `deploy/update-keys/tapkvm-release-<id>.pub`, which is committed and installed on every device.
- The same key signs update packages and `SHA256SUMS`.
- **Keep the private key offline and make a backup.** A person who has it can make updates that every device installs.
- CI reads it from the secret `TAPKVM_RELEASE_KEY_B64` (`base64 -w0 ~/.config/tapkvm/release-key.pk8`), or locally from `TAPKVM_RELEASE_KEY=/path`.
- **Key change:** add the new `.pub`. Make a release of each part signed with the **old** key, so devices learn the new one. Then remove the old `.pub` in a later release.
- A person who builds TapKVM for themselves makes their own key the same way. Their devices then trust only their builds.
- **Made automatically when missing (D118):** if there is no key, `scripts/release.sh bump` and `build` run `cargo xtask release-key` (never in CI). They commit the new public key with the release. They refuse a key that does not match a committed public key. Make a backup of the new private key at once.
- **Current key:** `260d2e28c178dc3c` (made 2026-12-12 for 1.0.0). The key from before the rename (`ec760ce87d39cd4e`) is retired. Nothing built since then trusts it. Its private half is in `~/.config/tapkvm/retired/`, and you can delete it.

## The Android key (D160)

The project's Android key signs the APK in a release. Android installs an update of the app only when the same key signed the installed app. Thus this key is the permanent identity of the app. If the key is lost, every phone must uninstall the app before it can get a new release.

- The owner makes it once, on their own computer, and chooses its password (keytool asks for it two times):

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

- Without the secrets, the `android` job of a tag fails and nothing is published. Branches and pull requests continue to use a test key.
- Locally, `TAPKVM_ANDROID_KEYSTORE=~/.config/tapkvm/android-release.keystore` and `TAPKVM_ANDROID_KEYSTORE_PASS` make `scripts/build-android.sh` sign with it (`VARIANT` then says `signed=release`).

## Checks

- `scripts/package.sh verify-deb amd64` and `verify-rpm amd64` install the packages in clean Debian and Rocky Linux containers, check the units, users and the complete installer tree, then remove them.
- `scripts/test-distros.sh` does that on every supported distribution (`scripts/lib/distro-images.txt`). It runs the unit tests on the plain image and installs the .deb, .rpm or update package. It tests the upgrade from the previous release with settings and data kept. It also tests the package step of the installer, and the whole installer with systemd (D156). CI runs it as a matrix (`distros`), and the release waits for it.
- `scripts/release.sh verify DIR` also runs `scripts/lib/check-versions.sh --release DIR`: one version in every binary, package and manifest, and LICENSE and the notices in every package. A file of the other part is an error.
- `scripts/release.sh verify DIR` checks every checksum, both signed lists and the release format again. A file that no list names is an error.
- CI does all of this on a release tag and on a pull request. On a tag, it also builds the signed folder and makes a draft release with it (`.github/workflows/ci.yml`). A push to `main` starts only code scanning (D184). To start CI by hand: `gh workflow run ci`.

## GitHub releases as an update source (D133)

Devices can update from the GitHub releases of the project (System → Maintenance → Update TapKVM → *From GitHub releases*). For that, a release must have the tag `server-v<version>`. It must also have the `.tapkvmpkg` files from the release folder under their own names (`tapkvm-<version>-<target>.tapkvmpkg`). A device picks the file for its exact target. The packages are signed as usual: devices check the signature, not GitHub.

The desktop client and the Android app also install their updates from these releases (D170, D171). They look for the tags `client-v<version>`. They need the client files and the APK under the names in the table and the text above. They also need the two checksum lists with their signatures.

### "Latest" on GitHub is the newest joint release (D179, D199)

Programs from before 1.3.0 look only at the release that GitHub marks "Latest". They need the files of both parts there. Thus "Latest" is always the newest public joint release. Newer programs find the releases of their part, and they look at "Latest" when their part has nothing newer. Thus:

- Never delete the newest joint release or its tag. The owner removed `v1.3.0` on 2026-12-27, after `v1.5.0` was public.
- Never mark the release of one part "Latest". CI and `scripts/release.sh publish server` (or `client`) use `make_latest: false` and `--latest=false`. If such a release becomes "Latest", `publish` names the command that puts it right.
- Only `scripts/release.sh publish joint` moves "Latest".
- No workflow starts on a tag `v<version>`. `scripts/lib/test-ci.sh` checks this.

A Raspberry Pi Zero, Zero W or 1 with a version from before 1.3.0 finds no package in a joint release after 1.3.2 (D194). GitHub has no files of 1.3.2 now. Its source is the commit `f5f29bb` in `main`.

A 32-bit Pi 2, 3, 4 or Zero 2 W with the server `.deb` from before 1.3.0 also finds no package there. That `.deb` had the ARMv6 build, and such a build does not take an ARMv7 package. Install the new `tapkvm-server_<version>_armhf.deb` one time by hand. Then updates work again.

If the separate lookup has a fault, one more joint release can reach every program.

### Older releases stay

From 1.1.4, older GitHub releases and their tags stay. Do not delete them when a new release of either part is published. The temporary removal policy of D149 (only the latest release stays) applied up to 1.1.2.

This policy stays until the owner changes it. Then this section changes.

### macOS files built on a Mac

CI builds the macOS files on the GitHub macOS runners (job `macos-arm64`, the Apple Silicon set, on macOS 27). When that build does not succeed, the job `macos-arm64-fallback` runs the same steps on macOS 26 (D168). Sometimes GitHub gives no macOS runner to either of them. This occurred before 1.0.15 and for each tag with macOS files from 1.1.3 to `client-v1.5.1` ("The job was not acquired by Runner of type hosted even after multiple attempts"). Then the owner can decide to build them on a Mac for that one release. The next release goes back to CI.

Such a build ends as `abandoned` (GitHub shows it as cancelled). When both builds end so, the job `macos` fails and says that GitHub gave it no runner (D151). If a runner is available later, run the failed jobs again. Do not set the variable and run the same tag again: the release job is then skipped, and nothing is published (D151). Use the steps in "After the tag" below.

There are two ways: decide before the tag, or finish a release whose tag is already on GitHub.

**Before the tag:**

1. Before you push the tag, set the repository variable that skips the macOS build: `gh variable set MACOS_BUILT_LOCALLY --body 1`. The release then waits for everything but macOS (the job `macos` passes and says so). This is for a client release: a server release has no macOS files. The job `release-client` runs although the macOS build was skipped (D148). It still stops if a job it needs failed, was cancelled, was skipped or ended abandoned. Abandoned means that GitHub gave it no runner (D151). The workflow test checks that condition.
2. Push the tag. CI makes the draft release without the macOS files. `SHA256SUMS-desktop` lists the Windows zips and the Android APK only.
3. On the Mac, in a checkout of the tag (`git fetch --tags && git checkout client-v<version>`):
   - `scripts/build-macos.sh --check`
   - `scripts/build-macos.sh` (builds the Apple Silicon set of the client (D147), starts it, checks the signature and disk image. No server on macOS, D143.)
   - `scripts/macos-release-files.sh <folder>`: the one disk image, `TapKVM-<version>-macos-apple-silicon.dmg` (D147), under the name the release lists, the same script CI runs.
4. Copy the disk image to the machine with the release key (`~/.config/tapkvm/release-key.pk8`).
5. There, in a folder with the disk image:
   - `gh release download client-v<version> -p SHA256SUMS-desktop`
   - `sha256sum -- TapKVM-*-macos-*.dmg >> SHA256SUMS-desktop`
   - `cargo xtask sign "$PWD/SHA256SUMS-desktop"`, then `cargo xtask verify-sig "$PWD/SHA256SUMS-desktop"` (run from the checkout)
   - `gh release upload client-v<version> TapKVM-*-macos-*.dmg SHA256SUMS-desktop SHA256SUMS-desktop.sig --clobber`
6. Check the draft and publish it ("Publication" above). Then delete the variable: `gh variable delete MACOS_BUILT_LOCALLY`, so the next release builds macOS on GitHub again.

The build provenance (`gh attestation verify`, which `gh` 2.46 does not have) covers only the files that CI built. For the macOS files of such a release, the signed `SHA256SUMS-desktop` gives the proof.

**After the tag** (1.1.6, 1.2.0, 1.3.0 and the clients 1.3.2, 1.4.0, 1.5.0 and 1.5.1 were made this way). All jobs passed but macOS, thus CI made no draft:

1. Make sure that only the three macOS jobs did not pass: `gh run view <run>`. If another job failed, find the cause first.
2. Build the disk image on the Mac from the tag (step 3 above). Copy it to the machine with the release key. Keep it out of `dist/`: the gate refuses a release folder that has no signed list.
3. Download the files that CI built, each artifact in its own folder: `gh run download <run> -n <artifact> -D <folder>/<artifact>`. The artifacts are `linux-and-pi`, `android`, `windows-x64` and `windows-arm64`.
4. Put the files in one new folder, as the job `release-client` in `.github/workflows/ci.yml` does:
   - all files of `linux-and-pi/release/client-<version>/`
   - the APK
   - the Windows zips that are not there yet
   - the disk image.
5. In that folder, make the second list: `sha256sum -- *.zip *.dmg tapkvm-android-*.apk > SHA256SUMS-desktop`. Then sign it with `cargo xtask sign` and check it with `cargo xtask verify-sig` (as above).
6. Check the folder: `scripts/release.sh verify <folder>`.
7. Make the draft: `gh release create client-v<version> --draft --latest=false --verify-tag --title client-v<version> --notes-file RELEASE-NOTES.md <files>`. Give it the files that the job `release-client` lists.
8. Download the draft into a new folder. Check the folder again as in step 6, then publish ("Publication" above).

Such a release has no build provenance for any file, because only the job `release-client` makes it. The two signed lists give the proof.
