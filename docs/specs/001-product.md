# 001 · Product

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

FireCraft is a free, open-source desktop and web application for administering Firebase projects.
It replaces slow, click-heavy work in the Firebase console, and the paid desktop tools that fill
that gap, with one fast, safe and good-looking interface whose data and credentials never leave the
user's device.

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
| Each covers a different subset of services | Firestore, Authentication, Storage and Realtime Database in one tool at 1.0 |
| None offers the same app on desktop and in the browser | One codebase: Windows, macOS and web |
| Credential handling varies and is often undocumented; some send usage data to third parties | Keychain-backed vault, encrypted local store, no telemetry, a public threat model |
| Safety features are uneven: undo, read-only and production warnings rarely come together | Safety rails are built into the command layer, so every feature inherits them |
| Closed source: users cannot check what a tool holding production keys does | Open source, reproducible releases |

## 3. Principles

These rank above any single feature. When two requirements conflict, the earlier principle wins.

1. **Private and local.** No FireCraft server exists. Nothing about the user, their projects or
   their usage is sent anywhere except the Google endpoints needed to carry out what they asked.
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

- Cover the everyday administration of **Cloud Firestore, Firebase Authentication, Cloud Storage for
  Firebase and Realtime Database**.
- Connect with a **service account key**, an existing **`gcloud` sign-in** (desktop), a
  **temporary access token**, or the **Firebase Local Emulator Suite**.
- Ship for **Windows, macOS and the web** from one Rust codebase.
- Meet the security, accessibility, performance and quality bars set in specs 002, 003, 006 and 012.

### Non-goals

| Not doing | Why |
| --- | --- |
| A hosted service, accounts, sync or collaboration through a FireCraft server | Breaks principle 1 |
| Telemetry, analytics or automatic crash reporting | Breaks principle 1 |
| Paid features, license keys or usage limits | Breaks principle 7 |
| Replacing the Firebase console for project setup, billing, IAM or product configuration | Rare tasks the console already does well |
| Firestore in Datastore mode | A different data model and API |
| Acting as an end-user client that is subject to Security Rules | FireCraft is an admin tool; rule-simulation features are separate and explicit |
| Maps with third-party tiles, link previews, or anything that fetches third-party content automatically | Breaks principle 1; see [SEC-031](003-security-privacy.md) |
| A built-in AI assistant | Would send project data to a third party. A local automation interface is in the backlog instead |

### After 1.0 (backlog, unscheduled)

Real-time listeners for Firestore, point-in-time recovery views, index and Security Rules
management, query explain, Firestore Enterprise pipelines and vector search, one-click Google
sign-in, user scripts, a local automation (MCP) server, Remote Config, Cloud Messaging, Cloud
Functions, Linux packages, additional languages, data masking during transfer. See
[Delivery](013-delivery.md).

## 6. Scope by milestone

| Milestone | Theme | Outcome for the user |
| --- | --- | --- |
| M0 | Foundation | The app opens on Windows, macOS and web with the full shell, both themes and settings; the build, test and release pipeline works end to end |
| M1 | Connections | Add, tag, lock and switch between projects and emulators; credentials stored safely |
| M2 | Firestore explorer | Browse, query and edit documents in table, tree and JSON views; saved queries; activity log and undo |
| M3 | Firestore data movement | Import, export, copy, move, rename, transfer, bulk-edit and back up; background jobs |
| M4 | Authentication | Find, create, edit, disable, delete, import and export users |
| M5 | Cloud Storage | Browse, upload, download, preview and manage files and metadata |
| M6 | Realtime Database | Browse large trees, edit, query, import, export and watch live changes |
| M7 | 1.0 hardening | Accessibility and security audits, performance budgets met, signed installers, user guide |

Each of M1 to M6 ends in a public pre-release (0.x). Detailed exit criteria are in
[Delivery](013-delivery.md).

## 7. Platforms

| Tier | Platform | Commitment |
| --- | --- | --- |
| 1 | Windows 10 22H2 and Windows 11, x64 | Built, tested and released on every version |
| 1 | macOS 13 and later, Apple silicon and Intel (universal binary) | Built, tested and released on every version |
| 1 | Web: current and previous major versions of Chrome, Edge, Firefox and Safari, with WebGPU or WebGL2 | Built, smoke-tested and deployed on every version |
| 2 | Windows 11 on ARM64 | Built on every version; tested before each minor release |
| 3 | Linux x64 and ARM64 | Expected to build because the stack supports it; packaged after 1.0 |

The web build is a static site with no server-side code. Anyone may host their own copy.

