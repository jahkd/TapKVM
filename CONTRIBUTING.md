# Contributing to TapKVM

1. **Set up:** `scripts/bootstrap.sh` (Windows: `scripts\bootstrap.ps1`). See [docs/DEV.md](docs/DEV.md).
2. **Read:** [AGENTS.md](AGENTS.md) (rules + gotchas, 2 minutes) and [docs/HANDOVER.md](docs/HANDOVER.md) (state + priorities).
3. **Work on a branch:**
   - keep the video path non-blocking;
   - keep root work in `netd`;
   - nothing writes to the SD card directly.
4. **Gate:** `scripts/check.sh` must pass (the pre-push hook runs it; CI too). For larger changes: `scripts/check.sh --e2e`; for installer, packaging or distribution changes also `scripts/check.sh --distros` (every supported distribution in containers).
5. **Records in the same change:**
   - `CHANGELOG.md` `[Unreleased]` for anything user-visible;
   - `docs/DECISIONS.md` for any design choice (all options + the one chosen);
   - `docs/devlog/YYYY-MM-DD.md` for what you did and verified;
   - `docs/HANDOVER.md` if the state or priorities changed;
   - the doc of whatever you touched.
6. **Commit messages:** `area: imperative summary`, with a body explaining why.

Dependencies: latest stable only (`cargo xtask upgrade-deps`). No OpenSSL, no Node/npm, no CDN, and avoid new C code (docs/DECISIONS.md D35).
