# Release process for TapKVM (D90)

This page goes from the first check to the work after a release. There are three kinds of release: the server only, the clients only, and a full release. For each kind there is one list of commands below. The details follow in the same order.

## Which release to make

| | Server | Clients | Joint |
|---|---|---|---|
| What | the server, the admin page, the command line, the keyboard-bridge firmware | the desktop client for Windows, macOS and Linux, and the Android app | the files of both parts, copied and not built again (D199) |
| The version is in | `crates/tapkvm-server/Cargo.toml` (the firmware has the same) | `crates/tapkvm-client/Cargo.toml` and `android/Cargo.toml` (always equal) | the two parts, and they must be equal |
| Tag | `server-v1.4.0` | `client-v1.4.0` | `v1.4.0` |
| Changelog | `CHANGELOG-server.md` | `CHANGELOG-client.md` | both |
| "Latest" at GitHub | does not move | does not move | moves to this release |

The server and the clients have separate releases (D179, D190). Use this table to select the kind:

| What changed | Kind of release |
|---|---|
| Only the server, the admin page, the installer or the firmware | [Server only](#server-only) |
| Only an app: Windows, macOS, Linux or Android | [Clients only](#clients-only). All apps have one version, so all of them are in the release |
| A shared crate (`tapkvm-proto`, `tapkvm-reach`, `tapkvm-pkg` and others), and only one part behaves differently | That part only |
| A shared crate, and both parts need the change | [Full](#full-release) |
| The stream protocol, and old and new versions do not work together | Full, with a new MAJOR version |
| Both parts, and one page at GitHub must have all files | Full, with one version for both |
| The parts have different versions, and you want a joint release | First give both parts the same version ([Different times](#parts-that-were-published-at-different-times)) |

Write an entry in the changelog of each part that changes. The shared crates stay at version 1.3.0: they are in no file name, and no program shows them. `scripts/lib/version.sh server` (or `client`) prints the version of a part.

## The commands

Replace `X.Y.Z` with the new version. Do each command after the one above it ended well. The scripts say what is wrong, and most of them print the next command.

Before the first command:

- All work is on `main`, with a commit. The section `[Unreleased]` of the changelog has the changes.
- The secrets and logins are there: `scripts/release-github.sh secrets full` (or `server`, `client`). If something is missing, see [Secrets and logins](#secrets-and-logins).

### Server only

There is no client file, no macOS step and no joint release.

```bash
scripts/release.sh bump server X.Y.Z --no-tag    # version, changelog and release commit
scripts/release-check.sh server                  # the checks of CI on this PC (some hours)
scripts/release-github.sh push-main              # push main, wait for code scanning, list the alerts
scripts/release.sh tag server
scripts/release-github.sh push-tag server        # GitHub starts the build
scripts/release-github.sh wait server            # one line for each job
scripts/release-github.sh check-draft server     # download the draft and check it
# install the files of the draft on the devices, and test them
scripts/release.sh publish server                # "Latest" stays where it is
```

### Clients only

The Windows, macOS, Linux and Android apps are one release. There is no joint release.

```bash
scripts/release.sh bump client X.Y.Z --no-tag
scripts/release-check.sh client
scripts/release-github.sh push-main
scripts/release.sh tag client
scripts/release-github.sh push-tag client
scripts/release-github.sh wait client
# only if "wait" ends with status 3 or 4 (no disk image from GitHub):
scripts/release-macos.sh client <user>@<host>
scripts/release-github.sh make-draft client <disk image>
# then, in each case:
scripts/release-github.sh check-draft client
# install the files of the draft on the devices, and test them
scripts/release.sh publish client                # "Latest" stays where it is
```

### Full release

Both parts get one version. Then the joint release has the files of both, and becomes "Latest".

```bash
scripts/release.sh bump server X.Y.Z --no-tag
scripts/release.sh bump client X.Y.Z --no-tag    # directly after the first one
scripts/release-check.sh full
scripts/release-github.sh push-main
scripts/release.sh tag server
scripts/release.sh tag client
scripts/release-github.sh push-tag full          # both tags in one push
scripts/release-github.sh wait full
# only if "wait" ends with status 3 or 4 (no disk image from GitHub):
scripts/release-macos.sh client <user>@<host>
scripts/release-github.sh make-draft client <disk image>
# then, in each case:
scripts/release-github.sh check-draft server
scripts/release-github.sh check-draft client
# install the files of the drafts on the devices, and test them
scripts/release.sh tag joint
scripts/release-github.sh push-tag joint         # it starts no build
scripts/release.sh joint X.Y.Z                   # the joint draft
scripts/release-github.sh check-draft joint
scripts/release.sh publish server
scripts/release.sh publish client
scripts/release.sh publish joint                 # it is "Latest" now
```

After each kind of release, do the steps in [After a release](#after-a-release).

### A release that this PC and a Mac build (D276)

GitHub needs some hours for all its builds. This way takes only three files from GitHub: the two setup programs for Windows and the signed Android app. This PC and a Mac build the other files. The owner decides which way a release takes.

```bash
scripts/release.sh bump server X.Y.Z --no-tag
scripts/release.sh bump client X.Y.Z --no-tag
scripts/release-here.sh full --mac <user>@<host>             # it stops at the good drafts
# test the files of the drafts, then the same command again:
scripts/release-here.sh full --mac <user>@<host> --publish --device <user>@<box>
```

- One script does all steps, from the tests on the Mac to the joint release. `server` and `client` make only that part.
- The tests of the clients run on the Mac before something goes to GitHub.
- **After a fault,** correct the cause and start the same command again. The steps that ended well do not run again. Each step has a log in `~/.cache/tapkvm/logs/release-here-<kind>-<version>/`.
- A correction in the code is a new commit. If the tags are at GitHub already, it needs a new version.
- When its three files are ready, the script stops the builds of the tags at GitHub. They show "cancelled" there.
- Nothing is public without `--publish`. A new or a missing file in a draft stops the script. If the difference is correct, add `--accept-files`.
- No file of such a release has build provenance. The signed lists give the proof.
- `--device` installs the public server on a box with `scripts/update-device.sh`. You can also start that script alone. It checks the signature, installs the package, and waits for the server. Then it updates a connected Pico over the serial wires.

### Which command changes something

| Command | What it changes |
|---|---|
| `scripts/release-check.sh`, `scripts/release-macos.sh`, `scripts/release-github.sh alerts`, `wait`, `check-draft`, `secrets` | Nothing at GitHub |
| `scripts/release.sh bump`, `tag` | Commits and tags on this PC. They push nothing |
| `scripts/release-github.sh push-main`, `push-tag` | They push main or a tag. The pre-push hook does the full gate first |
| `scripts/release-github.sh make-draft`, `scripts/release.sh joint` | They make a draft. Only people who can write to the repository see it, and no device does |
| `scripts/release-github.sh take-files`, `stop-build` | They stop the builds of a tag at GitHub |
| `scripts/release.sh publish` | It makes a draft public |
| `scripts/release-here.sh` | All of the above. It publishes only with `--publish` |
| `scripts/update-device.sh` | The server on that device, and the firmware of its Pico |

No script deletes a release or a tag.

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

## The release commit

- `scripts/release.sh status` shows both parts: version, tag, changelog section and public key.
- `bump` changes only its part: the version, the lock files and the changelog. It makes the commit "Release PART X.Y.Z". It refuses a version that is not newer, an empty `[Unreleased]` section, uncommitted changes, or a tag that exists.
- `bump server` also signs the firmware of the Pico again with the release key (`firmware/signed/`, D248). The release refuses a signed file that does not come from these sources.
- `bump` updates the bold version marks in README itself. If another line of the documents still names the old version, it stops before the commit and names the line. Correct the line. Then do `git commit -am "Release PART X.Y.Z"`.
- `tag` refuses if other work came after the release commit, because the release would not have it. Do these steps:
  1. Move the entries from `[Unreleased]` into the section of the version, and correct its date.
  2. Do the checks again.
  3. Commit with the subject `Release PART X.Y.Z`. If there is nothing to change, use `git commit --allow-empty`.
  4. Do `tag` again.
- For a full release, make the two release commits directly one after the other. Then you do the checks one time, and each tag goes on the commit of its part.
- `scripts/check.sh` compares the tests with the last release tag (docs/TESTING.md §1b). After a tag, remove the lines in `scripts/lib/test-exceptions.txt`. If the second part gets its tag on a later commit, remove them before that tag.

## The database

Do this for each server release, before the release commit (D260):

1. Did the tables change after the last release? Then `db/migrate.rs` must have a new step at the end of `STEPS`. Never change a released step.
2. Make the database of the release before for the tests: `python3 crates/tapkvm-server/src/tests/fixtures/make.py <version>`. First add its tag to `RELEASES` in that file, and set `LAST` there and `LAST_RELEASE` in `tests/upgrade.rs`.
3. Run `cargo test -p tapkvm-server upgrade`. The tests open the database of each older release. They compare its tables with those of a new one. They also do a step back to the release before.
4. `scripts/release-check.sh` installs the release before in a container and updates it.
5. On a device, look at the audit trail after the update. `db.migrated` has the old and the new format. If the format did not change, there is no entry.

If step 3 fails because a fixture is missing, the gate fails too. Do not remove the older fixtures: a box can come from each release.

## Before you tag

### The checks of CI on this PC (D184)

`scripts/release-check.sh server|client|full` runs each check of CI that a PC can do, on the commit that is checked out. The gate of a push does not have all of them. A tag that fails costs a full build at GitHub.

- **The result:** one line for each step, and a log file for each step in `~/.cache/tapkvm/logs/`. The exit status is 0 only if all steps passed.
- **The previous release** for the upgrade tests: the script downloads it from GitHub and checks its signature. To use a folder that you have, give `--prev <folder>`. It must have one amd64 `.deb` and one x86_64 `.rpm` for each part of the release, of an older version. The script does not check the signature of these files.
- **After a correction:** `scripts/release-check.sh full --only build,packages,distros` does only these steps. A step that tests the files in `dist/prod/` refuses the build of another commit. The summary names the steps that did not run. Do the complete run again before the tag.
- **What only GitHub can do** is in the summary: the tests on Windows, the client on Linux for ARM, and the app for macOS. On this PC, that code only compiles. If a change touches it, run the tests on a Mac before the tag: `scripts/release-macos.sh test <user>@<host>`. For Windows, run `cargo test -p tapkvm-client` on such a computer.
- **The list of steps:** `scripts/release-check.sh --list`. If a job in `.github/workflows/ci.yml` has no step there, the gate fails.
- **Programs:** Docker, qemu, cargo-deny and cargo-llvm-cov (`scripts/bootstrap.sh --with-deny --with-coverage`), and cargo-fuzz. The script names a program that is missing.

The code scanning of GitHub also runs here, with `scripts/check.sh --codeql` (D164). The pre-push hook does it if the program is installed.

### The GitHub analysis of the commit (D149)

The code scanning of GitHub and Dependabot see the code differently from the gate on the PC. Thus a release gets its tag only after they examined its commit. GitHub accepts no merge commit on `main`, and the script examines that before the gate. `scripts/release-github.sh push-main` does these steps:

1. It pushes `main` without a tag, and never with force.
2. It waits for the result of code scanning for that commit.
3. It lists the open alerts of code scanning, Dependabot and secret scanning.

If there is an open alert, the command fails, and `push-tag` refuses. Correct each alert in the code, with a test, in plain signed commits. Then push `main` again. If you cannot correct an alert in the code, tell the owner the reason. **Dismiss no alert without the OK of the owner.** `scripts/release-github.sh alerts` shows the list again.

Dependabot needs some minutes after a push. If you changed a dependency, look at the alerts again before the tag.

## The build at GitHub

GitHub builds and signs every file of a release (D160). It builds the production variant only. Development builds (`--variant dev`) are for local tests, and no release has them (D181).

- `push-tag` refuses if the commit is not in `main` at GitHub, if a repository secret is missing, or if there is an open alert. It also refuses if GitHub does not answer one of these questions.
- For a server tag, CI does not run the jobs that make only client files. For a client tag, it runs all jobs.
- When all jobs are good, CI signs the checksum lists and makes a **draft** release. Devices that update from GitHub never see a draft.
- A tag `v<version>` starts no workflow.

`scripts/release-github.sh wait` shows each job when it ends. Its exit status tells what to do:

| Status | Meaning | What to do |
|---|---|---|
| 0 | All jobs are good, and the draft is there | Check the draft |
| 1 | A job failed | Read the log with the command that is shown. For a fault of the network, run the failed jobs again (`gh run rerun <run> --failed`). A fault in the code needs a new version |
| 3 | Only the macOS build is missing: GitHub gave it no runner | [The macOS disk image](#the-macos-disk-image) |
| 4 | Only the macOS build is missing: it ran and failed | Read the log first. If the cause is not in the code, continue as for 3 |

## The macOS disk image

**The rule of the owner:** let the macOS job of GitHub run, each time. Only if it fails, use the disk image of a Mac.

CI builds the disk image on a GitHub runner (job `macos-arm64`, Apple Silicon, macOS 27). The same job tests and builds the app for iPhone and iPad, which is not a file of the release ([IOS.md](IOS.md)). If that build does not succeed, the job `macos-arm64-fallback` runs the same steps on macOS 26 (D168). Often GitHub gives no runner to either of them (D151). GitHub shows such a job as cancelled, and no step of it ran. This occurred before 1.0.15 and for each tag with macOS files from 1.1.3 to `client-v1.5.1`.

Then the build has no draft, but its other files are good. Two commands finish the release:

1. `scripts/release-macos.sh client <user>@<host>` builds the disk image on a Mac.
   - It refuses if GitHub still builds, or made a disk image, or if another job failed.
   - It makes a new folder on the Mac, and gets the tag from GitHub into it.
   - It runs the tests of the client and `scripts/build-macos.sh` there.
   - It refuses the result if a file of the source changed.
   - It copies the disk image and compares the checksums.
   - It removes only its own folder.
2. `scripts/release-github.sh make-draft client <disk image>` makes the draft.
   - It takes the Linux, Windows and Android files from the build at GitHub.
   - It adds the disk image, and signs the second list with the release key of this PC.
   - It checks the folder, and makes the draft as the job `release-client` does.

The Mac needs Apple Silicon, the command-line tools of Apple and Rust from https://rustup.rs. To see if something is missing, run `scripts/build-macos.sh --check` there in a checkout. The SSH login is in [Secrets and logins](#secrets-and-logins).

Files at GitHub that a build made stay for a limited time (90 days by default). After that, `make-draft` cannot get them.

**Do not set the repository variable `MACOS_BUILT_LOCALLY`.** With it, CI does not try the macOS build and makes a draft without a disk image. `push-tag` refuses a client tag while the variable exists. `scripts/build-macos.sh` makes the Apple Silicon set only (D147), and no server (D143).

No file of such a release has build provenance, because only the job `release-client` writes it. The two signed lists give the proof.

## The draft

`scripts/release-github.sh check-draft server|client|joint` downloads the draft into a new folder and names that folder. It checks:

- the checksums, both signed lists and the release format. A file that no list names is an error
- one version in every binary, package and manifest (`scripts/lib/check-versions.sh`), and no file of the other part
- the commit: the release was built from its tag
- the files: the same set as the previous release of that kind. It lists each added and each missing file. If the difference is correct, use `--accept-files`
- the notes: equal to the section in the changelog, in the file and at GitHub
- the build provenance of each file that GitHub built: workflow, tag and commit. The script reads the record at GitHub. `gh attestation verify` of a newer `gh` also checks the signature of the record
- for the joint draft: exactly the files of the two parts.

Then install the files from that folder on the devices, and test them. `scripts/deploy-client.sh <user>@<computer> --release <folder>` installs a client. For a server, install the `.deb` or `.rpm`, or upload the `.tapkvmpkg` on the page *System → Maintenance*. `docs/HANDOVER.md` names the devices.

If a draft has a fault, correct it and release the next version. Ask the owner before you delete a draft and its tag.

`scripts/release.sh publish` makes the draft public and gives it its title. It leaves "Latest" on the newest joint release, and stops with an error if it is not there.

## The joint release (D199)

If the server and the clients have the same version, one more release has the files of both. Its tag is `v<version>`, and GitHub shows it as "Latest". Nothing is built for it.

`scripts/release.sh joint X.Y.Z` does these steps:

1. It compares the three tags here and at GitHub.
2. It downloads both releases, which can be drafts. It checks the checksums, signatures, versions and commits.
3. It copies the files byte for byte into `dist/release/<version>/`.
4. It writes the notes, `RELEASE.json` and `SHA256SUMS`, and signs the list with the release key.
5. It makes the draft at GitHub.

`tag joint` puts the tag on the newer commit of the two parts. `publish joint` refuses if a part is still a draft, or if the files are not those of the two parts at GitHub now.

### Parts that were published at different times

You can make the joint release later, also when both parts are public. The versions must be equal:

```bash
scripts/release.sh tag joint
scripts/release-github.sh push-tag joint
scripts/release.sh joint X.Y.Z
scripts/release-github.sh check-draft joint
scripts/release.sh publish joint
```

The scripts read the versions from the project folder. If a part has a newer version on `main` now, check out the newer one of the two tags first (`git checkout client-vX.Y.Z`). Both parts must have the version `X.Y.Z` at that commit.

A joint release is not possible in these cases, and the scripts refuse it:

- **The versions are different**, for example server 1.6.1 and clients 1.6.0. Release the clients as 1.6.1 too, and write in their changelog that only the number changed. Then make the joint release 1.6.1. Without it, "Latest" stays on the last joint release, and this is correct.
- **One part had a newer version before the other part got this one.** For example, server 1.6.1 came before clients 1.6.0. Then no commit has both parts with version 1.6.0. Release the clients as 1.6.1 too, and make the joint release 1.6.1.
- **The version is a pre-release.** No program takes one.
- **A newer joint release is public.** "Latest" never goes back.
- **The two tags are on different branches.** The parts need one line of commits.

### If a part is made again

If you make a part again while the joint release is a draft, make the joint release again too. Never do this after it is public. No script deletes something, so do these steps by hand, with the OK of the owner:

1. Delete the joint draft at GitHub: `gh release delete v<version>`.
2. Delete the folder `dist/release/<version>/`.
3. If the newer part is on another commit now, delete the joint tag here and at GitHub: `git tag -d v<version>` and `git push origin :refs/tags/v<version>`. Then make and push the joint tag again.
4. Continue with `scripts/release.sh joint`.

## After a release

1. **Notes.** Update the numbers in `README.md` and `docs/TESTING.md` (tests, coverage). Update `docs/HANDOVER.md` (state and next steps), and write the day in `docs/devlog/`. Remove the lines in `scripts/lib/test-exceptions.txt`.
2. **Push the notes:** `scripts/release-github.sh push-main`.
3. **Update the devices.** They find the release with *System → Maintenance → Update TapKVM*, and the apps with their own update. For a device from the PC, use `scripts/update-device.sh <user>@<host>`: it installs the public release and updates a connected Pico. Then check it with `scripts/pi-smoke.sh <user>@<host>`.
4. **Free space.** `scripts/clean-stale.sh --after-release` lists what the release left on this PC, and deletes nothing. `scripts/clean-stale.sh --after-release --delete` deletes the things on that list. It deletes nothing while a build or a test runs. A folder in which a process has a file open stays.

The list has only things of TapKVM, each with its name. These are the downloads of releases, the build folders, `dist/`, and the Docker images and volumes that the scripts made. The toolchains, the tools and all other projects stay. Do not use `docker prune`: it also takes the images of other projects.

## What a release folder holds

The update packages and the `tapkvm-server` files are in a server release. The other packages, archives and the disk image are in a client release. Both have the last five rows of the table.

| File | What |
|---|---|
| `tapkvm-<v>-<target>.tapkvmpkg` | Signed update package per CPU type (*System → Maintenance → Update TapKVM*, `admin update apply`, D89) |
| `tapkvm-server_<v>_<arch>.deb` | The server for Debian, Ubuntu, Raspberry Pi OS: amd64, arm64, armhf (ARMv7 and newer, D194), riscv64 |
| `tapkvm-server-<v>-<rel>.<arch>.rpm` | The server for Fedora and Enterprise Linux: x86_64, aarch64, armv7hl, riscv64 |
| `tapkvm-hid-bridge-<v>-pico.uf2`, `…-pico2.uf2` | The keyboard and mouse bridge for a Raspberry Pi Pico and a Pico 2 (D202), with the version of the server. `scripts/build-firmware.sh` makes them. After 1.4.0, `release.sh verify` refuses a server or joint release without both files |
| `tapkvm-hid-bridge-<v>-arduino.ino` | The same bridge as a sketch for Arduino boards, with its version in the first line. The Arduino IDE builds it for the board |
| `tapkvm-hid-bridge-<v>-licenses.txt` | The licence texts of the parts in the bridge firmware. The UF2 files must have it with them |
| `tapkvm-client_<v>_<arch>.deb`, `tapkvm-client-<v>-1.<arch>.rpm` | The client (a window program, D144) as a package, with the full-screen launcher `tapkvm-client-kiosk` (D131). The deb is for amd64, arm64, armhf, the rpm for x86_64, aarch64, armv7hl. Needs glibc 2.35 or newer (Debian 12, Ubuntu 22.04 or newer). `tapkvm-client-compat_<v>_<arch>.deb` and `tapkvm-client-compat-<v>-1.<arch>.rpm` are the same client linked for glibc 2.17, for older systems. These are Rocky Linux 8, Ubuntu 18.04, Debian 10 and newer (D153). Each of the two replaces the other. It replaces the `tapkvm-viewer` package of 1.0.14 and keeps its settings. No client for ARMv6 or RISC-V |
| `tapkvm-client-<v>-linux-x86_64.tar.gz`, `…-linux-aarch64.tar.gz`, `…-linux-armv7.tar.gz` | The Linux client alone, no install (folder `tapkvm-client-<v>-linux-<arch>/`). x64 and ARM are cross-built in the build container (glibc 2.35 or newer). `…-linux-<arch>-compat.tar.gz` is the same, linked for glibc 2.17 (D153) |
| `tapkvm-client-<v>-windows-x64.zip`, `…-windows-arm64.zip` | The Windows client without an installation. The apps update themselves from it (D126). From 1.0.8 to 1.0.14 the name was `tapkvm-viewer-…` |
| `tapkvm-client-<v>-windows-x64-setup.exe`, `…-windows-arm64-setup.exe` | The setup program for Windows (D219). GitHub makes it from the signed zip and tests it on Windows. To test it before the tag, start the workflow *Windows setup* on `main`: `gh workflow run windows-setup.yml` |
| `TapKVM-<v>-macos-apple-silicon.dmg` | The macOS client app, Apple Silicon only (D147: no Intel or universal build). `release.sh` and `macos-release-files.sh` stop on such a folder. GitHub builds it, or a Mac ("The macOS disk image", below) |
| `PLATFORMS.md` | Which file is for which device |
| `tapkvm-<part>-<v>-sbom.cdx.json` | CycloneDX list of every crate |
| `RELEASE-NOTES.md` | The section of the version in the changelog of the part |
| `RELEASE.json` | Part, version, tag, commit, time, release format, and every file with kind, target, size and SHA-256 |
| `SHA256SUMS`, `SHA256SUMS.sig` | Checksums, signed with the release key (`cargo xtask verify-sig`) |

All three package kinds have the same files. The server packages install the complete installer tree into `/usr/share/tapkvm/`. This tree has the scripts with their steps, `deploy/`, the board and OS profiles, the update keys and the docs (`cargo xtask release-tree`). So `sudo /usr/share/tapkvm/setup-pi.sh` works the same from a .deb, an .rpm or a checkout. For a client, CI adds the macOS disk image and the Android APK next to the folder: `tapkvm-android-<v>.apk` (D160).

A second signed list, `SHA256SUMS-desktop`, covers these files, the Windows zips and the Windows setup programs.

## Local builds of a release folder

GitHub makes the published files. For a test, the PC can make the same folder:

```bash
scripts/release.sh build PART --snapshot      # dist/release/PART-<version>-snapshot.<commit>/
scripts/release.sh build PART                 # from the tag: dist/release/PART-<version>/
scripts/release.sh verify dist/release/PART-<version>
```

- `build` refuses unless the tree is clean and `HEAD` has the tag of the part and version. Thus you can always build a release again from its tag. File times come from the commit time (`SOURCE_DATE_EPOCH`).
- `build --snapshot` builds anything, marked `"snapshot": true`. Use it for tests. Never publish it.
- `--skip-build` uses the production binaries in `dist/prod/bin/<platform>/` again (CI builds those first). If you name targets (server only), it builds only those.
- The release folder holds only the published files, each in its signed `SHA256SUMS`. `scripts/check.sh` fails on all other files there (D142).
- `scripts/package.sh verify-deb amd64` and `verify-rpm amd64` install the packages in clean containers, check them and remove them.
- `scripts/test-distros.sh` does that on every supported distribution, with the upgrade from the previous release and the installer (docs/TESTING.md).
- To start CI by hand: `gh workflow run ci`. A push to `main` starts only code scanning (D184).

## Secrets and logins

The scripts never show a secret. They give it to a program only as a file, in the environment or as input. Other users of a computer can see the command line. Do the same when you type a command: use no secret as an argument, and no `set -x`. Never put a secret in a commit, an issue or a message.

`scripts/release-github.sh secrets server|client|full|joint` says for each one if it is there, and shows no value. For a Mac, add `--mac <user>@<host>`.

Replace `<file>`, `<backup>`, `<key id>`, `<owner>/<repo>` and `<user>@<host>` with your own values. `~/.config/tapkvm/` is the default folder of the scripts.

| Secret or login | For what | How to make or get it | Where it is, file mode | Backup | Check, without a value | If it is lost or leaked |
|---|---|---|---|---|---|---|
| Release signing key | It signs the update packages and the checksum lists. Devices install only what it signed | `cargo xtask release-key` makes it one time. A new maintainer gets the file from the owner, encrypted | `~/.config/tapkvm/release-key.pk8`, mode 0600. Another place: `TAPKVM_RELEASE_KEY=<file>`. The public half is in `deploy/update-keys/` | `gpg --symmetric --output <backup> <file>`, on a disk that is not in the PC | `scripts/release-github.sh secrets server`. The backup: `gpg --decrypt <backup> \| cmp - <file>` | [The release signing key](#the-release-signing-key) |
| Android keystore | It signs the Android app. The key is the permanent identity of the app | [The Android key](#the-android-key-d160). A new maintainer gets the file from the owner, encrypted | A file outside the project, for example `~/.config/tapkvm/android-release.keystore`, mode 0600. A release needs it only at GitHub | As for the signing key. Keep a second copy in another place | `keytool -list -keystore <file>` asks for the password and shows only fingerprints | [The Android key](#the-android-key-d160) |
| Password of the Android keystore | It opens the keystore | You choose it when you make the keystore. A new maintainer gets it from the owner, separate from the file | In a password manager, in no file of this PC | The backup of the password manager | The command above accepts it | Lost: as a lost keystore. Leaked: change it with `keytool -storepasswd -keystore <file>`, and set the two repository secrets again |
| `TAPKVM_RELEASE_KEY_B64`, a repository secret | CI signs with the release key | `base64 -w0 <file> \| gh secret set TAPKVM_RELEASE_KEY_B64 -R <owner>/<repo>` | At GitHub. Nobody can read it again | The key file is the backup | `gh secret list -R <owner>/<repo>` shows the names | Lost: set it again. Leaked: the release key is leaked |
| `TAPKVM_ANDROID_KEYSTORE_B64`, a repository secret | CI signs the Android app | `base64 -w0 <file> \| gh secret set TAPKVM_ANDROID_KEYSTORE_B64 -R <owner>/<repo>` | At GitHub | The keystore file | `gh secret list -R <owner>/<repo>` | Lost: set it again. Leaked: the keystore is leaked |
| `TAPKVM_ANDROID_KEYSTORE_PASS`, a repository secret | CI opens the keystore | `gh secret set TAPKVM_ANDROID_KEYSTORE_PASS -R <owner>/<repo>` asks for the value | At GitHub | The password manager | `gh secret list -R <owner>/<repo>` | Lost: set it again. Leaked: change the password of the keystore |
| Login of `gh` | Push, read alerts and builds, make and publish drafts | `gh auth login`. The account needs the right to write to the repository. The owner gives it | In the keyring of the system, or in `~/.config/gh/hosts.yml`, mode 0600 | None: log in again | `gh auth status >/dev/null 2>&1 && echo ok`. Without the redirection, it shows a part of the token | Lost: log in again. Leaked: revoke it on the *Applications* page in the settings of your GitHub account, then `gh auth logout` and `gh auth login` |
| Git signing key | It signs commits and tags, so that GitHub shows them as verified | `gpg --full-generate-key`. Then `git config user.signingKey <key id>`, `git config tag.gpgSign true` and `git config commit.gpgSign true`. Give GitHub the public half: `gpg --armor --export <key id> \| gh gpg-key add -` | `~/.gnupg/`, mode 0700 | `gpg --export-secret-keys <key id> \| gpg --symmetric --output <backup>` | `gpg --list-secret-keys <key id>` shows ids only. A tag: `git tag -v <tag>` | Lost: make a new one, and leave the old public half at GitHub. Leaked: also revoke the old one (`gpg --gen-revoke <key id>`) and remove it at GitHub |
| SSH access to a Mac | It builds the disk image if GitHub has no macOS runner | On the Mac, turn on *Remote Login*. On the PC: `ssh-keygen -t ed25519`, then `ssh-copy-id <user>@<host>`. Connect one time by hand to accept the host key | `~/.ssh/`, the private file with mode 0600 | None: make a new one | `ssh -o BatchMode=yes <user>@<host> true && echo ok` | Lost: make a new one. Leaked: remove its line in `~/.ssh/authorized_keys` on the Mac |

CI also has a token of its own for each run (`GITHUB_TOKEN`). GitHub makes and removes it.

### The release signing key

- The same key signs the update packages and `SHA256SUMS`. A person who has it can make updates that every device installs. Keep the private key and its backup offline when you do not release.
- **Current key:** `260d2e28c178dc3c` (made 2026-12-12 for 1.0.0). This id is public. The key from before the rename (`ec760ce87d39cd4e`) is retired, and nothing built since then trusts it.
- **Made automatically when missing (D118):** if there is no key, `scripts/release.sh bump` and `build` run `cargo xtask release-key` (never in CI). They commit the new public key with the release. They refuse a key that does not match a committed public key. Make a backup of the new private key at once. If you must have the key of the project, stop there: devices do not trust a new one.
- **Key change:** add the new `.pub` to `deploy/update-keys/`. Make a release of each part signed with the **old** key, so that devices learn the new one. Then remove the old `.pub` in a later release.
- **Leaked:** do the key change at once, in one full release. Then set `TAPKVM_RELEASE_KEY_B64` to the new key. A device is safe only after it installed the release without the old `.pub`, so tell the users.
- **Lost, with no backup:** devices accept no update from you. Make a new key and a release with it. Each user must install that release by hand one time, from the `.deb` or `.rpm`.
- A person who builds TapKVM for themselves makes their own key the same way. Their devices then trust only their builds.

### The Android key (D160)

Android installs an update of the app only when the same key signed the installed app. If the key is lost, every phone must uninstall the app before it can get a new release.

- The owner makes it one time, on their own computer. `keytool` asks for the password two times, so it is not on the command line:

  ```bash
  keytool -genkeypair -keystore <file> -storetype PKCS12 -alias tapkvm -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=TapKVM"
  chmod 600 <file>
  ```

- Without the two repository secrets, `push-tag` refuses a client tag. The `android` job of such a tag also fails, and nothing is published. Branches and pull requests continue to use a test key.
- To sign on this PC, set `TAPKVM_ANDROID_KEYSTORE=<file>` and `TAPKVM_ANDROID_KEYSTORE_PASS` in the environment of `scripts/build-android.sh`. Read the password with `read -rs`, so that it is not in the history of the shell. `VARIANT` then says `signed=release`.
- **Leaked:** a person who has the file and the password can sign an app that replaces the real one. The scripts have no change of this key. A new key means that every phone must uninstall the app first. Tell the owner at once.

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
