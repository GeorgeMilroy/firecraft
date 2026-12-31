# 013 · Delivery

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-27 |

## 1. Purpose

This document says in what order FireCraft is built, what must be true before each milestone is
called finished, how releases are made and distributed, and which things only the project owner can
do.

## 2. Milestones

A milestone, also called a stage, is finished only when every requirement due in it is verified in
the trace matrix ([QA-030](012-quality-engineering.md)) on every tier-1 platform and the release
gates of QA-110 pass. The tables below say what each stage delivers and which checks matter most;
they summarize that criterion and do not replace it.

The owner decided on 2026-12-19 that FireCraft is released in stages, and that 1.0 is the release at
which it offers everything the five tools in the [parity matrix](../research/parity-matrix.md) offer
(OD-8, OD-9). M1 ends in a tagged preview for testers, M2 to M12 each end in a public pre-release,
and M13 ends in 1.0. When a stage's exit criteria hold, its gates are run and recorded, and work on
the next stage starts without waiting for a further go-ahead (REL-007).

M0 to M6 are specified in full. M7 to M12 are specified as outlines: one requirement for each
capability a user would name. Each outline is refined and reviewed as the first task of its stage
(REL-006).

### M0 · Foundation

Nothing user-facing beyond the shell, but everything later work stands on.

| Delivers | Exit criteria |
| --- | --- |
| The Cargo workspace with every crate and layer of [spec 002](002-architecture.md), ports with fakes, and the `xtask` tools | `cargo xtask ci` passes on Windows and macOS and builds for WebAssembly. Open: no machine runs it on macOS since 2026-12-27 (ADR-0020) |
| One command, `app.info`, running end to end from the interface and from the CLI, through the registry and the event stream | `firecraft-cli commands list --json` prints the registry, and `app.info` can be invoked from both (ARC-035, ARC-036, ARC-083) |
| The design system: tokens, both themes, both densities, the component gallery | Requirements of [spec 006](006-app-shell-design-system.md) due in M0 verified; contrast and token tests pass |
| The app shell with empty states, responsive across the four width classes, settings kept for the session, and About | Snapshots at the four widths in both themes (UX-046) |
| The HTTP adapters with the egress allow list | SEC-020, SEC-021, SEC-023 verified |
| The local gate in place of the workflows, which were removed on 2026-12-27 (ADR-0020); the spec lint, trace and knowledge-check tools; the emulator harness | QA-012, QA-030, QA-036 to QA-038, QA-058, QA-090 verified. Open: QA-058 on macOS, and QA-090 (ADR-0020) |
| Packaging: unsigned Windows and macOS artifacts and a deployable web build, produced from a tag | A `v0.0.x` dry-run release exists with checksums. Open: it waits for the owner's decision on how releases are built (OA-17) |
| Answers to the foundation questions | KC-081, KC-085, KC-086 and KC-094 resolved; ARC-065 confirmed or revised; the translation mechanism decided (ARC-074) |

### M1 · Connections → preview 0.1

| Delivers | Exit criteria |
| --- | --- |
| The vault and encrypted store ([spec 004](004-local-data.md)) | Requirements of spec 004 due in M1 verified; KC-082 to KC-084, KC-089 and KC-091 to KC-093 resolved; the RSA signer decided, which ADR-0014 records (KC-082); the web key design proven by a prototype (LQ-4), shown by the evidence record of LOC-059 |
| Service account, `gcloud`, pasted-token and emulator connections ([spec 005](005-connections.md)) | Acceptance scenarios 1 to 8 of spec 005 pass, 1 to 6 as end-to-end tests through the CLI and 7 and 8 as browser tests, against the emulators and the test kit's stand-ins for Google's endpoints (QA-057). KC-095 resolved, which needs a real project (OD-5): it waits for the owner to provide one and is not an M1 criterion until then |
| Environment tags, read-only connections, the connection switcher, the list of projects on Home | SEC-050, SEC-051, SEC-054 verified; the read-only gate proven with the test kit's write command (ARC-033); UX-003 and UX-360 to UX-362 verified |
| Google sign-in on desktop with an OAuth client the user supplies, listing the account's projects on Home | CON-080, CON-105, CON-106, CON-129 to CON-135, SEC-012, SEC-127 and SEC-128 verified, and acceptance scenarios 9 to 11 of spec 005 pass as end-to-end tests through the CLI, against the stand-ins of QA-057. OA-15 done and its answers in the register; OA-16 done. If the owner has not done them, M1 is released without Google sign-in offered, and these rows move to the release in which they are done |
| Settings export and import, erase all data, the privacy statement | PRD-007, SEC-092, SEC-093 verified |
| Egress allow list proven end to end; web build security controls | Requirements of [spec 003](003-security-privacy.md), sections 6 and 9, due in M1 verified; QA-046, QA-053 |

