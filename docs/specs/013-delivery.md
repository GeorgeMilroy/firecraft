# 013 · Delivery

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

This document says in what order FireCraft is built, what must be true before each milestone is
called finished, how releases are made and distributed, and which things only the project owner can
do.

## 2. Milestones

A milestone is finished only when every requirement due in it is verified in the trace matrix
([QA-030](012-quality-engineering.md)) on every tier-1 platform and the release gates of QA-110
pass. The tables below say what each milestone delivers and which checks matter most; they
summarize that criterion and do not replace it. M1 ends in a tagged preview for testers, and M2 to
M6 each end in a public pre-release (OD-8).

### M0 · Foundation

Nothing user-facing beyond the shell, but everything later work stands on.

| Delivers | Exit criteria |
| --- | --- |
| The Cargo workspace with every crate and layer of [spec 002](002-architecture.md), ports with fakes, and the `xtask` tools | `cargo xtask ci` passes locally and in continuous integration on Windows and macOS and builds for WebAssembly |
| One command, `app.info`, running end to end from the interface and from the CLI, through the registry and the event stream | `firecraft-cli commands list --json` prints the registry, and `app.info` can be invoked from both (ARC-035, ARC-036, ARC-083) |
| The design system: tokens, both themes, both densities, the component gallery | Requirements of [spec 006](006-app-shell-design-system.md) due in M0 verified; contrast and token tests pass |
| The app shell with empty states, responsive across the four width classes, settings kept for the session, and About | Snapshots at the four widths in both themes (UX-046) |
| The HTTP adapters with the egress allow list | SEC-020, SEC-021, SEC-023 verified |
| The `pr`, `main`, `nightly` and `release` workflows; the spec lint, trace and knowledge-check tools; the emulator harness | QA-012, QA-030, QA-036 to QA-038, QA-058, QA-090 verified |
| Packaging: unsigned Windows and macOS artifacts and a deployable web build, produced by the release workflow from a tag | A `v0.0.x` dry-run release exists with checksums |
| Answers to the foundation questions | KC-081, KC-085, KC-086 and KC-094 resolved; ARC-065 confirmed or revised; the translation mechanism decided (ARC-074) |

### M1 · Connections → preview 0.1

| Delivers | Exit criteria |
| --- | --- |
| The vault and encrypted store ([spec 004](004-local-data.md)) | Requirements of spec 004 due in M1 verified; KC-082 to KC-084, KC-089 and KC-091 to KC-093 resolved; the web key design proven by a prototype (LQ-4) |
| Service account, `gcloud`, pasted-token and emulator connections ([spec 005](005-connections.md)) | Acceptance scenarios 1 to 8 of spec 005 pass, against the emulators and the test kit's stand-ins for Google's endpoints (QA-057); KC-095 resolved |
| Environment tags, read-only connections, the connection switcher | SEC-050, SEC-051, SEC-054 verified; the read-only gate proven with the test kit's write command (ARC-033) |
| Settings export and import, erase all data, the privacy statement | PRD-007, SEC-092, SEC-093 verified |
| Egress allow list proven end to end; web build security controls | Requirements of [spec 003](003-security-privacy.md), sections 6 and 9, due in M1 verified; QA-046, QA-053 |

### M2 · Firestore explorer → release 0.2

| Delivers | Exit criteria |
| --- | --- |
| Database and collection navigation; table, tree and JSON views ([spec 007](007-firestore.md)) | Requirements of spec 007 due in M2 verified |
| The query builder, saved queries, history | Acceptance scenarios A1 to A9 of spec 007 pass |
| Document create, edit and delete with every value type | Property tests on the codec pass (JOB-040, QA-061) |
| The safety policy, activity log and undo ([spec 011](011-data-jobs.md)) | Requirements of spec 003, section 7, and of spec 011 due in M2 verified |
| Saved credentials on the web, under a passphrase | SEC-078 verified |
| The session cost meter | PRD-016 verified |
| Performance of large tables | ARC-061, ARC-063 measured and met, or the budgets revised by decision |

### M3 · Firestore data movement → release 0.3

| Delivers | Exit criteria |
| --- | --- |
| The job engine and Jobs panel | JOB-001 to JOB-012 verified |
| Import, export, transfer, bulk change, recursive deletion, backups | Requirements of spec 011 due in M3 verified; a backup restored into an empty emulator re-exports identically (JOB-101) |
| Copy, move and rename of collections and documents | Requirements of spec 007 due in M3 verified |
| Streaming with bounded memory | ARC-066 measured and met |

### M4 · Authentication → release 0.4

| Delivers | Exit criteria |
| --- | --- |
| Everything in [spec 008](008-authentication.md) due in M4 | Its acceptance scenarios pass; every open "knowledge check needed" item is resolved (QA-013) |

