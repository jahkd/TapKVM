# About the maintainer: Jahanzaib Durrani

Jahanzaib Durrani is the owner and maintainer of TapKVM. Jahanzaib sets the requirements, decides the architecture and the security rules, tests on real hardware, and approves each release.

- **Work:** co-founder, and head of planning and development, at a stealth startup.
- **GitHub:** [jahkd](https://github.com/jahkd) · **LinkedIn:** [jakd](https://www.linkedin.com/in/jakd) · **Website:** [jahanzaibdurrani.com](https://jahanzaibdurrani.com) · **Email:** [me@jahanzaibdurrani.com](mailto:me@jahanzaibdurrani.com)

## What this project shows

TapKVM is one product from the camera connector of a small board to an app on a phone. Each line has a link to the evidence.

| Field | In TapKVM |
|---|---|
| **System architecture** | An unprivileged server, a separate root helper and native apps, with one protocol between them: [ARCHITECTURE.md](ARCHITECTURE.md), [PROTOCOL.md](PROTOCOL.md) |
| **Decisions with reasons** | More than 200 numbered decisions, with the options that were not selected: [DECISIONS.md](DECISIONS.md) |
| **Systems programming** | Rust on Linux: V4L2 capture, GStreamer pipelines, USB gadgets, GPIO, systemd and NetworkManager |
| **Video and low latency** | Hardware encoders of several makers, each tested with a real encode, two streams, and decoding on the graphics chip: [HARDWARE.md](HARDWARE.md) |
| **Embedded hardware** | [Board profiles](BOARDS.md), [wiring](WIRING.md) with logic levels, and [firmware](../firmware/README.md) for the Raspberry Pi Pico and Arduino |
| **Security** | Pinned certificates, Argon2id, TOTP, signed updates with rollback, and a hash-chained audit trail: [SECURITY.md](SECURITY.md). A list of evidence for a SOC 2 auditor: [SOC2-EVIDENCE.md](SOC2-EVIDENCE.md) |
| **Networks** | Discovery on the local network, a setup hotspot, a firewall, and remote access that stays encrypted from the app to the box: [REMOTE-ACCESS.md](REMOTE-ACCESS.md) |
| **Apps on many platforms** | One Rust core for Linux, Windows, macOS, Android (Kotlin, Jetpack Compose), iPhone and iPad (SwiftUI). Also an admin page for browsers (Vue, TypeScript): [CLIENT.md](CLIENT.md), [ANDROID.md](ANDROID.md), [IOS.md](IOS.md) |
| **Quality and releases** | Unit, end-to-end, upgrade, restore and fuzz tests, then signed packages with a software bill of materials: [TESTING.md](TESTING.md), [RELEASING.md](RELEASING.md) |
| **Operation** | Backup and restore, alerts, self-repair, and one manual for the person who runs the box: [OPERATIONS.md](OPERATIONS.md) |

## Roles that this work covers

This table lists the work of each role in this project. It is not a list of employers.

| Role | The work in TapKVM |
|---|---|
| **Forward deployed architect and engineer** | Goes from a problem on a real device to a released correction. An installer, [board profiles](BOARDS.md) and [operating system profiles](PLATFORMS.md) fit the product to the place where it runs. Logs and diagnostics from a device lead to the next change |
| **Solutions and systems architect** | Capture hardware, a server, apps, remote access and Home Assistant in one design: [ARCHITECTURE.md](ARCHITECTURE.md) |
| **Technical founder and CTO** | Selects what to build and what to remove, accepts or refuses each risk, and owns the releases, the licences and the security policy: [ROADMAP.md](ROADMAP.md), [DECISIONS.md](DECISIONS.md) |
| **AI engineering lead (coding agents)** | Directs coding agents with written rules, a map of the code and checks that they cannot skip: [AGENTS.md](../AGENTS.md). The decision log records if a person or an agent made a choice, so that the owner can examine it |
| **AI governance and safety** | Tests cannot become weaker without a report (D209). An alert of the code scan needs the approval of the owner before it is dismissed. The admin page keeps crawlers and AI agents out (D63) |
| **Security architect** | A threat model, least privilege with a separate root helper, separation of duties, and secrets sealed with a TPM: [SECURITY.md](SECURITY.md) |
| **Application and product security engineer** | Fuzz tests for data from the network, code scanning, signed updates, and a public list of accepted risks: [TESTING.md](TESTING.md) |
| **Security operations and compliance** | Fail2ban, Lynis and system hardening on the admin page, audit entries to a remote log server, and evidence for an auditor: [SOC2-EVIDENCE.md](SOC2-EVIDENCE.md) |
| **DevSecOps and release engineer** | Builds for four processor types, checks of dependencies and licences, a software bill of materials, and signed releases: [RELEASING.md](RELEASING.md) |
| **Embedded and video engineer** | Capture boards, encoders, USB adapters and firmware: [HARDWARE.md](HARDWARE.md), [WIRING.md](WIRING.md) |

## How Jahanzaib works

- **The requirement comes first.** Each feature starts from a use on a real box. The reason goes into the decision log.
- **Less is better.** Functions that did not help were removed: Remote Desktop and VNC (D186), and support for the oldest Raspberry Pi processors (D194).
- **The owner of a box decides.** There is no account and no telemetry. Functions with a risk are off, or they say what the risk is.
- **A fault becomes a test.** The documents say which devices were tested, and which were not: [TESTING.md](TESTING.md#what-was-tested-on-real-devices).

## Other public work: ARGBfy

[ARGBfy](https://github.com/jahkd/ARGBfy) controls RGB lighting on Linux and Windows. It is a Rust workspace with a library, a command line, a daemon and a desktop window.

- **Hardware protocols:** more than 50 drivers for USB HID, SMBus and I2C, serial and network devices. The tests compare the exact bytes with mock devices.
- **Safe with hardware:** a driver identifies the device before it writes, if the protocol has a query for that. Access to SMBus and I2C is off by default.
- **Recovery:** the daemon finds a controller that appears late, and applies the lighting again after a suspend.
- **Privacy:** there is no telemetry. The program looks for updates only when the user asks.
- **Releases:** packages for Linux on three processor types, and setup programs for Windows on three.

The two projects use the same rules: signed commits, checks before each release, a security policy, and documents in Simplified Technical English.

## Private work: an industrial electronics product

Jahanzaib also leads the design of an electronics product for industry, from the requirement to the files for the factory. It is private and in the design stage, so this page gives only the type of work.

- **Electronics as a system:** several circuit boards, an embedded Linux computer, microcontrollers and industrial interfaces in one mechanical design.
- **Design for real conditions:** power, heat, signal quality, insulation and safety are requirements with limits, not late corrections.
- **Automatic checks for hardware:** each board must pass the same electrical, layout and mechanical checks before it is accepted. A check with an error put in on purpose shows that the tool finds errors.
- **Secure by design:** a verified start of the system, signed updates, and separate versions for development and production.
- **From design to production:** choice of parts, variants from one design, and files for the factory. Then an incoming inspection and a test plan for the first boards.
- **Several coding agents on one design:** written rules, shared status, claims on files, and steps that wait for the approval of the owner.

## Contact

For a fault or a wish, open an [issue](https://github.com/jahkd/TapKVM/issues). For a vulnerability, use the private way in [SECURITY.md](../SECURITY.md). For other subjects, use email or LinkedIn.
