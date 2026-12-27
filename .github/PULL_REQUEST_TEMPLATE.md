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

## Before starting

<!-- QA-015: recorded before the work began. -->

- Specification sections read:
- Search of issues, pull requests and recent commits for the same work, and what it found:

## Knowledge check

<!-- External facts this change relies on. Give the knowledge-register IDs (KC-...) you used, and
     list any you added or re-verified in this PR. -->

- Relied on:
- Added or re-verified:

## Cross-PR analysis

<!-- QA-020: done before review and again before merge. Compare with every open PR and every merge
     to main since your branch point for: the same files or symbols; the same requirement IDs; the
     same commands, store schemas, tokens or translation keys; dependency changes; and behavior the
     other change relies on. Say what you found and how you resolved it. -->

- Overlapping work found (before review):
- Overlapping work found (before merge):
- Ordering or migration concerns:

## Functional validation

<!-- QA-031: for each requirement this implements, show the behavior on the real application or
     CLI against the emulators: a command transcript, or for interface changes the snapshot images
     of the change in both themes. -->

| Requirement | Command transcript, or snapshot images in both themes |
| --- | --- |
|  |  |

## Security review

- [ ] No secrets, tokens or personal data in code, tests, fixtures, logs or this PR
- [ ] No new network destination, or the egress allow list and SEC spec are updated
- [ ] Credentials, tokens and decrypted data are not logged, cached unencrypted or left in memory longer than needed
- [ ] Input from files, clipboard and remote data is validated and size-bounded
- [ ] Destructive actions respect read-only connections and production confirmation
- [ ] New or updated dependencies pass `cargo deny check` and are justified below
- [ ] This change needs a deep security review (meets a trigger of SEC-101, such as auth, the vault, the store's encryption, the HTTP and listener adapters, a parser of external input, the update check, scripting, the automation interface, links and files, settings sync, the assistant, the browser companion, or anything that builds or releases): yes / no. If yes, record the threats considered, the tests added and whether the threat model needs updating
- [ ] It adds no workflow, action or Dependabot configuration: nothing runs on GitHub (ADR-0020, QA-095)
- [ ] This change does not touch what defines the required checks (`.cargo/`, `.config/`, `xtask/`, `registries/`, `Cargo.toml`, `Cargo.lock`, `clippy.toml`, `deny.toml`, `rustfmt.toml`, `rust-toolchain.toml`), or it does and the reviewer read those changes before trusting the checks

Notes:

New dependencies (SEC-082). For each crate this change adds, or "none":

| Crate | Why it is needed | License | Maintenance state | Runs code at build time (build script or procedural macro) | Default features off, or why not | Embeds or binds a web-page renderer or a JavaScript engine (ARC-001) |
| --- | --- | --- | --- | --- | --- | --- |
|  |  |  |  |  |  |  |

## Tests

<!-- What you added, and which suites ran. No check runs on this pull request (ADR-0020): run
     `cargo xtask ci` on your machine and give its table, with the system you ran it on. Do not report a check that did not run as passed. -->

| Suite | Ran | Result |
| --- | --- | --- |
| Unit and property |  |  |
| Contract (emulator) |  |  |
| UI (kittest, snapshots) |  |  |
| End-to-end |  |  |
| Web build and smoke |  |  |

- [ ] The tests the requirements name pass in `cargo xtask ci`, on the systems named here, and appear in the trace matrix
- [ ] No test was deleted, skipped, ignored or weakened to make a check pass (QA-072)
- [ ] Each test removed together with the code it tested is named in its commit with the test that now proves that behavior, or with the statement that none does and why (QA-072)

## Independent review

<!-- QA-101: who reviewed this change (a person, or an automated reviewer that took no part in
     writing it), each finding and how it was resolved. A change to a specification or decision
     record also needs the owner's approval; say whether it has it. -->

- Reviewer:
- Findings and resolutions:
- Owner approval (specifications and decision records):

## Checklist

- [ ] One change; nothing unrelated
- [ ] Every new user-visible action is a registered command with a headless-parity row
- [ ] Sizes, colors and fonts come from design tokens; text goes through the translation layer
- [ ] Keyboard reachable, named for screen readers, and contrast checked in both themes
- [ ] Docs, specs and `CHANGELOG.md` updated where behavior changed
- [ ] The title follows Conventional Commits; it becomes the squash-merge commit message (QA-102)
- [ ] No generated attribution trailers in the commits or this description (QA-104)
