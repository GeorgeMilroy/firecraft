# FireCraft specifications

These documents are the source of truth for what FireCraft does. Code implements a requirement
written here; it does not introduce behavior on its own. When code and spec disagree, one of them
has a bug, and the pull request that fixes it says which.

**Spec set version:** 0.2 · **Last updated:** 2026-12-20

Version 0.1 went to the project owner for review. Version 0.2 records the owner's decisions of
2026-12-19 (see [Decisions taken](#decisions-taken-by-the-project-owner)) and what follows from
them: Firebase Hosting for the web build, and a staged plan that ends in full parity with the five
tools of the [parity matrix](../research/parity-matrix.md).

## Index

| # | Specification | Covers | Status |
| --- | --- | --- | --- |
| 001 | [Product](001-product.md) | Vision, principles, users, scope, platforms | Approved |
| 002 | [Architecture](002-architecture.md) | Stack, workspace layering, engine and commands, platform seams, budgets | Approved |
| 003 | [Security and privacy](003-security-privacy.md) | Threat model, controls, supply chain | Approved |
| 004 | [Local data](004-local-data.md) | What is stored on the device, how it is encrypted, kept and removed | Approved |
| 005 | [Connections](005-connections.md) | Credentials, tokens, project and emulator discovery | Approved |
| 006 | [App shell and design system](006-app-shell-design-system.md) | Layout, navigation, themes, tokens, components, responsiveness, accessibility | Approved |
| 007 | [Cloud Firestore](007-firestore.md) | Browsing, querying, editing, indexes, history, pipelines | Approved |
| 008 | [Authentication](008-authentication.md) | User management | Approved |
| 009 | [Cloud Storage](009-storage.md) | Buckets, files, metadata | Approved |
| 010 | [Realtime Database](010-realtime-database.md) | Tree browsing, editing, live updates | Approved |
| 011 | [Data jobs](011-data-jobs.md) | Import, export, transfer, bulk changes, backups, activity log and undo | Approved |
| 012 | [Quality engineering](012-quality-engineering.md) | Gates, test strategy, where the checks run, definition of done | Approved |
| 013 | [Delivery](013-delivery.md) | Stages, release engineering, hosting, owner actions | Approved |
| 014 | [Scripting and automation](014-scripting-automation.md) | User scripts, scripts in jobs, saved jobs, the automation interface | Outline |
| 015 | [Dashboards](015-dashboards.md) | Charts, widgets, dashboards | Outline |
| 016 | [Assistant](016-assistant.md) | An assistant that works with a model the user chooses | Outline |
| 017 | [Browser companion](017-browser-companion.md) | A browser extension that works beside the app | Outline |

Supporting material:

- [Decision records](../decisions/README.md): why the significant choices were made.
- [Competitive analysis](../research/competitive-analysis.md): what existing tools offer and what FireCraft takes from the field.
- [Parity matrix](../research/parity-matrix.md): every capability of the five tools, the requirement that delivers it and the stage it arrives in.
- [Knowledge register](../research/knowledge-register.md): every external fact the specs rely on, with its source and verification status.

## How to read a requirement

```text
| FS-042 | Conditions MUST be combinable in AND and OR groups, nested to any depth the user needs (KC-034). | M2 | C, UI |
```

- **ID.** `AREA-NNN`. IDs are permanent: never renumbered, never reused. A dropped requirement stays
  in place, marked *Withdrawn* with the reason.
- **Statement.** One testable sentence. MUST, MUST NOT, SHOULD, SHOULD NOT and MAY are used as in
  [RFC 2119](https://www.rfc-editor.org/rfc/rfc2119) and [RFC 8174](https://www.rfc-editor.org/rfc/rfc8174).
- **Milestone.** When it is due: `M0`…`M13`, or `Later` (after 1.0, unscheduled). Milestones, also
  called stages, are defined in [Delivery](013-delivery.md). Nothing that a tool in the parity
  matrix offers is left at `Later` (QA-039).
- **Verify.** How it is proven, using the codes below. Every requirement names at least one.

| Code | Method |
| --- | --- |
| U | Unit test |
| P | Property-based test |
| C | Contract test at the API level: an adapter against what it adapts or a stand-in for it. That is the Firebase Local Emulator Suite, recorded Google responses and stand-in programs for what no emulator offers (QA-057), and the operating system's keychain |
| UI | Interface test through the accessibility tree and image snapshots (egui_kittest) |
| E | End-to-end test: a whole user journey through the CLI or GUI against the emulators |
| W | Web smoke test in a headless browser |
| B | Benchmark with a stated budget |
| R | Review: design, code or security review with a recorded outcome |
| M | Manual check from a written script, recorded in the release checklist |

### Area prefixes

| Prefix | Area | Spec |
| --- | --- | --- |
| PRD | Product | 001 |
| ARC | Architecture | 002 |
| SEC | Security and privacy | 003 |
| LOC | Local data | 004 |
| CON | Connections | 005 |
| UX | App shell and design system | 006 |
| FS | Cloud Firestore | 007 |
| AU | Authentication | 008 |
| ST | Cloud Storage | 009 |
| RT | Realtime Database | 010 |
| JOB | Data jobs, activity log, undo | 011 |
| QA | Quality engineering | 012 |
| REL | Delivery and release | 013 |
| SCR | Scripting and automation | 014 |
| DSH | Dashboards and charts | 015 |
| AST | Assistant | 016 |
| EXT | Browser companion | 017 |
| KC | Knowledge-register entry (not a requirement) | research |
| ADR | Decision record (not a requirement) | decisions |

## Status of a specification

| Status | Meaning |
| --- | --- |
| Draft | Being written or awaiting review. Not yet a basis for implementation. |
| Outline | Holds one requirement for each capability a user would name, for a stage that has not started. It is refined and reviewed as the first task of that stage ([REL-006](013-delivery.md)), and then becomes Approved. |
| Approved | Accepted by the project owner as the basis for implementation. |
| Implemented | Every requirement due so far is implemented and verified. |

A spec becomes *Approved* by the project owner's decision, given in a pull request review or
recorded under [Decisions taken](#decisions-taken-by-the-project-owner). On 2026-12-19 the owner
answered the decisions that spec set 0.1 put to them and directed that the product be built in
stages; specs 001 to 013 are Approved on that basis, including the requirements version 0.2 adds for
parity, which the owner asked for. Within an Approved spec, requirements due in M7 to M12 are still
outlines and go through REL-006 like the Outline specs. Under OD-8 and OD-10 that refinement is
approved by the independent review and reported to the owner with the stage's result, and the owner
can reverse any of it ([QA-101](012-quality-engineering.md)). Each requirement additionally carries its
own state in the traceability matrix generated by `cargo xtask trace` (see
[QA-030](012-quality-engineering.md)).

## Changing a specification

1. Open a pull request that changes only specs, decision records and the knowledge register.
2. State what changes for the user, which requirement IDs are added, changed or withdrawn, and which
   knowledge-register entries the change relies on.
3. A requirement that reverses a decision record needs a new decision record that supersedes it.
4. Code for the change comes in a later pull request that cites the requirement IDs.

Small clarifications that change no behavior may ride with the code pull request that needed them.

## Terms

| Term | Meaning |
| --- | --- |
| Connection | A saved way to reach one Firebase project or emulator: a credential plus settings such as environment tag and read-only mode |
| Credential | What proves who is calling: a service account key, a Google user sign-in (one for each account and OAuth client), or the emulator's built-in admin access |
| OAuth client | The registration Google requires of an app before a person can sign in through it: an ID and a secret, created in a Google Cloud project. In M1 the user supplies it (CON-129) |
| Grant | What a Google account has allowed an OAuth client to do, as a set of scopes. It belongs to the account, not to a connection, and ends when the user or Google revokes it |
| Signed-in account | A Google account whose refresh token FireCraft holds. Signing it out deletes the token, revokes the grant and removes the account's connections (CON-106) |
| Vault | The component that keeps credentials. On desktop they are stored encrypted under a key held in the operating-system keychain. On the web they are kept for the session, or saved under the user's passphrase |
| Store | The local database of everything else FireCraft saves on the device |
| Command | A registered, named operation with typed parameters that the GUI, the CLI and automation all invoke the same way |
| Effect | What a command does to the outside world: `local`, `read`, `write`, `destructive` or `external`, as defined in [Architecture](002-architecture.md#6-the-engine-commands-events-jobs) |
| Job | A long-running, cancellable command that reports progress and can resume |
| Activity log | The local record of every change FireCraft made, with what is needed to undo it |
| Environment tag | A label on a connection: Production, Staging, Development or Local |
| Typed JSON | FireCraft's lossless JSON encoding of Firestore values, defined in [Data jobs](011-data-jobs.md) |
| Stage | A milestone: a set of requirements that ends in a release, checked by its gates before the next one starts |
| Parity matrix | The list of every capability the five compared tools offer, each with the requirement that delivers it in FireCraft and its stage |
| Desktop | The native Windows and macOS apps, and from M11 the Linux app |
| Web | The browser build: the same app compiled to WebAssembly and served as static files |

## Decisions taken by the project owner

| # | Decision | Taken | Recorded in |
| --- | --- | --- | --- |
| [ADR-0001](../decisions/0001-pure-rust-egui.md) | egui on all three platforms | 2026-12-19 | The decision record |
| OD-4 | The web build is hosted on Firebase Hosting | 2026-12-19 | [Delivery, section 6](013-delivery.md#6-the-web-deployment) |
| OD-8 | FireCraft is released in stages. The gates of a stage are run and recorded when its work is done, and the next stage then starts without a further go-ahead | 2026-12-19 | [REL-006, REL-007](013-delivery.md) |
| OD-9 | 1.0 is the release with full parity: everything the five compared tools offer between them | 2026-12-19 | [PRD-023](001-product.md), [REL-008](013-delivery.md), the [parity matrix](../research/parity-matrix.md) |
| OD-10 | With one maintainer, review is carried out by independent automated reviewers | 2026-12-19 | [QA-101](012-quality-engineering.md) |

## Open decisions for the project owner

These are choices only the owner can make. Each has a default that the specs currently assume, so
none of them blocks the work in progress.

| # | Decision | Default assumed | Where |
| --- | --- | --- | --- |
| OD-1 | License | MIT OR Apache-2.0 | [ADR-0008](../decisions/0008-license.md) |
| OD-2 | "Sign in with Google" in one click needs an OAuth client that the owner registers and Google verifies. Verification needs a home page and a privacy policy on a verified domain, a demonstration video and Google's own sign-in button, which PRD-041 does not allow today (KC-379, KC-383), and can take months; if Google classes any requested scope as restricted, which is known only once OA-7 has started (KC-006a), it adds a yearly security assessment (KC-379). An unverified client is the other possibility: it shows a warning and stops at 100 users for good (KC-006), which ADR-0007 rejects. Google's terms say that developer credentials, client IDs included, may not be embedded in open source projects, while Google's own overview expects a desktop app's client to be embedded in the app (KC-381). Keeping the client out of the repository does not keep it out of the released apps, from which anyone can read it, and building it in needs a secret in the release environment (OA-14); whether that meets the terms is a reading of them that only the owner can make. Full parity includes one-click sign-in | Google sign-in ships on desktop in M1 with a client the user supplies, which needs no review (CON-080, CON-129). FireCraft ships no client of its own until the owner decides this; if the answer is yes, the client is kept out of the repository and one-click sign-in ships when Google has verified it (CON-082) | [ADR-0007](../decisions/0007-connection-methods.md), OA-7, OA-15, OA-16 |
| OD-3 | Code signing: an Apple Developer ID (macOS notarization) and a Windows signing certificate | Unsigned pre-releases; signing required for 1.0 | [REL-020](013-delivery.md) |
| OD-5 | A dedicated Firebase test project for live-API contract tests | None until provided; emulator-only testing meanwhile | [QA-064](012-quality-engineering.md) |
| OD-6 | Order of what comes after 1.0 | As listed in the delivery backlog | [Delivery](013-delivery.md) |
| OD-7 | Product name and icon: confirm "FireCraft" and the icon of the [brand kit](../../brand/README.md) are clear to use | "FireCraft", with the brand kit's icon | [PRD-040](001-product.md) |
| OD-11 | What "analytics" covers. The owner asked for the web build to be hosted "with analytics". Google Analytics inside the app would put third-party code on the origin that holds users' credentials and would end the promise that the app sends nothing about its users anywhere (KC-105, KC-106) | The app carries no analytics. Use of the hosted app can be counted from the host's request logs, with no code in the page. A separate project site, on an origin of its own, may use Google Analytics with consent | [REL-036 to REL-038](013-delivery.md) |
| OD-12 | Whether features that can send data to a destination the user chooses are wanted as drafted. Some of the compared tools offer an AI assistant and let scripts make network requests; both conflict with "nothing leaves the device except to the user's own Google projects" | Built in the form that keeps the user in control: a model endpoint the user configures, local first; every send shown before it leaves; network access from a script only to hosts the user approved for that script | Specs [014](014-scripting-automation.md) and [016](016-assistant.md) |
| OD-13 | Whether FireCraft may renew a user's Application Default Credentials file by itself, without running `gcloud`. Doing so reuses `gcloud`'s own OAuth client, which ADR-0007 rejected. One compared tool reads such files | No: FireCraft runs `gcloud` for user credentials, and imports a service account key that the environment variable names | [CON-025](005-connections.md) |
| OD-14 | Whether the local automation server may announce itself on the local network so that other programs find it. One compared tool offers this | Not offered: FireCraft contacts no host the user did not choose, and shows the server's address in Settings instead | [SCR-132](014-scripting-automation.md) |
| OD-15 | Whether FireCraft may take over the Firebase CLI's stored sign-in so that a user connects with it, as one compared tool does. No command of the CLI prints a short-lived token (KC-170), so this would mean reading the CLI's stored long-lived token and using the CLI's own OAuth client (KC-291) | Not offered: the `gcloud` method serves the same users | [CON-124](005-connections.md) |
| OD-16 | Whether, on Windows, FireCraft's data folder may keep the access list it inherits from the user's profile, or must be given one that names the user alone | It inherits (LOC-007); every saved value is encrypted whoever can read the folder (LOC-010) | [LOC-007](004-local-data.md) |
