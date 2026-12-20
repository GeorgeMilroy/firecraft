# Competitive analysis

**Read on:** 2026-12-19 · **Method:** clean room

This is a record of what existing Firebase administration tools say they offer, taken only from
their public websites and documentation on the date above. No product was installed, operated,
decompiled or inspected, and no code, asset or wording was copied. It exists to make sure
FireCraft's specifications cover what people already rely on, and to show where FireCraft chooses
differently. Product names are used only to identify the tools. Prices and features change; treat
every cell as "as published on that date".

This document is the overview. The row-by-row record of every capability, with the FireCraft
requirement that delivers it and the stage it arrives in, is the [parity matrix](parity-matrix.md).
The project owner has decided that FireCraft 1.0 offers everything these five tools offer between
them, so the last column of each table below gives a stage, never "not planned".

## The tools

| Tool | Form | Site |
| --- | --- | --- |
| Firefoo | Desktop app for Windows, macOS and Linux | firefoo.com |
| FirePilot | Desktop app for Windows, macOS and Linux (beta) | firepilot.app |
| Firelize | Desktop app for Windows, macOS and Linux | firelize.com |
| Firexport | Browser extension that adds tools inside the Firebase console | firexport.dev |
| Fuego | Desktop app for Windows, macOS and Linux, with a companion browser extension | fuegoapp.dev |

## Capabilities as published

"Yes" means the capability is advertised. "—" means it was not mentioned on the pages read, which
is not proof that it is absent. "Planned" means the site says so.

### Services

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Cloud Firestore | Yes | Yes | Yes | Yes | Yes | M2, M3 |
| Authentication users | Yes | Yes | Yes | Yes | Yes | M4 |
| Cloud Storage | — | Yes | — | — | Yes | M5 |
| Realtime Database | — | — | — | — | Yes | M6 |
| Local emulators | Yes | — | Yes | — | Yes | M1 |
| Runs in a browser | — | — | — | Inside the console only | — | M0, standalone |

### Firestore

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Table view | Yes | Yes | — | Uses the console's | Yes | M2 |
| Tree view | Yes | — | — | — | Yes | M2 |
| JSON view and editing | Yes | Yes | Yes | Yes | Yes | M2 |
| Visual query builder | Yes | Yes | Yes | Yes | Yes | M2 |
| OR conditions in the builder | — | — | — | — | Yes | M2 |
| Filter loaded results locally, no index needed | — | Yes | — | — | — | M2 |
| Saved queries | Yes | Yes | Yes | Yes | Yes | M2 |
| Aggregations and counts | — | Counts | — | Yes | Counts | M2 |
| Named databases | — | Yes | Yes | Yes | Yes | M2 |
| Import (CSV, JSON) | Yes | — | Yes | Yes | Yes | M3 |
| Export (CSV, JSON) | Yes | Yes | Yes | Yes | Yes | M3 |
| Transfer between projects and emulators | Yes | — | Yes | — | Yes | M3 |
| Bulk field changes | Yes | — | Yes | — | Yes | M3 |
| Rename or move documents and collections | Yes | — | — | Yes | Yes | M3 |
| Local backup | Yes | — | — | — | — | M3 |
| Scripting | JavaScript | — | TypeScript | JavaScript | JavaScript in jobs | M9 |
| Document history and point-in-time reads | — | — | Yes | Yes | Yes | M7 |
| Index management or export | — | — | — | Export | Yes | M7 |
| Query explain | — | — | — | Yes | Yes | M7 |
| Security Rules export | — | — | — | Yes | — | M7 |
| Pipeline queries (Enterprise edition) | — | — | — | Yes | Yes | M8 |
| Vector search | — | — | — | — | Yes | M8 |
| Charts of results | — | — | — | Yes | In dashboards | M8 |
| Schema analysis, type or code generation | Yes | — | — | — | Yes | M8 |
| Live updates | — | — | — | — | Yes | M7 (live on desktop; by polling on the web) |

### Working safely

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Read-only projects | Yes | — | Planned | Scripts only | Yes | M1 |
| Marking a project as production | — | — | — | — | Yes | M1 |
| Activity log with undo | — | Yes | — | — | — | M2 |
| Preview before a bulk job | — | — | Yes | — | — | M3 |
| Session cost or read counter | — | — | — | Yes | Realtime Database | M2 |

