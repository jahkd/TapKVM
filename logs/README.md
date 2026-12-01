# logs/ — machine-local logs (git-ignored except this file)

Every script writes a timestamped log here, so any run can be reviewed or attached to a bug report:

| File | Written by |
|---|---|
| `bootstrap-<host>-<time>.log` | `scripts/bootstrap.sh` / `bootstrap.ps1` (full transcript) |
| `doctor-<host>.log` | `scripts/doctor.sh` (latest environment report) |
| `check-<time>.log` | `scripts/check.sh` (the verification gate) |

The project's *history* (what changed and why) is not here. It's in `CHANGELOG.md`, `docs/devlog/` and `docs/DECISIONS.md`, which are committed.
Delete old logs any time.
