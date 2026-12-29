# 001 · Product

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-21 |

## 1. Purpose

FireCraft is a free, open-source desktop and web application for administering Firebase projects.
It replaces slow, click-heavy work in the Firebase console, and the paid desktop tools that fill
that gap, with one fast, safe and good-looking interface whose credentials never leave the
user's device and whose data goes nowhere but the user's own Google projects, unless the user sends it to a
destination they set up themselves (principle 1).

This document states what FireCraft is for, who it serves, what is in and out of scope, and the
product-level requirements every other specification inherits.

## 2. The problem

People who run Firebase projects regularly need to do things the console makes hard:

- find and fix records with queries that have more than one condition, and see results as a table;
- edit many documents or users at once;
- move data between production, staging and the local emulators;
- import and export in formats other tools understand, without losing types;
- look inside large Realtime Database trees and Storage buckets without the page freezing;
- do all of it without fear of damaging production by mistake.

Existing desktop tools address parts of this. [Competitive analysis](../research/competitive-analysis.md)
records what five of them offer. The gaps FireCraft closes:

| Gap in the field | FireCraft's answer |
| --- | --- |
| The capable tools are paid, by subscription, seat or project count | Free, with nothing gated |
| Each covers a different subset of services and features | Firestore, Authentication, Storage and Realtime Database in one tool, with everything the five tools offer between them by 1.0 |
| None offers the same app on desktop and in the browser | One codebase: Windows, macOS and web |
| Credential handling varies and is often undocumented; some send usage data to third parties | Keychain-backed vault, encrypted local store, no telemetry, a public threat model |
| Safety features are uneven: undo, read-only and production warnings rarely come together | Safety rails are built into the command layer, so every feature inherits them |
| Closed source: users cannot check what a tool holding production keys does | Open source, reproducible releases |

## 3. Principles

These rank above any single feature. When two requirements conflict, the earlier principle wins.