### Connecting and storing credentials

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Google sign-in | Yes | — | — | Yes | Yes | M1 on desktop, with an OAuth client the user supplies; M11 on the web; one click only after OD-2 |
| Service account key | Yes | Yes | Yes (only method) | — | Yes | M1 |
| Existing `gcloud` credentials | — | — | — | — | Yes | M1 |
| An existing Firebase CLI sign-in | Yes | — | — | — | — | Decision needed: drafted as not used (OD-15), because the CLI documents no way to get a short-lived token (KC-170). **Add connection** offers `gcloud` instead, M1 (CON-124) |
| Emulator | Yes | — | Yes | — | Yes | M1 |
| How stored credentials are protected, as documented | Files in the home directory; encryption not mentioned | Not stated | Encrypted, using the OS keychain or data protection | Browser session storage | Encrypted since a recent version | OS keychain-held key encrypts everything ([ADR-0005](../decisions/0005-credential-and-data-protection.md)) |
| Outbound traffic besides Google, as documented | Update and license checks | Not stated | License check | Usage analytics and cloud-saved settings | Not read | None by default; optional release check |

### Interface

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Tabs | Yes | — | Yes | — | Yes | M2 |
| Split views or several windows | Split | — | Windows | — | Windows | Splits M2; windows M11 |
| Command palette | Yes | Yes | — | — | Yes | M1 |
| Keyboard-first operation | — | Yes | Browser-like shortcuts | — | — | M2 |
| Light and dark themes | Dark | Both | — | Both | Themes | M0 |
| Global search across services | — | — | — | — | Yes | M11 |
| Dashboards | — | — | — | — | Yes | M11 |
| An automation interface for other programs | — | — | — | — | Yes | M9 |
| An AI assistant | — | — | — | Through the console's | Yes | M12, with a model the user chooses |
| A browser extension | — | — | — | Is one | Yes | M12 |

### Price

| Tool | Model as published |
| --- | --- |
| Firefoo | Subscription per seat after a 14-day trial |
| FirePilot | Free for one project; subscription for more |
| Firelize | Subscription after a 14-day trial |
| Firexport | Free for one project; one-time payment for more |
| Fuego | Limited free tier; subscription or one-time lifetime license |
| **FireCraft** | **Free. No tiers, keys, accounts or limits** |

## What FireCraft takes from the field

Capabilities that recur across tools are table stakes; a few that appear in only one tool are worth
having because they change how safe or pleasant the work is.

| Capability | Why it matters | Where specified |
| --- | --- | --- |
| Table, tree and JSON views of the same data | Different tasks need different shapes | [UX-100 to UX-114](../specs/006-app-shell-design-system.md), spec 007 |
| A query builder that covers every operator, including OR | The console's main limitation | spec 007 |
| Filtering loaded results locally | Answers a quick question without creating an index | spec 007, UX-103, UX-108 |
| Saved queries and history | Most admin work repeats | spec 007 |
| Lossless import and export, plus spreadsheet formats | Round trips must not change types | [JOB-040 to JOB-047](../specs/011-data-jobs.md) |
| Transfer between projects and into the emulator | Seeding realistic test data is a daily need | JOB-080 to JOB-084 |
| Bulk changes with a preview | Speed with a safety net | JOB-090 to JOB-094 |
| An activity log with undo | Turns a mistake from a crisis into a click | JOB-120 to JOB-137 |
| Read-only connections and production marking | Prevents the mistake in the first place | [SEC-050 to SEC-052](../specs/003-security-privacy.md) |
| A running count of billable operations | Admin tools can quietly cost money | PRD-016 |
| Connecting with existing `gcloud` credentials | No new long-lived secret | [CON-020 to CON-024](../specs/005-connections.md) |
| Emulator discovery | Zero-setup local work | CON-030 |
| Tabs, splits and a command palette | Navigation at the speed of thought | UX-020 to UX-028 |

## Where FireCraft chooses differently