### M2 · Firestore explorer → release 0.2

| Delivers | Exit criteria |
| --- | --- |
| Database and collection navigation; table, tree and JSON views ([spec 007](007-firestore.md)) | Requirements of spec 007 due in M2 verified |
| The shell's additions for the explorer: tabs, data views, editors, confirmations, shortcuts ([spec 006](006-app-shell-design-system.md)) | Requirements of spec 006 due in M2 verified |
| The query builder, saved queries, history | Acceptance scenarios A1 to A9 and A11 of spec 007 pass |
| Document create, edit and delete with every value type | Property tests on the codec pass (JOB-040, QA-061) |
| The safety policy, activity log and undo ([spec 011](011-data-jobs.md)) | Requirements of spec 003, section 7, and of spec 011 due in M2 verified |
| The record families of M2 and the store's first migration ([spec 004](004-local-data.md)) | Requirements of spec 004 due in M2 verified; a store written by the M1 release migrates (LOC-070) and its settings file is read (LOC-071) |
| Saved credentials on the web, under a passphrase | SEC-078, SEC-079, SEC-129 and SEC-130 verified |
| The session cost meter and the usage history | PRD-016, PRD-050 to PRD-053 and PRD-055 verified |
| Performance of large tables | ARC-061, ARC-063 measured and met, or the budgets revised by decision |
| Everything else the stage's rows require | Every other requirement due in M2 verified, the project site's (REL-038) excepted. The From-M2 clauses of the M1 rows ARC-024, ARC-032, ARC-045, SEC-060, SEC-125, LOC-013, LOC-022, LOC-040, LOC-063, LOC-064, LOC-067, LOC-068, CON-054, QA-057, UX-007, UX-025 and UX-361 verified with evidence of M2, and CON-128 verified again with the emulator's `POST /shutdown` in its list (KC-524) |
| Answers to the stage's questions | KC-087, KC-181, KC-205, KC-343, KC-478, KC-580 to KC-583, KC-595 to KC-600, KC-607 and KC-615 each resolved, or dated in the register to a later stage with what FireCraft does until then, or the part of a row that waits on it recorded as not built |

The project site (REL-038) waits for the owner's answer to OA-9 and is not an exit criterion of M2.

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

### M7 · Firestore operations → release 0.7

| Delivers | Exit criteria |
| --- | --- |
| Live updates of open collections, documents and query results | Requirements of [spec 007](007-firestore.md) due in M7 verified; the desktop transport confirmed against [ADR-0004](../decisions/0004-rest-first-transport.md); the web's refresh by polling stated in the capability matrix |
| Document history, reads at a past time, and restore of documents and selections | Restore proven on a database that keeps history, in the test project (OD-5), or the limits of proving it on the emulator alone stated in the release notes |
| Index management, index review and query explain | Contract tests against recorded responses (QA-057) for what the emulator does not offer |
| Security Rules viewing and export; creating and cloning databases | Any new host on the egress allow list has had its deep security review (SEC-020) |

### M8 · Firestore Enterprise and analysis → release 0.8

| Delivers | Exit criteria |
| --- | --- |
| Pipeline queries with a stage builder; vector search and vector values | Requirements of spec 007 due in M8 verified; KC-035a and KC-041 confirmed against an Enterprise database |
| Charts of results; schema analysis and validation; type and code generation | Requirements of [spec 015](015-dashboards.md) due in M8 verified |
| A map of GeoPoints drawn from bundled data; document comparison | The map data's license recorded in the third-party bundle; a test proves that showing the map sends no request |

### M9 · Scripting and automation → release 0.9

| Delivers | Exit criteria |
| --- | --- |
| User scripts in an embedded interpreter, on desktop and web | Requirements of [spec 014](014-scripting-automation.md) due in M9 verified; a decision record names the interpreter; the sandbox has had a deep security review (SEC-101) |
| Scripts inside jobs; saved job definitions | The acceptance scenarios of spec 014 pass |
| The local automation interface; CLI extras; links and shareable files | An end-to-end test proves that nothing reaching the app through the automation interface, a link or a shared file can perform a write the safety policy would refuse |

### M10 · Service depth → release 0.10

| Delivers | Exit criteria |
| --- | --- |
| Advanced Authentication: tenants, second factors, password hashes, tokens and action links | Requirements of [spec 008](008-authentication.md) due in M10 verified |
| Advanced Cloud Storage: versions, soft-deleted objects, signed URLs, media previews | Requirements of [spec 009](009-storage.md) due in M10 verified |
| Advanced Realtime Database: rules, reading as a user, priorities, server values | Requirements of [spec 010](010-realtime-database.md) due in M10 verified; KC-065 resolved |
| Masking of personal data in views, exports and transfers | Requirements of [spec 011](011-data-jobs.md) due in M10 verified |