1. **Private and local.** No FireCraft server exists. Nothing about the user, their projects or
   their usage is sent anywhere except the Google endpoints needed to carry out what they asked.
   A feature that can send data anywhere else exists only where the user set that destination up
   themselves, and it shows what leaves, and where, in the forms that [spec 002](002-architecture.md#6-the-engine-commands-events-jobs) defines for the `external` effect. This is the default assumed under OD-12, which awaits the owner's answer.
2. **Safe by default.** The easy path cannot silently damage production. Destructive power is
   present but deliberate.
3. **Honest.** The interface says what really happened: partial results, unsupported cases, costs
   and failures are shown, never hidden.
4. **Fast and keyboard-first.** The interface responds at once, large data sets stay smooth, and
   every action is reachable without a mouse.
5. **Beautiful and consistent.** One design system, light and dark, from phone width to ultrawide.
6. **The same everywhere.** Desktop and web behave alike; every difference is documented and has a
   technical cause.
7. **Free and open.** No payment, account, license key or feature gate, ever.

## 4. Who it is for

| Persona | Needs | What matters most |
| --- | --- | --- |
| **Solo developer** building an app on Firebase | Inspect and fix data while developing; seed the emulator from production | Speed, zero setup, free |
| **Team engineer** (backend, mobile, web) on several projects and environments | Query, bulk-edit, migrate between environments | Multi-project, safety against production mistakes |
| **Support or operations agent** | Look up a user or an order, make a small correction | Read-only connections, clear undo, simple views |
| **Data or migration engineer** | Large imports, exports, transfers and backups | Resumable jobs, lossless formats, honest progress and failure reports |

## 5. Goals and non-goals

### Goals for 1.0

- Offer **everything the five compared tools offer between them**, as listed row by row in the
  [parity matrix](../research/parity-matrix.md), delivered in stages that each end in a release.
- Cover the administration of **Cloud Firestore, Firebase Authentication, Cloud Storage for
  Firebase and Realtime Database**.
- Connect with a **service account key**, an existing **`gcloud` sign-in** (desktop), a
  **temporary access token**, or the **Firebase Local Emulator Suite**.
- Sign in with **Google** as well, from M11.
- Ship for **Windows, macOS and the web** from one Rust codebase, and for **Linux** from M11.
- Meet the security, accessibility, performance and quality bars set in specs 002, 003, 006 and 012.

### Non-goals

| Not doing | Why |
| --- | --- |
| A hosted service, accounts, sync or collaboration through a FireCraft server | Breaks principle 1 |
| Telemetry, analytics or automatic crash reporting in the app | Breaks principle 1. The separate project site may count its own visitors (REL-038) |
| Paid features, license keys or usage limits | Breaks principle 7 |
| Replacing the Firebase console for project setup, billing, IAM or product configuration | Rare tasks the console already does well |
| Firestore in Datastore mode | A different data model and API |
| Acting as an end-user client that is subject to Security Rules | FireCraft is an admin tool; rule-simulation features are separate and explicit |
| Maps with third-party tiles, link previews, or anything that fetches third-party content automatically | Breaks principle 1; see [SEC-031](003-security-privacy.md) |
| An assistant that sends project data anywhere the user did not choose, or without showing what is sent | Breaks principle 1. The assistant of [spec 016](016-assistant.md) works with a model the user configures, local first |
| License keys, device limits, seat management | Nothing is licensed, so there is nothing to manage |

### After 1.0 (backlog, unscheduled)

What none of the five compared tools offers stays unscheduled: editing, testing and deploying
Security Rules for Firestore and Cloud Storage, Remote Config, Cloud Messaging test sends, Cloud
Functions listing and logs, managed export and import to Cloud Storage, and bucket configuration.
See [Delivery](013-delivery.md).

## 6. Scope by milestone

| Milestone | Theme | Outcome for the user |
| --- | --- | --- |
| M0 | Foundation | The app opens on Windows, macOS and web with the full shell, both themes and settings; the build, test and release pipeline works end to end |
| M1 | Connections | Add, tag, lock and switch between projects and emulators; sign in with a Google account on desktop and pick from its projects; credentials stored safely |
| M2 | Firestore explorer | Browse, query and edit documents in table, tree and JSON views; saved queries; activity log and undo |
| M3 | Firestore data movement | Import, export, copy, move, rename, transfer, bulk-edit and back up; background jobs |
| M4 | Authentication | Find, create, edit, disable, delete, import and export users |
| M5 | Cloud Storage | Browse, upload, download, preview and manage files and metadata |
| M6 | Realtime Database | Browse large trees, edit, query, import, export and watch live changes |
| M7 | Firestore operations | Live updates, document history and restore, index management and review, query explain, Security Rules viewing and export, creating and cloning databases |
| M8 | Firestore Enterprise and analysis | Pipeline queries, vector search, charts, schema tools, type and code generation, a map of GeoPoints, comparing documents, image previews |
| M9 | Scripting and automation | Scripts in JavaScript and TypeScript, scripts inside jobs, saved jobs, an automation interface for other programs |
| M10 | Service depth | Tenants, second factors, password hashes and tokens for Authentication; versions, signed URLs and media previews for Storage; rules and reading as a user for Realtime Database; masking of personal data |
| M11 | Workspace and reach | Google sign-in on the web, several windows, global search, bookmarks, dashboards, settings sync to the user's own project, Linux, more languages |
| M12 | Assistant and browser companion | An assistant that works with a model the user chooses; a browser extension that works beside the app |
| M13 | 1.0 hardening | Accessibility and security audits, performance budgets met, signed installers, user guide, full parity confirmed |

M1 ends in a preview for testers. Each of M2 to M12 ends in a public pre-release (0.x), and M13 in
1.0. Detailed exit criteria are in [Delivery](013-delivery.md).

## 7. Platforms

| Tier | Platform | Commitment |
| --- | --- | --- |
| 1 | Windows 10 22H2 and Windows 11, x64 | Built, tested and released on every version |
| 1 | macOS 13 and later, Apple silicon and Intel (universal binary) | Built, tested and released on every version |
| 1 | Web: current and previous major versions of Chrome, Edge, Firefox and Safari, with WebGPU or WebGL2 | Built, smoke-tested and deployed on every version |
| 2 | Windows 11 on ARM64 | Built on every version; tested before each minor release |
| 2, then 1 from M11 | Linux x64 | To be built and tested from M0, so that it never falls behind; since 2026-12-27 no machine does so (ADR-0020); packaged, tested and released on every version from M11 (PRD-060) |
| 2 from M11 | Linux ARM64 | Built on every version and tested before each minor release from M11 (PRD-060) |
| 3 | macOS 11 and 12 | The build is set to start there where the toolchain allows (PRD-062); not tested, and listed as untested |

The web build is a static site with no server-side code. Anyone may host their own copy.

## 8. Product requirements

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| PRD-001 | FireCraft MUST be free of charge. No feature, project count, data volume or time period may be gated by payment, license key, registration or account. | M0 | R |
| PRD-002 | FireCraft MUST run on every tier-1 platform in section 7 from a single codebase. The end-to-end proof is the release build of the desktop app, started hidden with `--self-test`, drawing frames of the app through its renderer and reading one back from the graphics adapter, which must show a known marker and the app's own drawing (QA-054), and logging the adapter's backend and device type, on Windows and macOS; the adapter may be a software one. The web build must start in a browser, and a browser that offers neither WebGPU nor WebGL 2 is told so by the page, in one message. That a frame reaches a visible screen is not part of the automated proof. On Linux the desktop proof is not applicable until M11 (PRD-060), when Linux becomes a desktop platform; Linux is built and tested from M0. | M0 | E, W, U |
| PRD-003 | Every feature MUST be available on both desktop and web unless the [platform capability matrix](002-architecture.md#8-platform-capability-matrix) lists a technical reason. Where a feature is missing, the interface MUST say so and say why. | M0 | R, UI, U |
| PRD-004 | FireCraft MUST work without any server operated by the project. It MUST NOT contact any host other than those on the egress allow list in [SEC-020](003-security-privacy.md). The unit proof is that the one network adapter refuses every other host before a name is looked up (SEC-020) and that no other code can open a connection (ARC-021). The end-to-end proof is QA-046: from M1, when test builds write an egress record of every request (QA-057), the end-to-end suite fails on any request to a host outside the list. The desktop adapter uses no proxy unless the user turns one on (SEC-028), so a recording proxy cannot observe its requests before then, and an end-to-end check needs the app's own record. The web build's requests are recorded by the browser from M0, and the web smoke test fails on a request to another origin (SEC-071). | M0 | U, W, R |
| PRD-005 | FireCraft MUST NOT collect or transmit telemetry, analytics, usage statistics or crash reports. | M0 | U, R |
| PRD-006 | FireCraft MUST NOT require the user to create an account with the project or sign in to anything other than their own Google Cloud credentials. | M0 | R |
| PRD-007 | Everything FireCraft saves MUST be stored on the user's device, apart from a settings sync file the user chooses to keep in their own project (LOC-052), and the user MUST be able to export it, import it and erase all of it from within the app. | M1 | E |
| PRD-008 | The interface MUST offer light and dark themes and follow the operating system or browser preference by default. | M0 | UI |
| PRD-009 | The interface MUST remain fully usable at every window width from 360 to 3840 logical points and at interface scales from 80% to 200%. Where the width divided by the scale is below 360 points, the window scrolls sideways over a layout 360 points wide (UX-042), and nothing is clipped, overlapped or lost. | M0 | UI |
| PRD-010 | Every action MUST be reachable and operable by keyboard alone. | M0 | UI |
| PRD-011 | The interface MUST meet the accessibility requirements in [spec 006](006-app-shell-design-system.md#9-accessibility), which target WCAG 2.2 level AA where its criteria apply to a native or canvas application. | M13 | UI, M |
| PRD-012 | The user MUST be able to work with several connections at once, including several projects, several credentials and a mix of real projects and emulators. | M1 | E |
| PRD-013 | Every operation that changes remote data MUST pass through the safety policy in [spec 003, section 7](003-security-privacy.md#7-protecting-the-users-data-from-mistakes): read-only connections, production confirmation and the activity log. | M2 | U, E |
| PRD-014 | The interface MUST NOT present partial, skipped, unsupported or failed work as success. Counts of what succeeded, failed and was skipped MUST be shown for every multi-item operation. | M2 | U, UI |
| PRD-015 | Before a command reads more than `safety.large_read_items` items (default 1,000, from 1 to 1,000,000), or more than `safety.large_read_mib` MiB by its estimate, FireCraft MUST show the expected number of items and bytes, taken from the command's estimate (section 6 of spec 002), and ask to continue; in the CLI the command needs `--confirm <the number of items>` (SEC-059). An item is what the service bills as one read: for Firestore, a document returned or skipped by an offset (FS-140); an entry of a listing counts as one. What is judged is the items read already, plus those the next page can deliver (the smaller of the page size and what is left of the query's own limit), plus the offset; a run on several targets is judged by its total. When one of those targets is removed or cannot be read while the question is open, or can be read again, or the page size changes, the question is asked anew with the numbers of the targets that are there and of that page size, and nothing is read for that; when none of them is left it closes. A read whose count is not known beforehand loads page by page (FS-009) and asks before the page that would take its total above the threshold. In the CLI such a read stops before that page, with exit code 1 and `command.confirmation_required`, whose fact `confirm` holds the least number that lets the read go on (SEC-059): the threshold, or one more than the items read or skipped already when that is larger; given `--confirm <n>`, where n is a whole number not less than that one, written in at most 20 decimal digits with no leading zero, a number above 18,446,744,073,709,551,615 being taken as that number, it reads at most n items. This is the one confirmation compared as a number and not as text (SEC-059), and a smaller number or other text fails as if none were given. The refusal prints the error and no item; a read that ended at n items says in its result that more may exist. `safety.large_read_mib` ranges from 1 to 1,048,576; its default is the owner's to set (PQ-3), and until it is set, only the count applies. While the settings cannot be read, are of a newer version, or hold a threshold that does not fit, the threshold is the lowest of its range. Writes are confirmed by count under SEC-052 and, from M3, SEC-053, not by this row; it does apply to what a change of documents reads before it can be asked for (the documents it changes that its caller did not give, and the entry that says whether a document has subcollections). Above the threshold such a change asks before it reads any of them, in one refusal with the confirmation of the change as far as its parameters tell it, judged by the strongest effect that the change can still turn out to have; `confirm` then holds the number of items it reads, since fewer are of no use, and the fact `reads` too. What only the documents show, such as that the change cannot be undone, may be asked for after that. In the interface the question also names the total at which FireCraft asks again: twice what is loaded, or what the next page brings the total to when that is more; a yes covers the reads of that view up to there. A refresh asks for as many pages as were loaded, and a yes covers them. | M2 | U, UI, E |
| PRD-016 | FireCraft MUST show a running **session cost meter** per connection and database: what it has issued in the units each service is billed by, from the stage of each service: reads, writes and deletes for Firestore from M2 (FS-140 to FS-142); requests and bytes transferred for Storage from M5; bytes downloaded and uploaded for Realtime Database from M6 (PRD-056). A session runs from the start of the app, or the loading of the page, until it closes; a run of the CLI is a session of its own that ends with the run. `usage.session.get` (local) returns the meter, and `usage.session.reset` (local, no confirmation) sets the figures of one connection, or of every connection, to zero. The meter counts what FireCraft caused, the reads that capture what undo needs included (SEC-055). It is not a bill, and figures that are estimates carry `~` (FS-142). | M2 | U, UI |
| PRD-017 | With no network connection, the desktop app MUST start, and the web app MUST keep working once loaded, letting the user see and manage local data (connections, saved queries, settings, activity log). Remote operations MUST then fail with a message that names the cause. A reload of the web app while offline is not supported, and the web app says so in its offline banner while it is running. | M1 | E, W, M |
| PRD-018 | All user-facing text MUST go through the translation layer. English is required from M0; the ten languages of UX-347 are required from M11 (spec 006). | M0 | U, E |
| PRD-019 | FireCraft MUST meet the performance budgets in [ARC-060 to ARC-066](002-architecture.md#10-performance-budgets). | M13 | B |
| PRD-020 | Every command (ARC-030) MUST be available headlessly through the command-line interface. The CLI MUST NOT accept a private key, a token or a passphrase as an argument (ARC-095); it reads them from a file named by an argument or from standard input. | M1 | U, E |
| PRD-021 | A user guide covering installation, connecting, each service and the safety features MUST ship with 1.0, in the repository and reachable from the app's Help menu without requiring a network connection for the core pages. | M13 | M |
| PRD-022 | Destructive and bulk operations MUST offer a preview of what will change before they run. | M3 | UI, E |
| PRD-023 | By 1.0 FireCraft MUST offer every capability listed in the [parity matrix](../research/parity-matrix.md), in the same form or in the different form the matrix records, except rows the owner has set aside by a recorded decision. | M13 | R |

### Name and identity

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| PRD-040 | The product MUST be named **FireCraft** (OD-7). Machine names use `firecraft`. The application identifier is `io.github.georgemilroy.firecraft`. | M0 | R, U |
| PRD-041 | The name, icon and interface MUST NOT use Google's or Firebase's logos or suggest endorsement. "Firebase" and product names appear only as plain text describing the services supported. Every About screen and the README MUST carry the trademark notice. On macOS the application menu's About item opens the system's About panel, which is an About screen as well: the app bundle's credits file carries the notice, taken from the README, so that the panel shows it (KC-259). | M0 | U, UI, R |
| PRD-042 | Feature names MUST be FireCraft's own plain descriptions. They MUST NOT reuse another product's coined or trademarked feature names. | M0 | R |
| PRD-043 | FireCraft MUST NOT present itself as part of, or affiliated with, the ArtCraft "Craft" application family. Its icon and visual identity MUST be original. They are the brand kit in [`brand/`](../../brand/README.md), and the app's icon files are built from the kit's images. | M0 | R, U |
| PRD-060 | From M11 Linux MUST be a supported platform: x64 built, tested and released on every version, and ARM64 built on every version and tested before each minor release, with the minimum distribution baseline stated (KC-179). | M11 | E, M |
| PRD-061 | The download page and the user guide MUST state the system requirements of each platform: operating-system versions, architectures, graphics support, memory and disk space, measured on a release build. | M13 | M, R |
| PRD-062 | The macOS build SHOULD set its minimum system version to macOS 11, where the toolchain and the dependencies allow (KC-200, KC-351), so that the app also starts on macOS 11 and 12; a test reads the deployment target recorded in each architecture of both macOS programs (`cargo xtask package verify dmg`) and fails above macOS 11. No machine tests those versions, and the download page MUST list them as untested. | M1 | U, R, M |
| PRD-050 | Every tab MUST show what the requests it issued since it was opened, or restored (UX-024), have cost in the meter's units (PRD-016), beside the session totals of its connection and database. A restored tab starts at zero, and resetting the meter resets the figure of every tab of that connection as well. | M2 | UI |
| PRD-051 | FireCraft MUST keep a **usage history** in the store family `usage_history` (section 2 of spec 004): each day's counts per connection, database and service, where a day runs from midnight to midnight in the time zone of `appearance.time_zone` (ARC-072). The counts are written on a task of their own, at most once a minute and when the app closes, so that no request waits for the store; a write that fails is logged and fails no request, and a crash loses at most the last minute's counts, which the view says. A run of the CLI writes its counts when it ends. On the web the counts of the last minute are lost when the tab is closed, since nothing is written then (LOC-069). A tab or a run of the CLI that does not hold the store (ARC-045) keeps its counts for the session only, and the view says so. The history is kept for `retention.usage_history_days` (default 30, from 1 to 365; LOC-032), can be cleared (`usage.history.clear`, which the CLI confirms with `--confirm usage_history`, SEC-124), and is viewable for today, yesterday, the last 7 days and the last 30 days (`usage.history.get`); a period longer than what is kept says so. It gives the counts of every day of the period, and those of one day alone when that is asked for (`day`). Each day names, by connection and database ID, the databases of real projects that its counts are of (`databases`), so that the mark for the edition (FS-140) is right for each day. What the meter marks as an estimate or as at least the count shown stays marked in the history, and failed and unknown writes are kept apart in it as well (FS-140 to FS-142). | M2 | U, UI |
| PRD-052 | The usage history MUST break each day's counts down by source (an interactive action in the interface or the CLI; a job, from M3; a script or the automation interface, from M9) and by the path a request named: for Firestore, the collection path with its document IDs, or the collection ID of a collection-group query. At most 1,000 distinct paths are kept per connection, database, service and day; further paths are counted together under "other paths", which the view names. A collection group is kept apart from the root collection of the same ID. | M2 | U, UI |
| PRD-053 | Each counter MUST have a short explanation of what it counts and what it cannot see, such as use of the same project by the Firebase console or other clients. | M2 | U, UI |
| PRD-054 | On an Enterprise database the meter SHOULD show read units where the API reports them (KC-134), and otherwise an estimate marked `~`. | M8 | C, UI |
| PRD-055 | The user MUST be able to hide the meter from the status bar (`interface.cost_meter`, on by default), in Settings and from the meter itself; FireCraft counts all the same, and the usage history stays reachable from the menu and the command palette. | M2 | UI |
| PRD-056 | For Realtime Database the meter MUST count bytes uploaded as well as bytes downloaded. | M6 | U |

## 9. How success is judged

There is no telemetry, so success is judged by things that can be checked directly:

- every requirement due at a milestone is verified by the method it names;
- the release checklist in [Delivery](013-delivery.md) passes on each tier-1 platform;
- the performance budgets hold on the reference machines;
- zero open high or critical security findings at each release;
- issues and discussions from users, read by people.

## 10. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| PQ-1 | Is "FireCraft" clear to use as a name (OD-7)? A trademark search is the owner's call. | M0 |
| PQ-2 | Which post-1.0 service comes first (OD-6)? | M13 |
| PQ-3 | What default should the read volume threshold of PRD-015 (`safety.large_read_mib`) have? It decides how often a user is asked before a large read. Until the owner sets it, only the count of PRD-015 applies. | M2 |
| PQ-4 | When may the web build on GPUI (ADR-0019) draw with WebGPU (PRD-002)? The toolkit tells nobody that a WebGPU device was lost, and a picture that no longer changes would still take input. Until it does, the program that starts the page asks for WebGL 2 alone, which is to be shown in a browser before that build ships; a browser that offers only WebGPU cannot run it. | M0 |
