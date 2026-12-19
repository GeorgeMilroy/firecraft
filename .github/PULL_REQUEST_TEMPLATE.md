<!--
Title: Conventional Commits, e.g. "feat(firestore): add OR groups to the query builder".
Fill in every section. Write "n/a" with a reason where a section does not apply.
The gates are defined in docs/specs/012-quality-engineering.md.
-->

## What and why

<!-- What changes for the person using FireCraft, or for developers, and why. -->

## Requirements

<!-- Requirement IDs this implements or changes, e.g. FS-042, SEC-021. Spec-only change? Say so. -->

-

## Knowledge check

<!-- External facts this change relies on. Give the knowledge-register IDs (KC-...) you used, and
     list any you added or re-verified in this PR. -->

- Relied on:
- Added or re-verified:

## Cross-PR analysis

<!-- Open PRs and merges since your branch point that touch the same files, commands, store
     schemas or requirements; what you found and how you resolved it. -->

- Overlapping work found:
- Ordering or migration concerns:

## Functional validation

<!-- For each acceptance criterion: how you showed it holds on the real app or CLI against the
     emulators. UI changes: screenshots in light and dark, at compact, medium and expanded widths. -->

| Acceptance criterion | Evidence |
| --- | --- |
|  |  |

## Security review

- [ ] No secrets, tokens or personal data in code, tests, fixtures, logs or this PR
- [ ] No new network destination, or the egress allow list and SEC spec are updated
- [ ] Credentials, tokens and decrypted data are not logged, cached unencrypted or left in memory longer than needed
- [ ] Input from files, clipboard and remote data is validated and size-bounded
- [ ] Destructive actions respect read-only connections and production confirmation
- [ ] New or updated dependencies pass `cargo deny check` and are justified below
- [ ] This change needs a deep security review (touches auth, vault, store, networking, parsers, updater, CI or release): yes / no

Notes:

## Tests

<!-- What you added, and which suites ran. Do not report a check that did not run as passed. -->

| Suite | Ran | Result |
| --- | --- | --- |
| Unit and property |  |  |
| Contract (emulator) |  |  |
| UI (kittest, snapshots) |  |  |
| End-to-end |  |  |
| Web build and smoke |  |  |

## Checklist

- [ ] One change; nothing unrelated
- [ ] Every new user-visible action is a registered command with a headless-parity row
- [ ] Sizes, colors and fonts come from design tokens; text goes through the translation layer
- [ ] Keyboard reachable, named for screen readers, and contrast checked in both themes
- [ ] Docs, specs and `CHANGELOG.md` updated where behavior changed