### M11 · Workspace and reach → release 0.11

| Delivers | Exit criteria |
| --- | --- |
| Google sign-in on the web; one-click sign-in | Requirements of [spec 005](005-connections.md) due in M11 verified. One-click sign-in ships only if the owner has decided OD-2 and Google has verified the owner's OAuth client (OA-7, KC-006); sign-in with a client the user supplies has shipped on desktop since M1 |
| Several windows, global search, bookmarks, saved workspaces | Requirements of [spec 006](006-app-shell-design-system.md) due in M11 verified |
| Dashboards | Requirements of spec 015 due in M11 verified |
| Settings sync to the user's own project | A test proves that no credential is ever written to the sync target (LOC-053, SEC-065) |
| Linux packages; more interface languages; customizable shortcuts | Linux joins the platforms on which release checks run; each added language passes the layout test of ARC-073 and the catalog test of UX-348, and is reviewed by a fluent speaker (OA-12) or labeled machine-translated |

### M12 · Assistant and browser companion → release 0.12

| Delivers | Exit criteria |
| --- | --- |
| An assistant that works with a model the user chooses, local first; embeddings for vector search | Requirements of [spec 016](016-assistant.md) verified; OD-12 answered; a deep security review of everything that can leave the device |
| The browser extension | Requirements of [spec 017](017-browser-companion.md) verified; its decision record written and accepted; published in the three browser stores (OA-11, EXT-090) |

### M13 · Hardening → release 1.0

| Delivers | Exit criteria |
| --- | --- |
| Full parity | Every row of the parity matrix verified, or set aside by a recorded owner decision (REL-008) |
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
| REL-002 | `main` MUST always be releasable. Work happens on short-lived branches and reaches `main` only by pull request (SEC-087). While there is one maintainer (ADR-0016), a change may instead be pushed directly once the gate has passed on the exact commit, and a commit of `main` on which the gate is found to fail is repaired before any other change is pushed (QA-024). | M0 | R |
| REL-003 | A release MUST be a signed, annotated tag `vX.Y.Z` on `main`, created by the owner only after the release gates pass. What makes the release MUST refuse a tag that is not annotated, that the hosting service does not verify as signed (KC-217), that does not point at a commit on `main`, or whose version differs from the workspace version. A repository rule lets only the owner create version tags and lets nobody move or delete them. No release is made until the owner has decided how releases are built (SEC-084, OA-17). | M0 | R |
| REL-004 | After 1.0, the latest minor release MUST receive security fixes; a fix is released as a patch version from a release branch when `main` has moved on. | M13 | R |
| REL-005 | Compatibility that users rely on (command IDs, Typed JSON `formatVersion`, the settings export format) MUST change only with a deprecation announced one minor release ahead, from 1.0. | M13 | R |
| REL-006 | Before work on a stage starts, its requirements MUST be refined to the level of detail of the stages before it, and pass an implementation-readiness review by a reviewer who did not write them (QA-101). Every knowledge check they depend on MUST be resolved, as QA-013 says: settled into a Verified or Observed register entry before the requirements that depend on it are implemented. A check that is only assigned to someone is not resolved. For M7 to M12, whose requirements are outlines, this refinement is the first task of the stage. | M0 | R |
| REL-007 | A stage MUST be closed by a change that records its gates: the trace matrix for the stage, the integration review (QA-026), the security review (QA-044), the end-to-end run, and the exploratory session (QA-035), each with its evidence record (QA-038). That change is a pull request, or, while there is one maintainer, commits pushed directly, and the stage is then completed only when every commit made since the previous stage is covered by a review record (QA-030, QA-101, ADR-0016). The next stage MAY start as soon as that change is on `main`. A failed gate keeps the stage open. Proofs that no machine makes since 2026-12-27 (ADR-0020) keep a stage open; work on later stages goes on meanwhile, with those proofs named as missing. | M0 | R |
| REL-008 | Release 1.0 MUST NOT be published while any row of the parity matrix lacks a verified requirement or a recorded owner decision that sets it aside (QA-039). | M13 | R |
| REL-009 | Parity is measured against the matrix as compiled on 2026-12-19. The matrix MUST be refreshed from the tools' public pages once, when M12 closes. What the tools added in the meantime is listed for the owner, who decides what joins 1.0 and what goes to the backlog. | M12 | R |

## 4. What is released

