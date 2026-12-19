# Competitive analysis

**Read on:** 2026-12-19 · **Method:** clean room

This is a record of what existing Firebase administration tools say they offer, taken only from
their public websites and documentation on the date above. No product was installed, operated,
decompiled or inspected, and no code, asset or wording was copied. It exists to make sure
FireCraft's specifications cover what people already rely on, and to show where FireCraft chooses
differently. Product names are used only to identify the tools. Prices and features change; treat
every cell as "as published on that date".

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

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft 1.0 |
| --- | --- | --- | --- | --- | --- | --- |
| Cloud Firestore | Yes | Yes | Yes | Yes | Yes | **Yes** |
| Authentication users | Yes | Yes | Yes | Yes | Yes | **Yes** |
| Cloud Storage | — | Yes | — | — | Yes | **Yes** |
| Realtime Database | — | — | — | — | Yes | **Yes** |
| Local emulators | Yes | — | Yes | — | Yes | **Yes** |
| Runs in a browser | — | — | — | Inside the console only | — | **Yes, standalone** |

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
| Scripting | JavaScript | — | TypeScript | JavaScript | JavaScript in bulk jobs | Later |
| Point-in-time recovery views | — | — | Yes | Yes | Yes | Later |
| Index management or export | — | — | — | Export | Yes | Later |
| Query explain | — | — | — | Yes | Yes | Later |
| Pipeline queries (Enterprise edition) | — | — | — | Yes | Yes | Later |
| Vector search | — | — | — | — | Yes | Later |
| Live updates | — | — | — | — | Yes | Later (desktop) |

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
| Google sign-in | Yes | Not stated | — | Yes | Yes | Later |
| Service account key | Yes | Not stated | Yes (only method) | — | Yes | M1 |
| Existing `gcloud` credentials | — | Not stated | — | — | Yes | M1 |
| Emulator | Yes | — | Yes | — | Yes | M1 |
| How stored credentials are protected, as documented | Files in the home directory; encryption not mentioned | Not stated | Encrypted, using the OS keychain or data protection | Browser session storage | Encrypted since a recent version | OS keychain-held key encrypts everything ([ADR-0005](../decisions/0005-credential-and-data-protection.md)) |
| Outbound traffic besides Google, as documented | Update and license checks | Not stated | License check | Usage analytics and cloud-saved settings | Not read | None by default; optional release check |

### Interface

| | Firefoo | FirePilot | Firelize | Firexport | Fuego | FireCraft |
| --- | --- | --- | --- | --- | --- | --- |
| Tabs | Yes | — | Yes | — | Yes | M2 |
| Split views or several windows | Split | — | Windows | — | Windows | Splits M2; windows Later |
| Command palette | Yes | Yes | — | — | Yes | M1 |
| Keyboard-first operation | — | Yes | Browser-like shortcuts | — | — | M2 |
| Light and dark themes | Dark | Both | — | Both | Themes | M0 |
| Global search across services | — | — | — | — | Yes | Later |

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
| A bundled AI assistant that reads project data | Not included; a local automation interface is in the backlog | Data would leave the device |
| Maps with online tiles, automatic image previews from URLs | Not included | SEC-031 |
| Settings synchronized through the vendor's cloud | Settings export and import by file | Product principle 1 |
| Scripts run in a bundled JavaScript runtime with full access | Deferred; when built, sandboxed and routed through the command registry | Safety policy must apply to scripts too |
| Batch sizes assumed fixed at 500 writes | Batches sized by bytes against documented limits | [KC-031](knowledge-register.md) |

## Sources

All read on 2026-12-19.

- Firefoo: home page, pricing, and documentation pages on getting started, adding a project,
  security, views, JavaScript queries and the authentication tool.
- FirePilot: home page and privacy page. Its frequently-asked-questions answers did not load, so how
  it connects and stores credentials is recorded as "not stated".
- Firelize: home page, pricing, and documentation pages on adding a project, the interface, security
  and queries.
- Firexport: home page, privacy policy and changelog.
- Fuego: home page, features, pricing, and documentation pages on adding a project and the
  interface. Its privacy policy was not read.