### M5 · Cloud Storage → release 0.5

| Delivers | Exit criteria |
| --- | --- |
| Everything in [spec 009](009-storage.md) due in M5 | Its acceptance scenarios pass; KC-015, KC-020a, KC-072 resolved |

### M6 · Realtime Database → release 0.6

| Delivers | Exit criteria |
| --- | --- |
| Everything in [spec 010](010-realtime-database.md) due in M6 | Its acceptance scenarios pass; KC-015 resolved for conditional writes on the web |

### M7 · Hardening → release 1.0

| Delivers | Exit criteria |
| --- | --- |
| Passphrase lock and idle timeout | SEC-004 verified |
| Accessibility audit and fixes | UX-120 to UX-133 verified; screen-reader script run on Windows and macOS (UX-131) |
| Every performance budget | ARC-060 to ARC-067 met |
| Security review of the whole product | QA-044 recorded; SEC-102 addressed |
| Signed and notarized installers | SEC-085, REL-020 to REL-022 |
| The user guide | PRD-021 verified |
| A release candidate period | At least two weeks as a release candidate with no open high-severity issue |

## 3. Versions and branches

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-001 | Versions MUST follow Semantic Versioning. Before 1.0, minor versions MAY break compatibility of commands and file formats, with a changelog entry; store data is always migrated (LOC-021). | M0 | R |
| REL-002 | `main` MUST always be releasable. Work happens on short-lived branches and reaches `main` only by pull request (SEC-087). | M0 | R |
| REL-003 | A release MUST be a signed, annotated tag `vX.Y.Z` on `main`, created only after the release gates pass. | M0 | R |
| REL-004 | After 1.0, the latest minor release MUST receive security fixes; a fix is released as a patch version from a release branch when `main` has moved on. | M7 | R |
| REL-005 | Compatibility that users rely on (command IDs, Typed JSON `formatVersion`, the settings export format) MUST change only with a deprecation announced one minor release ahead, from 1.0. | M7 | R |

## 4. What is released

| Artifact | Contents | From |
| --- | --- | --- |
| Windows installer and portable archive, x64 | Desktop app and CLI | M0 (unsigned), M7 (signed) |
| Windows ARM64 archive | Desktop app and CLI | Tier 2 |
| macOS disk image, universal | Desktop app with the CLI inside the bundle | M0 (unsigned), M7 (signed and notarized) |
| Web archive | The static site, with sample server header files | M0 |
| Web deployment | The same files, served | M1 |
| `SHA256SUMS` | Integrity of every artifact | M0 |
| Provenance attestations and a software bill of materials | Origin and contents of every artifact (SEC-084) | M1 |
| Third-party license bundle | Licenses of every dependency and bundled asset | M0 |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-010 | Every artifact in the table MUST be produced by the `release` workflow and by nothing else (SEC-084). | M0 | R |
| REL-011 | The desktop app MUST run without installation from the portable archive, writing only to the locations in [LOC-005](004-local-data.md). | M1 | M |
| REL-012 | Installing or updating MUST NOT require administrator rights on Windows, and MUST preserve the user's store and keychain item. | M1 | M |
| REL-013 | Every release MUST have notes written for users: what is new, what changed, what was fixed, known problems, and how to verify the download. | M1 | R |
| REL-014 | Until artifacts are signed, the release notes and download page MUST say so and explain the operating-system warnings the user will see, including any keychain prompt that follows an update of an unsigned macOS build (KC-093). | M0 | R |

## 5. Signing

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-020 | The owner decides how Windows and macOS artifacts are signed (OD-3). Options MUST be recorded in a decision record before M7 starts, with their cost and what each requires of the owner. | M7 | R |
| REL-021 | Signing credentials MUST be usable only by the `release` workflow on a protected tag, and MUST NOT be exportable from wherever they are held. | M7 | R |
| REL-022 | Signed macOS artifacts MUST be notarized and stapled; signed Windows artifacts MUST carry a timestamp so that they stay valid after the certificate expires. | M7 | M |

## 6. The web deployment

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-030 | The reference web deployment MUST be served from an origin that serves nothing else: a custom domain, or a hosting account used only for FireCraft (OD-4). A path under an origin shared with other sites MUST NOT be used, because every page on an origin can use the app's stored keys and data (T13 in [spec 003](003-security-privacy.md)). The deployment is published by the `release` workflow. | M1 | R |
| REL-031 | The deployment's origin MUST serve only the newest release, which shows its version. Earlier releases stay available as archives to download and self-host, not as pages on the same origin, so that an old version with a known flaw cannot act on current data. | M1 | W, M |
| REL-032 | Where the host cannot send response headers, the security policy of SEC-070 MUST be declared in the page itself, and the limits of doing so MUST be stated in the security documentation. | M1 | W, R |
| REL-033 | The web archive MUST be deployable to any static host. The user guide documents the required MIME types, recommended headers and how to verify the files (SEC-073). | M1 | M |

