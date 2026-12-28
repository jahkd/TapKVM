# Security policy

## Report a vulnerability

Report security problems **privately**, not in a public issue:

1. On the GitHub page of the project, open **Security → Report a vulnerability**. Only the maintainers see the report.
2. Say what is affected (TapKVM version, board, operating system), how to reproduce it, and what an attacker gets. A proof of concept helps.
3. Do not include data from systems that are not yours.

What happens next:

| When | What |
|---|---|
| within 3 working days | We confirm that we have the report |
| within 10 working days | First assessment: accepted or not, and how severe (CVSS) |
| within 90 days | A fixed release, sooner for a critical problem. We agree the date with you |
| after the fix | A GitHub security advisory (and a CVE where it applies). It names you, unless you prefer not |

Give us that time before you publish. You can test your own TapKVM device. Do not test devices that you do not own, and do not make the service of other people worse.

## Supported versions

Only the newest release gets security fixes.

- **The box** installs signed updates at night by itself, unless an administrator turned that off ([docs/OPERATIONS.md](docs/OPERATIONS.md#updates)).
- **The apps** install signed updates by themselves by default.
- **An install from a `.deb` or `.rpm`** of the server updates with the package manager of the system.

## How TapKVM is secured

- [docs/SECURITY.md](docs/SECURITY.md): threat model, accounts, audit trail, encryption, known limitations and accepted risks.
- [docs/ACCESS.md](docs/ACCESS.md): who may do what.
- [docs/SOC2-EVIDENCE.md](docs/SOC2-EVIDENCE.md): each control, its code, tests and audit events.