| Artifact | Contents | From |
| --- | --- | --- |
| Windows installer and portable archive, x64 | Desktop app and CLI | M0 (unsigned), M13 (signed) |
| Windows MSI package, x64 | Desktop app and CLI | M13 (REL-054) |
| Windows ARM64 installer and portable archive | Desktop app and CLI | Tier 2; the installer from M13 (REL-055) |
| macOS disk image, universal | Desktop app with the CLI inside the bundle | M0 (unsigned), M13 (signed and notarized) |
| Linux AppImage, deb, rpm and tar archive, x64 and ARM64 | Desktop app and CLI | M11 (REL-057) |
| Browser extension package | The browser companion of spec 017 | M12 |
| Web archive | The static site, with sample server header files | M0 |
| Web deployment | The same files, served | M1 |
| `SHA256SUMS` | Integrity of every artifact | M0 |
| Provenance attestations and a software bill of materials | Origin and contents of every artifact (SEC-084) | M1 |
| Third-party license bundle | Licenses of every dependency and bundled asset | M0 |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-010 | Every artifact in the table MUST be published by the one release process of SEC-084 and by nothing else. Each desktop artifact and the web archive holds FireCraft's licenses, its notice and the third-party license bundle for exactly what it contains (the Rust standard library included; for a library offered under a choice of licenses, the license FireCraft takes it under, first MIT, then Apache-2.0, then the other licenses `deny.toml` allows, with only that license's text). Before a release, each desktop artifact is unpacked, installed or mounted as a user would, and the app's self-test and the CLI are run from it; the web archive is unpacked and compared, file by file, with the build that `cargo xtask wasm` checked (SEC-070 to SEC-072); and every file of every artifact is searched for a path of the build machine (SEC-089). The mounted disk image must hold exactly the files that were signed, each unchanged. The installer verification refuses to run where FireCraft is already installed for the user and removes its test installation on every outcome. The reader of an archive accepts only what its own writer produces, byte for byte, inflates no entry past the size it declares, refuses before unpacking an entry above 1 GiB and an archive whose entries declare more than 2 GiB together, and refuses two names that differ only by case and a name that ends in a dot or a space. **Open since 2026-12-27:** there is no such process, and nothing builds or checks the artifacts regularly (ADR-0020); `cargo xtask package` builds and checks them by hand, for the system it runs on. | M0 | R, U |
| REL-011 | The desktop app MUST run without installation from the portable archive, writing only to the locations in [LOC-005](004-local-data.md). The Windows programs are built with the C runtime linked statically (KC-256), and `package verify portable` and `package verify installer` fail if a program imports a DLL outside the list of DLLs that every supported Windows has; a test reads the DLLs that the Windows programs import. | M1 | U, M |
| REL-012 | Installing or updating MUST NOT require administrator rights on Windows, and MUST preserve the user's store and keychain item; a test reads the installer's privilege setting (KC-239), and packaging refuses an installer script that would ask for elevation. | M1 | U, M |
| REL-013 | Every release MUST have notes written for users: what is new, what changed, what was fixed, known problems, and how to verify the download. The known problems come from `packaging/known-problems.md`, which says `None known.` on a line of its own when there are none; `cargo xtask release-notes` fails without that text, and `cargo xtask release-notes rehearsal` writes the notes a release made now would carry, which nothing runs by itself since 2026-12-27 (ADR-0020). | M1 | U, R |
| REL-014 | Until artifacts are signed, the release notes and download page MUST say so and explain the operating-system warnings the user will see. The notes describe the Windows SmartScreen dialog and Smart App Control (KC-241), the macOS refusal at first start and where the user allows the app (KC-240), that the macOS signature is ad hoc and not a Developer ID, and how to check a download against `SHA256SUMS` on each system, what a match shows (the download is complete and is the file this release lists) and that it is not a signature; that Smart App Control first asks Microsoft's service and blocks an unsigned app only when the service cannot tell, with no way to allow a single app; and that macOS offers Open Anyway for about an hour after the first attempt. `cargo xtask release-notes` writes that text after the changelog's section for the version, so that no release can leave it out. | M0 | U, R |
| REL-015 | From the first release whose app keeps an item in the keychain, the release notes MUST also explain any keychain prompt that follows an update of an unsigned macOS build (KC-093). The notes name the item from the constants of the desktop vault, and cannot be written when a release build does not keep its key in the system keychain, so that the paragraph cannot outlive what it describes. | M1 | U, R |
| REL-053 | Every published release's artifacts and checksums MUST stay downloadable from its release page, so that the user can return to an earlier version. | M1 | R |
| REL-054 | Windows x64 MUST also be released as an MSI package for managed deployment, installing per user without administrator rights by default (REL-012). | M13 | M |
| REL-055 | Windows ARM64 MUST be released as an installer and a portable archive, like x64. | M13 | M |
| REL-056 | The Windows installer MUST add a Start menu entry, offer a desktop shortcut and offer to start the app when it finishes. | M1 | M |
| REL-057 | Each release from M11 MUST include Linux x64 and ARM64 artifacts as an AppImage, a deb package, an rpm package and a tar archive, each listed in `SHA256SUMS` and attested (SEC-084). | M11 | M, U |
| REL-058 | Linux packages MUST install a desktop entry and an icon, and the deb and rpm packages MUST declare their runtime dependencies (KC-179). | M11 | M |
| REL-059 | The Windows installer and the macOS app bundle MUST register the `firecraft://` link scheme and FireCraft's bundle file extension for the current user (KC-183). The portable archive registers nothing, and the app says how to open links without it. | M9 | M |
| REL-060 | The deb and rpm packages MUST register the same link scheme and file extension through their desktop entry. The AppImage and the tar archive do not, and the app says so. | M11 | M |

