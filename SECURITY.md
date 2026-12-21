# Security policy

FireCraft handles credentials that can read and change production data. Security reports are
treated as the highest-priority work in the project.

## Reporting a vulnerability

**Do not open a public issue, discussion or pull request.**

Report privately through GitHub: open the repository's **Security** tab and choose
**Report a vulnerability**. This creates a private advisory visible only to you and the maintainers.

Please include:

- what an attacker can do and what they need to do it,
- the affected version, platform (Windows, macOS or web) and build hash from **Settings → About**,
- steps to reproduce, using the Firebase Local Emulator Suite or synthetic data.

**Never include real credentials, service account keys, tokens or personal data in a report.** If a
key was exposed while you investigated, revoke it in the Google Cloud console first.

## What to expect

| Step | Target |
| --- | --- |
| Acknowledgement | within 3 working days |
| First assessment and severity | within 7 working days |
| Fix or mitigation for high and critical issues | as soon as possible, target 30 days |
| Public advisory | published with the fixed release, crediting you if you wish; when a release is withdrawn because of a vulnerability, an advisory is published as soon as the release is marked withdrawn, before any fix, and updated when the fixed release ships ([withdrawing a release](docs/guide/withdrawing-a-release.md)) |

## Supported versions

Until 1.0 only the latest release receives fixes. From 1.0, the latest minor release is supported.

## Scope

In scope: the FireCraft desktop apps, the web build and its reference deployment, the CLI, the
release artifacts and the build and release pipeline in this repository.

Out of scope: vulnerabilities in Firebase or Google Cloud themselves (report those to Google), and
issues that require an attacker who already controls the user's operating-system account. Reports
that show how such an attacker could be slowed down are still welcome.

## How FireCraft is designed to protect you

The threat model, the controls and the requirements they map to are public:
[Security and privacy specification](docs/specs/003-security-privacy.md).