## 7. The release process

1. Confirm the milestone's exit criteria and the release gates (QA-110).
2. Update `CHANGELOG.md` and the version; merge by pull request.
3. Tag. The `release` workflow builds, tests, signs, attests, packages and publishes a draft
   release, with the web archive among its artifacts.
4. Run the manual checklist (REL-042) on each tier-1 platform against the draft's artifacts.
5. Publish the release and deploy the web build, replacing the previous version.
6. Watch issues for 48 hours; withdraw the release if it is harmful (QA-112).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-040 | The steps above MUST be followed for every release, and the completed checklist kept with the release. | M1 | R |
| REL-041 | Publishing a release and deploying the web build MUST each require an explicit action by the owner. Nothing is published automatically on merge. | M0 | R |
| REL-042 | The manual release checklist MUST live at `docs/release-checklist.md` from M1. It lists every due requirement that is verified by manual script (M), and a completed copy is kept as the release's evidence (QA-038). | M1 | R |

## 8. What only the owner can do

| # | Action | Needed for | By |
| --- | --- | --- | --- |
| OA-1 | Turn on branch protection for `main` with required checks. Required approvals stay at zero until there is a second maintainer, because an author cannot approve their own pull request (QA-101) | SEC-087 | M0 |
| OA-2 | Turn on secret scanning with push protection, private vulnerability reporting, and dependency alerts | SEC-086, SECURITY.md | Now |
| OA-3 | Provide an origin of its own for the web build: a custom domain, or a GitHub organization used for nothing else, with Pages enabled (OD-4) | REL-030 | M1 |
| OA-4 | Confirm the license (OD-1) and the name (OD-7) | ADR-0008, PRD-040 | Before outside contributions |
| OA-5 | Decide on code signing and obtain what it needs (OD-3) | REL-020 | Before M7 |
| OA-6 | Provide a dedicated Firebase test project for nightly live tests (OD-5) | QA-064 | After M2 |
| OA-7 | Decide whether to register and verify an OAuth client for one-click sign-in (OD-2) | CON-082 | After 1.0 |
| OA-8 | Add a code of conduct with a private contact route | Community health | Before outside contributions |

## 9. After 1.0

Unscheduled, in the order currently proposed (OD-6). Each becomes a specification before it becomes
code.

1. Firestore live updates (desktop) and polling refresh (web).
2. Firestore index management, query explain and point-in-time views.
3. Security Rules for Firestore, Storage and Realtime Database: view, edit, test.
4. Google sign-in on desktop with a user-supplied OAuth client; one-click sign-in if OD-2 is accepted.
5. Storage object versions, soft-delete restore and signed URLs.
6. A local automation interface so that scripts and agents can use the command registry under the
   same safety policy.
7. User scripts over the command registry, in a sandbox with no network or file access of its own.
8. Remote Config, Cloud Messaging test sends, Cloud Functions listing and logs.
9. Firestore Enterprise pipelines and vector search.
10. Linux packages; additional interface languages; data masking in transfers.

## 10. Risks to delivery

| Risk | Effect | Response |
| --- | --- | --- |
| The interface toolkit cannot expose accessibility on the web (KC-086) or shape some scripts (KC-087) | Web accessibility and some data rendering fall short | Stated honestly in the app (UX-132, UX-066); desktop is the accessible path; revisit as the toolkit improves |
| The WebAssembly build is larger than budgeted (KC-085) | Slow first load | Measure at M0; split optional features; revise ARC-065 by decision |
| Browser storage is evicted | Saved connections and queries vanish on the web | Persistent-storage request, clear warning, settings export (LOC-034) |
| Behavior we rely on is undocumented (KC-003, KC-019, KC-072) | A silent change by Google breaks a feature | Guard tests and the nightly canary (QA-011, QA-053) |
| Emulator and production differ | Tests pass, production fails | Live contract tests once a test project exists (QA-064) |
| Unsigned pre-releases trigger operating-system warnings | Fewer people try early versions | Explain in release notes (REL-014); the web build needs no install |
| A single maintainer | Reviews and releases stall, and no second person checks security-sensitive changes | Gates are automated where possible; independent automated review until a second maintainer exists (QA-101); an outside review before 1.0 (SEC-102); the specs let others contribute safely |
| No origin of its own is available for the web build (OD-4) | No hosted web app | Every release still carries the web archive for self-hosting or local use; the hosted app waits for OA-3 |
| The web key design does not work as designed (KC-084, KC-089, KC-091) | Saved data or saved credentials on the web are delayed | A prototype comes first in M1 (LQ-4 in spec 004); session-only credentials need none of it |