## 5. Signing

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-020 | The owner decides how Windows and macOS artifacts are signed (OD-3). Options MUST be recorded in a decision record before M13 starts, with their cost and what each requires of the owner. | M13 | R |
| REL-021 | Signing credentials MUST be usable only by the release process of SEC-084 on a protected tag, and MUST NOT be exportable from wherever they are held. | M13 | R |
| REL-022 | Signed macOS artifacts MUST be notarized and stapled; signed Windows artifacts MUST carry a timestamp so that they stay valid after the certificate expires. | M13 | M |

## 6. The web deployment

The owner placed the reference deployment on Firebase Hosting (OD-4). A Hosting site has host names
of its own, which gives the app the origin of its own that its stored keys need. Hosting also has
properties that the requirements below answer: one site answers at two host names, Google serves
helper files on every site, and the host sees every visitor's address (KC-097 to KC-104).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-030 | The reference web deployment MUST be a Firebase Hosting site that serves the app's files and nothing else of the project's, apart from the files the host serves under its reserved paths on every site (KC-099), in a Firebase project kept for FireCraft's own hosting (OD-4). Whether another site may share that project is part of the same decision, because of what a deploy identity can reach (REL-035). A path under an origin shared with other content MUST NOT be used, because every page on an origin can use the app's stored keys and data (T13 in [spec 003](003-security-privacy.md)). The deployment is published by the release process, which is open (SEC-084, OA-17). | M1 | R |
| REL-031 | The deployment's origin MUST serve only the newest release that is not withdrawn (QA-112), which shows its version. Earlier releases stay available as archives to download and self-host, not as pages on the same origin, so that an old version with a known flaw cannot act on current data. | M1 | W, M |
| REL-032 | The reference deployment MUST send the policy of SEC-070 and its other security headers as response headers, set in a `firebase.json` that the deployment step `cargo xtask package hosting` makes from the build for the canonical origin, byte for byte the web archive's sample for that origin (KC-098); the repository keeps that step, not a copy of the file, because the policy names the build's hashed files. Those headers are `Content-Security-Policy` (the page's policy, with the script and the tab icon each named by exact URL where SEC-070 asks for it, and `frame-ancestors 'none'`), `X-Frame-Options: DENY`, `Cross-Origin-Opener-Policy: same-origin`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Strict-Transport-Security` (a host that sets its own, as Firebase Hosting does on its default domains, KC-098, replaces it), and `Content-Type: application/wasm` for the module. The policy names no address for violation reports, because the project runs no server to receive them (PRD-004, PRD-005). For hosts that cannot send headers, the policy MUST also be declared in the page itself, and the limits of doing so MUST be stated in the security documentation. The repository's samples MUST also send `Cache-Control: no-cache` for the page and a one-year `immutable` lifetime for the files named by their hash, MUST give no path the same header from two rules (KC-258), and MUST name the origin they were made for; `package verify web` MUST make them again for that origin and refuse any byte that differs. The samples' README MUST say that the policy fits one origin only, and that the app does not start on another domain the host serves (on Firebase Hosting the second default domain, KC-257) unless the samples are made for it or it redirects to the chosen one. | M1 | W, R, U |
| REL-033 | The web archive MUST be deployable to any static host. The user guide documents the required MIME types, recommended headers and how to verify the files (SEC-073). | M1 | M |
| REL-034 | The reference deployment MUST have one canonical origin: the site's `web.app` host name, or a custom domain if the owner connects one. Opened at any other host name that serves the same files (KC-097), the app MUST NOT read or save local data and MUST send the user to the canonical origin. The canonical origin MUST be named in a file of the deployment (`canonical-origin.txt`, written by `cargo xtask package hosting`, which writes only an origin the app reads as exactly itself and refuses a configuration that would not serve the file as it is), not in the build; without that file the web app treats its own origin as canonical. The app asks its own origin for the file at start, before it opens anything. It asks only at an `https` origin in a secure context, or at a loopback address (SEC-021), for which a name below `localhost` does not count. Anywhere else, also at an `http` origin that the user told the browser to trust, it reads and saves no local data, says why, and sends the user nowhere. The deployment has no such file when the server answers 404 or 410, or answers with a page (media type `text/html`), which a host that serves its page for every unknown path does. When the file is there but cannot be read, or names no origin of the form `https://host[:port]` (`http` for a loopback host only), the app reads and saves no local data and sends the user nowhere. Where the host sends the header policy of REL-032, the app does not start at all at another host name of the site, because the policy names its script at the canonical origin: nothing is read or saved there, and the redirect applies only where no header policy made for another origin is sent. Where the page keeps nothing because its address is not the site's main one, Home and Settings → Data say why: the page is taking the user there, the main address could not be read and reloading the page tries again, or the page came over plain HTTP. | M1 | U, W, UI |
| REL-035 | Deploys MUST run as an identity that can deploy this site and nothing else, without a long-lived key in the repository's secrets where the host allows it (KC-102). If the roles the host offers reach every site of a project, which KC-102 leaves to be settled, the app's site MUST be the only site of its project. Web tests before a release MUST run on a preview channel, whose origin is separate from the live site's (KC-101). A preview channel's files are made for the channel's own origin (`cargo xtask package hosting --origin`), never with the live site's `canonical-origin.txt`, which would send testers to the live site. | M1 | R |
| REL-036 | The app's site MUST NOT serve analytics, tracking or any other code that is not part of the release, apart from the files the host serves under its reserved paths on every site (KC-099), which the page's policy never admits (SEC-070); and the page MUST NOT load any of them (SEC-071, PRD-005). | M1 | W, R |
| REL-037 | Use of the hosted app MAY be measured only from the host's own request logs, which need no code in the page (KC-100). When the owner turns them on, the privacy statement (SEC-093) MUST say what is logged, including IP addresses, for how long, and who can read it. | M1 | R |
| REL-038 | A project site that presents FireCraft, links to the downloads and to the web app, and carries the privacy statement SHOULD be published as a Hosting site in a Firebase project other than the app's (REL-035), with an origin of its own, so that nothing on it can reach what the app stores. It MAY use Google Analytics, loaded only after the visitor agrees (KC-105, OD-11); the `W` check is that the site sends no request to an analytics host before the visitor agrees. | M2 | W, R |

The project site is ordinary static HTML. The Rust-only rule of
[ADR-0001](../decisions/0001-pure-rust-egui.md) concerns the app, not this site.

## 7. The release process

1. Confirm the milestone's exit criteria and the release gates (QA-110).
2. Update `CHANGELOG.md` and the version; merge by pull request, or, while there is one maintainer,
   push as QA-024 says.
3. Tag. The release process builds, tests, signs, attests, packages and publishes a draft release,
   with the web archive among its artifacts. **There is none today** ([ADR-0020](../decisions/0020-no-github-actions.md)):
   until the owner has decided how releases are built (OA-17), no release is made and no version tag
   is pushed.
4. Run the manual checklist (REL-042) on each tier-1 platform against the draft's artifacts.
5. Publish the release and deploy the web build, replacing the previous version.
6. Watch issues for 48 hours; withdraw the release if it is harmful (QA-112).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-040 | The steps above MUST be followed for every release, and the completed checklist kept with the release. | M1 | R |
| REL-041 | Publishing a release and deploying the web build MUST each require an explicit action by the owner. Nothing is published automatically on merge. The approval is given in a protected environment, which holds every release secret. The release process MUST refuse to continue when that environment is missing, has no required reviewer (KC-215) or lets anything but tags `v*.*.*` deploy to it (KC-253), and it never creates a second release of a tag (KC-254); it reads the tag again before publishing, so that a tag moved after its verification is refused. **Open since 2026-12-27:** no release process exists (SEC-084, OA-17). | M0 | R |
| REL-042 | The manual release checklist MUST live at `docs/release-checklist.md` from M1. It lists every due requirement that is verified by manual script (M), each with its steps, the systems it is done on and what to record; `cargo xtask specs` fails when such a requirement has no entry, or when an entry names a requirement whose Verify cell does not name M. A completed copy is kept with the release (REL-040), and each requirement it checks gets its record under `docs/evidence/` (QA-038). | M1 | U, R |

## 8. What only the owner can do

| # | Action | Needed for | By |
| --- | --- | --- | --- |
| OA-1 | While there is one maintainer (ADR-0016): add a rule for `main` that refuses force-pushes and deletion. When a second maintainer joins, or earlier if the owner asks, protect `main` in full: changes by pull request only, branches up to date before merging, squash merging only, no force-push and no deletion. Required approvals stay at zero until there is a second maintainer, because an author cannot approve their own pull request (QA-101) | SEC-087, QA-024, QA-102 | M0 |
| OA-2 | Turn on secret scanning with push protection, private vulnerability reporting, and dependency alerts | SEC-086, SECURITY.md | Now |
| OA-3 | Create the Firebase project and the Hosting site for the web build on a Google account the owner controls, and give the release process an identity that can deploy to it, once OA-17 has settled what that is (OD-4, REL-035) | REL-030 | M1 |
| OA-4 | Confirm the license (OD-1) and the name (OD-7) | ADR-0008, PRD-040 | Before outside contributions |
| OA-5 | Decide on code signing and obtain what it needs (OD-3) | REL-020 | Before M13; sooner means signed pre-releases |
| OA-6 | Provide a dedicated Firebase test project for nightly live tests (OD-5). Point-in-time history, Enterprise databases and Identity Platform tenants cannot be proven on the emulators alone | QA-064 | After M2; needed by M7 |
| OA-7 | If one-click Google sign-in is wanted (OD-2): register an OAuth client in a Google Cloud project kept for it, separate from development (KC-384), read on its Data Access page how Google classes each scope (KC-006a), and take it through Google's brand and scope verification, which needs a home page and a privacy policy on a verified domain, a demonstration video and Google's sign-in button, and can take months (KC-006, KC-379, KC-383) | CON-082 | Start by M8; needed in M11 |
| OA-8 | Add a code of conduct with a private contact route | Community health | Before outside contributions |
| OA-9 | Say what "analytics" should cover (OD-11). If request logs for the hosted app or analytics on the project site are wanted, turn them on in the Firebase project | REL-037, REL-038 | M1 |
| OA-10 | Say whether features that can send data to a destination the user chooses are wanted as drafted: the assistant, and network access from scripts (OD-12) | Specs 014, 016 | Before M9 |
| OA-11 | Open publisher accounts for the Chrome Web Store, Microsoft Edge Add-ons and Firefox Browser Add-ons, so that the browser companion can be published | EXT-090 | M12 |
| OA-12 | Find a fluent reviewer for each interface language catalog; a catalog without one ships labeled as machine-translated | UX-347 | M11 |
| OA-13 | Before the first release tag: create the environment `release` with the owner as required reviewer, limited to tags `v*.*.*`; add a rule that lets only the owner create tags `v*` and lets nobody move or delete them; register a signing key with the hosting service and sign release tags with it | REL-003, REL-041 | M0, before the packaging dry run |
| OA-14 | In the repository's settings, switch off what would run on GitHub (ADR-0020): Actions disabled for the repository, Dependabot's version and security updates off, the default setup of code scanning off. The repository cannot show whether this is done. Dependency alerts and secret scanning (OA-2) are not part of it. If Actions ever comes back: a read-only default token, no approval of pull requests by Actions, approval for the runs of every outside contributor, only actions owned by GitHub, and no repository-level secret | QA-095, SEC-083 | Now |
| OA-15 | In a Google Cloud project made for this test only (the choice of "Personal mode" cannot be undone, KC-377), create a desktop OAuth client on Google's Personal mode page and download its file; keep it out of the repository. Then (a) open in a browser, by hand, the sign-in address the maintainer gives for this action, whose redirect address is `http://127.0.0.1` with a port nothing listens on, once without a path and once with one; after consent the browser fails to load a page, and its address bar shows where Google sent it: report whether `state`, `code` and `scope` come after `?` or after `#`, and whether the address with a path was accepted (KC-362, KC-363), never the values; (b) report the names of the members of the downloaded file, never their values (KC-394). The answers go into the register as Observed. No build of FireCraft is needed | CON-080, CON-129, SEC-012, SEC-127 | Now; the Google sign-in rows of M1 are not completed without it |
| OA-16 | Sign in once with that client in a build of M1, add one project, sign in a second time, and sign out. Report what happened, including whether the second sign-in returned a refresh token (KC-366) and which project a refused request named, if one was refused (KC-395) | CON-080, CON-106, CON-131 | Before the M1 release |
| OA-17 | Decide how releases are built, now that nothing runs on GitHub: SEC-084 asks for a build by continuous integration from a tag, and no such place exists. Until then no release is made, the packaging dry run of M0 and the preview of M1 wait | SEC-084, REL-003, REL-010, REL-030, REL-041 | Before the first release tag |

## 9. After 1.0

Everything that one of the five compared tools offers is scheduled in a stage above. What none of
them offers stays unscheduled, in the order currently proposed (OD-6). Each item becomes a
specification before it becomes code.

1. Editing, testing and deploying Security Rules for Firestore and Cloud Storage.
2. Remote Config, Cloud Messaging test sends, Cloud Functions listing and logs.
3. Managed export and import between Firestore and Cloud Storage.
4. Bucket configuration: lifecycle, cross-origin settings, retention.
5. Right-to-left layout and further interface languages.
6. What the compared tools add after the parity matrix was compiled and the owner leaves out of 1.0
   (REL-009).

## 10. Risks to delivery

| Risk | Effect | Response |
| --- | --- | --- |
| The interface toolkit cannot expose accessibility on the web (KC-086) or shape some scripts (KC-087) | Web accessibility and some data rendering fall short | Stated honestly in the app (UX-132, UX-066); desktop is the accessible path; revisit as the toolkit improves |
| The WebAssembly build is larger than budgeted (KC-085) | Slow first load | Measure at M0; split optional features; revise ARC-065 by decision |
| Browser storage is evicted | Saved connections and queries vanish on the web | Persistent-storage request, clear warning, settings export (LOC-034) |
| Behavior we rely on is undocumented (KC-003, KC-019, KC-072) | A silent change by Google breaks a feature | Guard tests, and the canary (QA-011, QA-053), which runs only by hand since 2026-12-27 |
| Emulator and production differ | Tests pass, production fails | Live contract tests once a test project exists (QA-064) |
| Unsigned pre-releases trigger operating-system warnings | Fewer people try early versions | Explain in release notes (REL-014); the web build needs no install |
| A single maintainer | Reviews and releases stall, and no second person checks security-sensitive changes | Gates are automated where possible; independent automated review until a second maintainer exists (QA-101); an outside review before 1.0 (SEC-102); the specs let others contribute safely |
| The hosted app exceeds the no-cost plan's monthly transfer allowance (KC-103) | The host switches the site off until the next month | Long cache lifetimes for content-hashed files; the owner watches usage and decides whether to move to the paid plan; the desktop apps and the web archive are unaffected |
| Full parity is a large scope: the union of five tools, one of them several years into development | 1.0 is far away | Each stage ends in a release that is useful on its own; the parity matrix shows progress row by row; the owner can set a row aside by a recorded decision |
| Google's verification of the sign-in client takes months (KC-006) | One-click sign-in misses its stage | Sign-in with a client the user supplies needs no verification and ships in M1 (KC-377); one-click waits for OD-2 and OA-7 |
| Google sign-in is built from Google's documentation and tested against stand-ins; the documentation contradicts itself in places (KC-362, KC-363, KC-366) | The first sign-in with a real account fails | The flow refuses what it does not expect instead of guessing; the doubtful points are settled by hand before the release (OA-15), and a real sign-in is an exit step of M1 (OA-16) |
| No suitable pure-Rust script interpreter exists, or it is too large for the web build | Scripting is delayed or limited on the web | Settled by knowledge check before M9 starts; the platform difference would be stated in the capability matrix |
| The hosting platform changes what it serves on the app's origin (KC-099) | The app's content security policy admits code the project did not ship | The policy names the app's own files (SEC-070); a canary for the response headers and the reserved paths is planned; nothing would run it nightly today (ADR-0020) |
| The web key design does not work as designed (KC-084, KC-089, KC-091) | Saved data or saved credentials on the web are delayed | A prototype comes first in M1 (LQ-4 in spec 004); session-only credentials need none of it |

## 11. Updates

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| REL-050 | The Help menu MUST offer **Check for updates**, which performs the release check of SEC-025 once, on request, even when the automatic check is off, and reports the result, including a failed check. It is the command `app.check_updates` (effect `local`, runs as a call; no request to a project). | M13 | U, UI |
| REL-051 | An update notice MUST show the new version and its release notes from the release check's response (KC-180), rendered as inert text (SEC-030), and MUST open the release page in the system browser only when the user asks. | M13 | UI |
| REL-052 | The update notice SHOULD offer to download the installer for the current platform and verify it against the release's checksum and provenance attestation before showing it in the file manager, once its download hosts are on the allow list (KC-180). FireCraft MUST NOT start the installer or replace itself (SEC-025); the download is the command `app.download_update` (effect `local`, runs as a job). | M13 | U, M |
