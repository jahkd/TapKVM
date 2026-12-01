# Developer guide

For humans; agents read `AGENTS.md` first (same rules, compressed). For taking over the project, see `docs/HANDOVER.md`.

## 1. Set up your machine (once)

| OS | Command |
|---|---|
| Linux (Debian/Ubuntu/Raspberry Pi OS, Fedora, Arch, openSUSE) | `scripts/bootstrap.sh` |
| macOS (Apple Silicon / Intel; needs Homebrew) | `scripts/bootstrap.sh` |
| Windows 10/11 (x64 / ARM64) | `powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1` |

**What bootstrap does:**
1. installs system packages, asking before using `sudo` (`--yes` for unattended runs, `--skip-system` to leave the system alone);
2. installs **Rust 1.100.1 inside the project** (`.rust/`, like a Python venv), plus rust-analyzer;
3. installs the Tailwind CLI;
4. activates the git hooks;
5. **builds and tests** everything;
6. prints an environment report.

The full transcript goes to `logs/bootstrap-<host>-<time>.log`. It's safe to re-run at any time.

**Verified from scratch** on clean Ubuntu 24.04 and Fedora 43 (about 5 minutes including the first build). Not yet run on macOS or Windows.

**Check a machine later:** `scripts/doctor.sh` prints OK/FAIL per tool with the exact fix, and writes `logs/doctor-<host>.log`.

**Docker only (nothing installed on the host):**
- `scripts/dev.sh cargo test --workspace` (pinned dev image);
- `docker compose -f docker/compose.test.yml up --build …` for e2e.

## 2. Every shell

```bash
source scripts/rust-env.sh       # activates the project Rust (prompt shows (tapkvm-rust)); tapkvm_deactivate to leave
```
Windows: `. scripts\rust-env.ps1`.

**Editors:**
- Point rust-analyzer at the project toolchain: open the folder *from a shell where the env is active*, or set `RUSTUP_HOME`/`CARGO_HOME` to `.rust/rustup` and `.rust/cargo` in the editor's environment.
- VS Code: start it with `code .` from an activated shell.

## 3. Daily loop

```bash
scripts/dev-server.sh                          # server on test pattern; creds in .dev/admin-credentials.txt
#   https://localhost:8443   (accept self-signed cert)   or   http://127.0.0.1:8081 (dev, loopback)
cargo run -p tapkvm-client                        # desktop client (add 127.0.0.1:8443 with --trust in dev)
scripts/check.sh --quick                       # while iterating
scripts/check.sh                               # before every commit (pre-push hook runs it too)
```

| Shortcut (`make …`) | Does |
|---|---|
| `setup` | `scripts/bootstrap.sh` |
| `doctor` | `scripts/doctor.sh` |
| `check` | `scripts/check.sh` |
| `quick` | `scripts/check.sh --quick` |
| `e2e` | `scripts/check.sh --e2e` |
| `run` | `scripts/dev-server.sh` |
| `css` | `scripts/build-css.sh` |
| `cross` | `scripts/build-all.sh` |
| `pi-zero` | `scripts/build-all.sh arm-unknown-linux-musleabihf` |
| `vendor` | `scripts/vendor.sh` |

**Useful knobs:**
- **Fault injection:** `scripts/dev-server.sh --simulate-input-drop 60:5 --simulate-audio-toggle 30 --simulate-uplink-kbps 8000`.
- **Admin CLI against the dev server:**
  ```bash
  TAPKVM_DATA_DIR=.dev/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-dev-$USER target/debug/tapkvm-server admin status
  ```
- **Fresh dev database:** `TAPKVM_DEV_RESET=1 scripts/dev-server.sh`.
- **Verbose logs:** `RUST_LOG=tapkvm_server=debug scripts/dev-server.sh`.
- **GUI styles:** edit classes in `crates/tapkvm-server/web/*.html|*.js`, run `scripts/build-css.sh` (or `--watch`), restart the server (assets are embedded), and commit `web/app.css`.

## 4. Workflow and records

**Branches:** short-lived feature branches off `main`. One topic per branch.

**Before you push:** `scripts/check.sh` (the pre-push hook enforces it). CI runs the same gate plus e2e, cross builds and desktop builds.

**Record keeping** (this is how anyone can take over):

| What | Where | When |
|---|---|---|
| User-visible change | `CHANGELOG.md` → `[Unreleased]` | Every PR that changes behaviour |
| Design choice (with *all* options) | `docs/DECISIONS.md` (next D-number) | Whenever you choose between alternatives |
| What you did, found, verified, left open | `docs/devlog/YYYY-MM-DD.md` | Every work session |
| Current state, priorities, known issues | `docs/HANDOVER.md` | When any of those change |
| Machine logs (bootstrap, doctor, check) | `logs/` (not committed) | Automatic |

**Docs are part of done** (D37): touch code, update the doc that describes it.

**Commits:** imperative subject (`server: retry EDID write on EBUSY`), with a body explaining *why*. Reference D-numbers when relevant.

**Releases:**
1. Move `[Unreleased]` into a version section in `CHANGELOG.md`.
2. Bump the version in `Cargo.toml` (`workspace.package.version`).
3. Tag `vX.Y.Z`. CI builds and attaches all binaries.

## 5. Coding agents

- **`AGENTS.md`** is the agent entry point: compact map, commands, rules, gotchas.
- Agents follow the same gate (`scripts/check.sh`) and record-keeping as humans.
- `.dev/` holds only local test credentials; never commit it.

```json
{
  "permissions": {
    "allow": [
      "Bash(scripts/check.sh:*)", "Bash(scripts/doctor.sh:*)", "Bash(scripts/build-css.sh:*)",
      "Bash(scripts/dev-server.sh:*)", "Bash(cargo build:*)", "Bash(cargo test:*)",
      "Bash(cargo fmt:*)", "Bash(cargo clippy:*)", "Bash(cargo check:*)",
      "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)"
    ]
  }
}
```

## 6. Troubleshooting the dev setup

| Problem | Fix |
|---|---|
| `rustc` is the system one | `source scripts/rust-env.sh` (prompt shows `(tapkvm-rust)`) |
| Linker / `cc` not found | `scripts/bootstrap.sh` (installs build-essential / Xcode CLT / MSVC) |
| GUI client fails to link (`-lasound`, X11) | Install the headers listed by `scripts/doctor.sh` |
| `control socket unavailable … SUN_LEN` | `TAPKVM_RUNTIME_DIR` too long; use `/tmp/tapkvm-dev-$USER` |
| `another tapkvm-server is already using …` | A dev server is running on that data dir (`.dev/`); stop it |
| Docker permission denied | Add your user to the `docker` group, or use Docker Desktop |
| Cross build `Permission denied` in the cargo cache | Fixed: the cache is now in `.cache/cargo` (owned by you) |