| The field | FireCraft | Reason |
| --- | --- | --- |
| Paid, or free with a project limit | Free without limits | Product principle 7 |
| A license server, update pings, or analytics | No outbound traffic except to the user's own projects | Product principle 1 |
| Closed source | Open source, public threat model, reproducible releases | Trust in a tool that holds production keys |
| Desktop apps built on web technology, or a browser extension | One pure-Rust codebase for desktop and a standalone web app | [ADR-0001](../decisions/0001-pure-rust-egui.md) |
| An assistant wired to providers of the vendor's choosing | An assistant that works with a model endpoint the user configures, local first, and shows each send before it leaves | The user decides where data goes (OD-12) |
| Maps with online tiles, automatic image previews from URLs | A map drawn from bundled outline data; previews of values and of files in the user's own buckets only | SEC-031 |
| Settings synchronized through the vendor's cloud | Settings export and import by file, and sync to a bucket or collection in the user's own project | Product principle 1 |
| Scripts run in a bundled JavaScript runtime with full network and file access | Scripts run in an embedded interpreter and act only through the command registry | Safety policy must apply to scripts too |
| Updates that install themselves | The app checks when asked to and offers the new release; it never installs silently | The user stays in control of what runs |
| Batch sizes assumed fixed at 500 writes | Batches sized by bytes against documented limits | [KC-031](knowledge-register.md) |

## Names the tools give their features

Read on 2026-12-20. [PRD-042](../specs/001-product.md) forbids FireCraft to reuse another product's
coined or trademarked feature names, and a review of it needs the names to compare with. They are
listed here as the pages write them, only to identify what to avoid: nothing else of the pages'
wording is recorded, and FireCraft's own names are plain descriptions chosen without them.

| Tool | Names its pages give to features | Names of its plans |
| --- | --- | --- |
| Firefoo | Split View, Tab Split View, Command Palette, Output Options, Simple editor, JS editor, Input Panel, Output Panel, Log View, Saved Queries, Data Transfers, Background Tasks | Solo, Team, Enterprise |
| FirePilot | Activity Log + Undo, Visual Query Builder, Keyboard-First, Storage Browser, Local Filters, Command Palette, Multi-Project Switching, Auth Management, Smart Type Detection, Real-time Count Queries, Auto-Save Queries, Custom Columns, Sub-collection Explorer | Free, Solo Plan, Team Plan |
| Firelize | Quick Edits, Custom Scripts, Script Editor, Multi Database Support, Emulator Support, Edit as JSON, JSON Editor, Read-only Mode | Individual, Team & Enterprise |
| Firexport | Quick queries, Query in plain words, Console usage (earlier Read meter), Document history, Script, Fields in list, Widen table, Change document ID, Change collection ID, Export with originals, Export as is, Keep Firestore types in JSON, Cut values, Load originals | Free, Pro, Personal, Team, Team Pro, Lifetime (earlier Basic and Advanced) |
| Fuego | Live, Smart Conversions, Fuego CLI, Fuego DevTools, Global Search, Customizable Dashboard | Free Plan, Individual, Team, Fuego Lifetime |

No page marks a feature name with a trademark sign. One tool writes "Firebase™" in the name of its
browser extension; that mark is Google's.

How a review uses the list:

- A FireCraft feature name fails PRD-042 when it matches a name above that is particular to one
  tool. On 2026-12-20 none does: no specification, command, interface text or help text contains
  one.
- Several of the names are ordinary descriptions that more than one of the tools, and software in
  general, use, and that no product owns: command palette, split view, saved queries, script editor,
  JSON editor, global search, activity log, local filter, document history, keyboard-first, read-only
  mode, emulator support. FireCraft may use such a description in lowercase where it is the plain
  word for the thing, and gives it no capital letters or styling that would make it a name.
  FireCraft's own text uses each of these twelve somewhere. The same holds for single everyday words
  that a page uses as a label, such as Live and Script.
- FireCraft has no plans or editions, so no plan name can come into use.
- The list is read again when a tool is read again for the parity matrix, and before each release
  that adds named features.

## Sources

All read on 2026-12-19.

- Firefoo: home page, pricing, and documentation pages on getting started, adding a project,
  security, views, JavaScript queries and the authentication tool.
- FirePilot: home page, including its frequently-asked-questions answers, privacy page, its public
  product listing and its public release list. It publishes no documentation or changelog.
- Firelize: home page, pricing, and documentation pages on adding a project, the interface, security
  and queries.
- Firexport: home page, privacy policy and changelog.
- Fuego: home page, features, pricing, and documentation pages on adding a project and the
  interface. Its privacy policy was not read.
- The feature and plan names were read on 2026-12-20 from each home page, and from Firefoo's
  documentation index, Firelize's pricing page, the first part of Firexport's changelog and Fuego's
  features and pricing pages.
