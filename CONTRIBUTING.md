# How to contribute to TapKVM

1. **Set up:** `scripts/bootstrap.sh` (Windows: `scripts\bootstrap.ps1`). See [docs/DEV.md](docs/DEV.md).
2. **Read:** [AGENTS.md](AGENTS.md) (rules + gotchas, 2 minutes) and [docs/HANDOVER.md](docs/HANDOVER.md) (state + priorities).
3. **Work on a branch:**
   - Keep the video path non-blocking.
   - Keep root work in `netd`.
   - No part writes to the SD card directly.
4. **Gate:** `scripts/check.sh` must pass. The pre-push hook and CI run it. If the CodeQL CLI is installed (`scripts/fetch-codeql.sh`), the hook also runs `scripts/check.sh --codeql`. For larger changes, run `scripts/check.sh --e2e`. For installer, packaging or distribution changes, also run `scripts/check.sh --distros` (every supported distribution in containers).
5. **Records in the same change:**
   - `[Unreleased]` in `CHANGELOG-server.md` or `CHANGELOG-client.md` (or both) for all changes that users can see.
   - `docs/DECISIONS.md` for each design choice (all options + the one chosen).
   - `docs/devlog/YYYY-MM-DD.md` for what you did and verified.
   - `docs/HANDOVER.md` if the state or priorities changed.
   - The doc of each part that you changed.
6. **Commit messages:** `area: imperative summary`, with a body that tells why.

Dependencies: latest stable only (`cargo xtask upgrade-deps`). No OpenSSL, no Node/npm, no CDN. Avoid new C code (docs/DECISIONS.md D35).
