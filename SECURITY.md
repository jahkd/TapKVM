# Security policy

## Reporting a vulnerability

Please report security problems **privately**, not in a public issue:

1. On the project's GitHub page, open **Security → Report a vulnerability**
   (GitHub's private vulnerability reporting). Only the maintainers see it.
2. Say what is affected (TapKVM version, board, operating system), how to
   reproduce it, and what an attacker gains. A proof of concept helps; please
   don't include data from systems that aren't yours.

What happens next:

| When | What |
|---|---|
| within 3 working days | we confirm we got the report |
| within 10 working days | first assessment: accepted or not, and how severe (CVSS) |
| within 90 days | a fixed release, sooner for anything critical; we agree the date with you |
| after the fix | a GitHub security advisory (and a CVE where it applies), crediting you unless you prefer not |

Please give us that time before publishing. Testing your own TapKVM device
is welcome; don't test devices you don't own, and don't degrade other
people's service.

## Supported versions

Only the newest release gets security fixes. Devices update themselves
from a signed package (docs/OPERATIONS.md); installs from `.deb`/`.rpm`
packages update with the system's package manager.

## How TapKVM is secured

docs/SECURITY.md (threat model, accounts, audit trail, encryption, known
limitations and accepted risks), docs/ACCESS.md (who may do what) and
docs/SOC2-EVIDENCE.md (each control, its code, tests and audit events).
