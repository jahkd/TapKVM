# Security policy

## Report a vulnerability

Please report security problems **privately**, not in a public issue:

1. On the project's GitHub page, open **Security → Report a vulnerability**
   (GitHub's private vulnerability reporting). Only the maintainers see it.
2. Say what is affected (TapKVM version, board, operating system), how to
   reproduce it, and what an attacker gets. A proof of concept helps. Do not
   include data from systems that are not yours.

What happens next:

| When | What |
|---|---|
| within 3 working days | we confirm we got the report |
| within 10 working days | first assessment: accepted or not, and how severe (CVSS) |
| within 90 days | a fixed release, sooner for a critical problem. We agree the date with you. |
| after the fix | a GitHub security advisory (and a CVE where it applies), crediting you unless you prefer not |

Give us that time before you publish. You can test your own TapKVM device.
Do not test devices that you do not own, and do not make the service of
other people worse.

## Supported versions

Only the newest release gets security fixes. Devices update from a signed
package (docs/OPERATIONS.md). They do it automatically at night, unless an admin
turned that off. The apps install signed updates automatically by default. Installs from `.deb`/`.rpm`
packages update with the system's package manager.

## How TapKVM is secured

- docs/SECURITY.md: threat model, accounts, audit trail, encryption, known
  limitations and accepted risks.
- docs/ACCESS.md: who may do what.
- docs/SOC2-EVIDENCE.md: each control, its code, tests and audit events.