## 8. Product requirements

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| PRD-001 | FireCraft MUST be free of charge. No feature, project count, data volume or time period may be gated by payment, license key, registration or account. | M0 | R |
| PRD-002 | FireCraft MUST run on every tier-1 platform in section 7 from a single codebase. | M0 | E, W |
| PRD-003 | Every feature MUST be available on both desktop and web unless the [platform capability matrix](002-architecture.md#8-platform-capability-matrix) lists a technical reason. Where a feature is missing, the interface MUST say so and say why. | M0 | R, UI |
| PRD-004 | FireCraft MUST work without any server operated by the project. It MUST NOT contact any host other than those on the egress allow list in [SEC-020](003-security-privacy.md). | M0 | U, E, R |
| PRD-005 | FireCraft MUST NOT collect or transmit telemetry, analytics, usage statistics or crash reports. | M0 | U, R |
| PRD-006 | FireCraft MUST NOT require the user to create an account with the project or sign in to anything other than their own Google Cloud credentials. | M0 | R |
| PRD-007 | Everything FireCraft saves MUST be stored on the user's device, and the user MUST be able to export it, import it and erase all of it from within the app. | M1 | E |
| PRD-008 | The interface MUST offer light and dark themes and follow the operating system or browser preference by default. | M0 | UI |
| PRD-009 | The interface MUST remain fully usable at every window width from 360 to 3840 logical points and at interface scales from 80% to 200%. | M0 | UI |
| PRD-010 | Every action MUST be reachable and operable by keyboard alone. | M0 | UI |
| PRD-011 | The interface MUST meet the accessibility requirements in [spec 006](006-app-shell-design-system.md#9-accessibility), which target WCAG 2.2 level AA where its criteria apply to a native or canvas application. | M7 | UI, M |
| PRD-012 | The user MUST be able to work with several connections at once, including several projects, several credentials and a mix of real projects and emulators. | M1 | E |
| PRD-013 | Every operation that changes remote data MUST pass through the safety policy in [spec 003, section 7](003-security-privacy.md#7-protecting-the-users-data-from-mistakes): read-only connections, production confirmation and the activity log. | M2 | U, E |
| PRD-014 | The interface MUST NOT present partial, skipped, unsupported or failed work as success. Counts of what succeeded, failed and was skipped MUST be shown for every multi-item operation. | M2 | U, UI |
| PRD-015 | Before an operation that will read or write more than a configurable number of items (default 1,000) or more than a configurable volume of data, FireCraft MUST show the expected size and ask to continue. | M2 | UI, E |
| PRD-016 | FireCraft MUST show a running **session cost meter** per connection: what it has issued in the units each service is billed by (reads, writes and deletes for Firestore; bytes downloaded for Realtime Database; requests and bytes transferred for Storage). A session runs from the start of the app, or the loading of the page, until it closes, and the user can reset the meter at any time. The meter counts what FireCraft caused. It is not a bill, and it marks figures that are estimates. | M2 | U, UI |
| PRD-017 | With no network connection, the desktop app MUST start, and the web app MUST keep working once loaded, letting the user see and manage local data (connections, saved queries, settings, activity log). Remote operations MUST then fail with a message that names the cause. | M1 | E |
| PRD-018 | All user-facing text MUST go through the translation layer. English is the only language required for 1.0. | M0 | U |
| PRD-019 | FireCraft MUST meet the performance budgets in [ARC-060 to ARC-066](002-architecture.md#10-performance-budgets). | M7 | B |
| PRD-020 | Every command (ARC-030) MUST be available headlessly through the command-line interface. | M1 | U, E |
| PRD-021 | A user guide covering installation, connecting, each service and the safety features MUST ship with 1.0, in the repository and reachable from the app's Help menu without requiring a network connection for the core pages. | M7 | M |
| PRD-022 | Destructive and bulk operations MUST offer a preview of what will change before they run. | M3 | UI, E |

### Name and identity

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| PRD-040 | The product MUST be named **FireCraft** (OD-7). Machine names use `firecraft`. The application identifier is `io.github.georgemilroy.firecraft`. | M0 | R |
| PRD-041 | The name, icon and interface MUST NOT use Google's or Firebase's logos or suggest endorsement. "Firebase" and product names appear only as plain text describing the services supported. Every About screen and the README MUST carry the trademark notice. | M0 | R |
| PRD-042 | Feature names MUST be FireCraft's own plain descriptions. They MUST NOT reuse another product's coined or trademarked feature names. | M0 | R |
| PRD-043 | FireCraft MUST NOT present itself as part of, or affiliated with, the ArtCraft "Craft" application family. Its icon and visual identity MUST be original. | M0 | R |

## 9. How success is judged

There is no telemetry, so success is judged by things that can be checked directly:

- every requirement due at a milestone is verified by the method it names;
- the release checklist in [Delivery](013-delivery.md) passes on each tier-1 platform;
- the performance budgets hold in continuous integration;
- zero open high or critical security findings at each release;
- issues and discussions from users, read by people.

## 10. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| PQ-1 | Is "FireCraft" clear to use as a name (OD-7)? A trademark search is the owner's call. | M0 |
| PQ-2 | Which post-1.0 service comes first (OD-6)? | M7 |
