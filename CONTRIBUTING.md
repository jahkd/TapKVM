# How to contribute to TapKVM

Fault reports, board reports and code are welcome. Report a vulnerability privately, as [SECURITY.md](SECURITY.md) describes, and not in an issue.

## Report a fault or a board

Open an [issue](https://github.com/jahkd/TapKVM/issues) with these data:

- the version of the box and of the app, the board and the operating system
- what you did, what you expected and what occurred
- for a problem with the picture or a new board, the output of `sudo /usr/share/tapkvm/scripts/pi-check.sh` on the box. In a source copy, it is `sudo scripts/pi-check.sh`.

Remove passwords, addresses and names before you send a log.

## Change the code

1. **Set up your computer:** `scripts/bootstrap.sh` (Windows: `scripts\bootstrap.ps1`), then `source scripts/rust-env.sh` in each new shell. [docs/DEV.md](docs/DEV.md) has the details, the daily work and the steps for common changes.
2. **Read the rules** in [AGENTS.md](AGENTS.md). They are the same for persons and coding agents. [docs/HANDOVER.md](docs/HANDOVER.md) has the current state and the priorities.
3. **Make a branch** from `main`, with one topic.
4. **Write the change with its test.** A corrected fault gets a test that fails without the correction.
5. **Write the records** in the same change: the changelog, the document of the part, and `docs/DECISIONS.md` for a design choice. [AGENTS.md](AGENTS.md#where-to-write-what) has the list.
6. **Run the gate:** `scripts/check.sh`. The pre-push hook and GitHub run it too. More checks for some changes:
   - a larger change: `scripts/check.sh --e2e`
   - the installer, the packages or a distribution: `scripts/check.sh --distros`
   - code scanning, as on GitHub: `scripts/fetch-codeql.sh` one time, then `scripts/check.sh --codeql`.
7. **Commit** as `area: what the change does`, with the reason in the body. Then open a pull request.

To add a board, an operating system or an adapter, start with [boards/README.md](boards/README.md), [distros/README.md](distros/README.md) or [firmware/README.md](firmware/README.md).
