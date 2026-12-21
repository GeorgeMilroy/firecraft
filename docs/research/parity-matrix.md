# Parity matrix

**Compiled:** 2026-12-19 · **Method:** clean room

The project owner decided that FireCraft 1.0 offers everything that five existing Firebase
administration tools offer between them (OD-9 in the [specifications](../specs/README.md)). This
matrix is the record of that promise: every capability the tools publish, the FireCraft requirement
that delivers it, and the stage it arrives in. `cargo xtask parity` checks it
([QA-039](../specs/012-quality-engineering.md)), and 1.0 is not released while a row is unverified
([REL-008](../specs/013-delivery.md)).

It was compiled only from the tools' public websites and documentation, read on the date above. No
product was installed, operated, decompiled or inspected, and no code, asset or wording was copied.
Capabilities are described in FireCraft's own words. Product names identify the tools and nothing
more. A capability that appears only on a marketing page, with no documentation behind it, is
marked "(claimed)". What a tool merely plans is not listed.

## How to read a row

| Column | Meaning |
| --- | --- |
| Capability | What a user of the tool can do |
| Offered by | Which of the five tools publish it |
| Requirement | The FireCraft requirements that deliver it |
| Stage | The stage at which it is complete in FireCraft ([Delivery](../specs/013-delivery.md)) |
| Coverage | **Same**: FireCraft does the same thing; a condition that must be met first is stated. **Differently**: the same outcome by other means, stated. **Decision needed**: FireCraft's principles do not allow the tool's form; the row gives the form drafted instead, and the owner decides (the open decisions in the [specifications index](../specs/README.md)). **Not applicable**: it exists only because the tool is sold or runs a vendor service |

## Summary

| | Rows |
| --- | --- |
| Capabilities listed | 787 |
| Same | 634 |
| Differently | 109 |
| Decision needed | 26 |
| Not applicable | 18 |

| Stage | Rows completed in it |
| --- | --- |
| M0 | 9 |
| M1 | 45 |
| M2 | 157 |
| M3 | 121 |
| M4 | 45 |
| M5 | 26 |
| M6 | 55 |
| M7 | 53 |
| M8 | 40 |
| M9 | 65 |
| M10 | 41 |
| M11 | 62 |
| M12 | 39 |
| M13 | 12 |

## Connecting and credentials

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Sign in with a Google account through the browser, then see every Firebase project that account can reach | Firefoo, Firexport, Fuego | CON-080, CON-129, CON-131, CON-132, SEC-012, SEC-127, CON-024, UX-363 | M1 | Differently: on desktop, with an OAuth client the user creates once in a Google Cloud project of their own and gives to FireCraft, because FireCraft ships no client of its own until the owner decides OD-2 |
| Sign in with a Google account in one click, with no client of the user's own, and in the browser build | Firefoo, Firexport, Fuego | CON-081, CON-082 | M11 | Decision needed: one-click sign-in needs a FireCraft-owned OAuth client verified by Google, against Google's terms on credentials in open source and its rule on the sign-in button (OD-2); on the web a Google-hosted script conflicts with SEC-071, and a session lasts about one hour |
| Several Google accounts signed in at once, with their projects grouped by account | Firefoo, Firexport | PRD-012, CON-132, CON-133, CON-108 | M1 | Differently: each account needs an OAuth client of its own when the client is in Google's Personal mode (KC-377) |
| Ask for access one service at a time, naming the account and requesting the narrowest scope; ask again when a new service needs access or Google revoked a grant | Firexport, Fuego | CON-105, SEC-008, CON-013 | M1 | Differently: the user chooses the services before signing in and can grant one more later; Google adds no scope to a desktop app's grant (KC-174), so granting one more asks again for those already granted |
| Revoke the Google grant when the user signs out | Firexport | CON-106 | M1 | Same |
| Connect at start with the account of an existing Firebase CLI sign-in, and skip it when that sign-in is invalid | Firefoo | CON-124, CON-020, CON-053 | M1 | Decision needed: drafted as not offered (OD-15). The Firebase CLI documents no command that prints a short-lived token (KC-170), so taking over its sign-in would mean reading its stored long-lived token and using its OAuth client (KC-291); **Add connection** says so and offers the gcloud method, which signs in with the same Google account |
| Connect with gcloud Application Default Credentials, with gcloud found automatically or located by hand, storing no token | Fuego | CON-020, CON-021, CON-022, CON-125, SEC-010 | M1 | Same |
| Use Application Default Credentials without running gcloud | Fuego | CON-025, CON-126 | M11 | Decision needed: refreshing a user's credential file reuses gcloud's OAuth client, which ADR-0007 rejects (OD-13); drafted as a service account key named by the environment variable only, with gcloud run for user credentials |
| Act as an impersonated service account | Fuego | CON-083 | M11 | Same |
| Add a project by importing a service account key file, by drag and drop or a file picker | Firefoo, FirePilot, Firelize, Fuego | CON-010 | M1 | Same |
| Show where to create a service account key, with a link to the right console page | Firelize | CON-100 | M1 | Same |
| Re-import or replace the key of an existing project, keeping its settings | Fuego | CON-101 | M1 | Same |
| Pick the project ID from a list or type it by hand, including a Google Cloud project that the account cannot list or that was only just added to Firebase | Firefoo, Fuego | CON-014, CON-024, CON-102 | M1 | Same |
| Renew expired access tokens without asking the user | Fuego | CON-050, CON-051, CON-052 | M1 | Same |
| Show that a credential or account connection has stopped working and offer to reconnect | Firefoo, Firexport | CON-053, CON-028, UX-006 | M1 | Same |
| When an IAM role is missing, name the role and the account, give the steps and a ready-to-run command that grants it | Fuego | CON-002, CON-103 | M1 | Same |
| When databases cannot be listed, say why, offer the (default) database and accept database IDs typed by hand | Fuego | FS-004, CON-104 | M2 | Same |
| Export and view without any extra permission by reusing what the signed-in Firebase console page loaded | Firexport | — | — | Not applicable: FireCraft is a standalone app that always calls Google with its own connection's credential, not an add-on inside the console |
| Refuse Firestore databases in Datastore mode, saying why | Firefoo | FS-003 | M2 | Same |

## Projects and environments

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Work with any number of projects at the same time | Firefoo, FirePilot, Firelize, Fuego | PRD-012, PRD-001 | M1 | Same |
| Switch between projects at once without signing in again, including from the command palette | FirePilot | UX-003, UX-025, CON-050 | M1 | Same |
| Sidebar tree of accounts and their projects, with an add-project button and menu item | Firefoo | UX-003, CON-001, CON-061, CON-108 | M1 | Same |
| Each service, such as Authentication, has its own entry per project | Firefoo | UX-001 | M0 | Same |
| Remove a whole account with all its projects, or remove one project | Firefoo | CON-109, CON-054, SEC-007 | M1 | Same |
| Refresh an account's list of projects | Firefoo | CON-110 | M1 | Same |
| Give each project a display name when adding it and change it later | Firelize, Fuego | CON-060 | M1 | Same |
| Give each project a colour | Firefoo | CON-112 | M1 | Same |
| Give each project a keyboard shortcut, and open projects one to nine by shortcut | Fuego | CON-113 | M11 | Same |
| Mark a whole project read-only | Firefoo, Fuego | SEC-050 | M1 | Same |
| Mark one database read-only | Fuego | SEC-110 | M2 | Same |
| Mark paths inside a database read-only | Fuego | SEC-111 | M6 | Same |
| Tag a project as Production and show a badge wherever a target is picked | Fuego | SEC-051, UX-004, UX-162 | M2 | Differently: every connection carries one of four environment tags, chosen when it is added, rather than an optional Production flag |
| Work with several Firestore databases in a project, found automatically | FirePilot, Firelize, Firexport, Fuego | FS-001, FS-002, CON-040 | M2 | Differently: databases are listed when the user first opens Firestore for a connection, not at start, so adding a connection costs no requests |
| Database picker beside the project, showing each database's mode and location, filtered by typing and opened by shortcut | Firelize, Fuego | CON-114, FS-001 | M2 | Same |
| Refresh a project's databases and collections while the app runs | Firelize, Fuego | CON-111 | M2 | Same |
| Add a project that has no Firestore database; its page says so and offers refresh, open console and create database | Fuego | CON-115 | M2 | Differently: the console page opens after a confirmation that shows its address, or its address is shown to copy (SEC-011, SEC-032); creating a database arrives in M7 |
| Switch the current tab between the remote project and its emulator | Firelize | CON-116, CON-036 | M3 | Same |

## Emulators

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Find running emulators automatically at start | Firefoo, Firelize, Fuego | CON-117, CON-030 | M1 | Same |
| Find emulators again on demand from a menu or shortcut | Firefoo, Fuego | CON-030 | M1 | Same |
| Find emulators through the Emulator UI port, which can be changed in settings | Firelize | CON-118, CON-120 | M1 | Differently: asks the Emulator Hub first and the Emulator UI as a fallback (KC-176); both ports can be changed |
| Find emulators by probing their default ports | Fuego | CON-119 | M1 | Same |
| Add an emulator by hand with a host and port per service | Firefoo, Fuego | CON-031 | M1 | Differently: no real project needs connecting first, which Firefoo requires |
| Read the project ID from the emulator when it is added by host and port | Fuego | CON-120 | M1 | Same |
| Emulators on a remote machine or in a container, and IPv6 addresses | Fuego | CON-035, CON-121 | M1 | Differently: desktop only; the web build reaches loopback only because its security policy is fixed at build time (SEC-070) |
| Reach Firestore and Realtime Database emulators over HTTPS through a proxy | Fuego | CON-122 | M1 | Differently: desktop only; the certificate is checked against the operating system's trust store with no bypass (SEC-021) |
| Firestore, Realtime Database, Authentication and Storage emulators supported | Firelize, Fuego | CON-031, CON-032 | M1 | Same |
| Named Firestore databases on an emulator, added by hand and remembered | Fuego | CON-042, CON-104 | M2 | Same |
| Drop emulators that stop responding and bring them back when they answer again | Fuego | CON-123, CON-034 | M1 | Differently: saved emulator connections stay and are marked stopped; only unsaved discoveries are dropped |
| Copy data from a project into its emulator | Firefoo, Firelize | JOB-083, CON-036 | M3 | Same |

## Safety

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Record every create, update and delete in an activity log | FirePilot | SEC-055, JOB-120, JOB-121 | M2 | Same |
| Undo a logged change with one action, including bringing back a deleted document | FirePilot | JOB-130, JOB-131, JOB-132, JOB-133, JOB-134 | M2 | Same |
| Confirm before deleting a document or a user | Firelize, Fuego | SEC-052, UX-162 | M2 | Same |
| Typed confirmation that marks each letter as it is typed, with focus in the field and a keyboard shortcut to confirm | Fuego | SEC-052, SEC-112 | M2 | Differently: the user types the project ID rather than an action keyword |
| Skip a confirmation by holding a modifier while clicking | Fuego | SEC-113 | M2 | Differently: only on Local and Development connections and off by default; Production confirmations can never be skipped (SEC-052) |
| Review an import, export, transfer or delete job before it starts | Firelize | PRD-022, SEC-053 | M3 | Same |
| Check for changes made by someone else before saving or moving | Firexport, Fuego | SEC-056, SEC-057 | M2 | Same |
| Warn that admin access bypasses Security Rules | Firexport | CON-107 | M1 | Same |
| Record tasks that failed | Firefoo | JOB-120, PRD-014 | M2 | Same |
| Make a feature read-only or unavailable per project for members of a team licence | Fuego | SEC-110, SEC-111 | M6 | Differently: the user locks resources and paths read-only; there are no licences (PRD-001) |

## Credential and local data storage

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Credentials and settings stay on the user's device | Firefoo, FirePilot, Firelize, Fuego | SEC-001, PRD-007 | M1 | Same |
| Service account keys encrypted with the operating system's protection (Keychain, DPAPI) | Firelize, Fuego | SEC-001, SEC-002, LOC-010 | M1 | Same |
| Credentials stored safely on Linux | Firefoo, FirePilot, Firelize, Fuego | SEC-114 | M11 | Same |
| App state and logs in documented per-user folders on each platform | Firefoo | LOC-005, LOC-050 | M11 | Same |
| The gcloud method keeps no token of its own | Fuego | SEC-010, CON-021 | M1 | Same |
| Access tokens kept only for the session | Firexport | SEC-005, CON-027, SEC-076 | M1 | Same |
| Settings backup that holds decrypted service account keys, re-encrypted on import | Fuego | LOC-040, SEC-065 | M1 | Differently: settings files never contain credentials (SEC-065); keys are added again on the new device |
| Uninstalling removes local data | Firexport | LOC-043 | M13 | Differently: the uninstaller offers removal and the user guide says where the store and key are |

## Firestore browsing and views

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Clicking a collection opens it in a tab; a modifier opens a new tab | Firefoo, Fuego | UX-020, UX-305, FS-006 | M2 | Same |
| Table, tree and JSON views of a collection or query result, switched without reading again | Firefoo, FirePilot, Fuego | FS-020 | M2 | Same |
| Form view of one document's fields | FirePilot, Firexport | FS-027 | M2 | Same |
| Panel (column) view in the style of the Firebase console, with a filter and context menu per panel and IDs loaded progressively | Firelize, Fuego | UX-214 | M2 | Same |
| Browse into subcollections from the navigator, the tree and the document details | Firefoo, FirePilot, Firelize, Fuego | FS-005, FS-006, FS-028 | M2 | Same |
| Tab kinds: collection, query result, single document, collection group | Fuego | FS-002, FS-046, UX-020 | M2 | Same |
| Middle-click or modifier-click a collection, reference or preview to open it in a new tab | Fuego | UX-020, FS-089 | M2 | Same |
| Editable breadcrumb with a menu per segment; editing the last segment jumps to another ID | Firelize, Fuego | UX-027, UX-026 | M2 | Same |
| Go to a document by typing or pasting its ID, including IDs not in the loaded pages and IDs with spaces or parentheses | FirePilot, Firexport | FS-200, FS-007 | M2 | Same |
| Enter a document path to load that one document | Firefoo | FS-007, UX-026 | M2 | Same |
| List document paths that exist only as ancestors of subcollections, with limit, offset and cursors | Fuego | FS-008 | M2 | Differently: page by page with page tokens, without offset or cursors, which the listing option cannot be combined with |
| Context menu and actions button: open in new tab, copy path, copy ID, copy document data, delete | Firefoo, Firelize, Fuego | UX-028, FS-092, FS-091 | M2 | Same |
| Copy a document as JSON in one click | Firexport, Fuego | FS-092 | M2 | Same |
| Copy the values of chosen fields from selected documents as CSV, JSON or JSON Lines, optionally unique values only | Fuego | UX-217 | M2 | Same |
| Page through results with load more, next and previous | Firefoo, FirePilot, Fuego | FS-009, FS-044 | M2 | Same: query views page with **Load more** and **Previous** (FS-044); a listing (FS-006, FS-008, the navigator) has **Load more** only |
| Total count of the query shown with the table | Fuego | FS-010, FS-202 | M2 | Differently: counted on demand, or automatically once the user turns it on |
| Document count shown next to each collection in the navigator | Firefoo | FS-202 | M2 | Differently: exact count, opt-in and counted by the cost meter |
| Virtual scrolling of large tables, with a switch to turn it off | Fuego | UX-100 | M2 | Differently: always virtualized, so no switch is needed |
| Move between cells with the arrow keys; edit with Enter or double-click | Firefoo, Firelize, Fuego | UX-105, FS-095 | M2 | Same |
| Copy cell values with Mod+C | Firefoo | UX-105 | M2 | Same |
| Paste values into cells with Mod+V | Firefoo | UX-206 | M2 | Same |
| Column chooser: hide, show, reorder by drag, search when there are many columns | Firefoo, Fuego | UX-101 | M2 | Same |
| Resize columns and pin the ID column | Fuego | UX-101 | M2 | Same |
| Add a custom column to the table | FirePilot | UX-200 | M2 | Same |
| Automatic column widths from content, and a fixed-width option | Firefoo, Fuego | UX-201 | M2 | Same |
| Split a map field into one column per nested key, and unsplit all | Firefoo | UX-106, UX-205 | M2 | Same |
| Optional metadata columns: create, update and read time, and document size; customizable default columns | Firefoo, Fuego | UX-203, FS-203 | M2 | Same |
| Sort by clicking a column header | Firefoo, FirePilot, Fuego | UX-103 | M2 | Same |
| Sort by several columns with a modifier-click | Fuego | UX-202 | M2 | Same |
| Filter from a column header or the context menu | Firefoo | UX-205, FS-053 | M2 | Same |
| Sort, filter and text-search the loaded results locally, with no index needed | FirePilot | FS-053, UX-108 | M2 | Same |
| Numeric document IDs sort in numeric order | Firefoo | UX-202 | M2 | Differently: applies to sorting loaded rows; server order stays Firestore's and the view says so |
| Find in page with next, previous and close | Fuego | UX-108 | M2 | Same |
| Select several documents, including Shift-click ranges | Firefoo, Fuego | UX-104 | M2 | Same |
| Rectangle (marquee) selection, cancelled with Escape | Fuego | UX-207 | M2 | Same |
| Selection is cleared when the query runs again | Firefoo | UX-207 | M2 | Same |
| Opt-in selection of documents from different collections | Fuego | UX-218 | M2 | Same |
| Tree of collections, documents, subcollections, maps and arrays to any depth, with expand all and collapse all | Firefoo, Fuego | UX-110, UX-208, FS-005 | M2 | Same |
| Tree name column sizes to content, can be dragged, keeps its width per path and resets on double-click | Fuego | UX-208 | M2 | Same |
| One-line previews of collapsed documents: none, whole document, chosen fields or a template; set app-wide or per collection and shared by matching subcollection paths | Firexport, Fuego | UX-209, UX-210, FS-203 | M2 | Same |
| Templates for row previews with field placeholders, nested and array paths, system fields, a date format after a pipe and doubled braces for literals | Fuego | UX-210, FS-203 | M2 | Same |
| Inline preview of maps and arrays in table and tree cells | Fuego | UX-204 | M2 | Same |
| Raw JSON view with a read-only banner | Firefoo | FS-020, UX-111, FS-086 | M2 | Same |
| Values colored by type in table and tree | Firefoo, Fuego | FS-023, UX-123 | M2 | Same |
| Exact types: integer versus double, NaN and infinities, microsecond timestamps shown as ISO text, bytes, references, geopoints, vectors | Firefoo, FirePilot, Fuego | FS-023, FS-024, FS-025 | M2 | Same |
| URLs in data are clickable | Firefoo, Fuego | FS-026, SEC-032 | M2 | Differently: open in the system browser after a confirmation that shows the URL |
| Option to show data in a monospace font | Firefoo | UX-212, UX-346 | M2 | Same |
| Display formats for timestamps, numbers (fraction digits), geopoints and dates | Firefoo, Fuego | UX-212 | M2 | Same |
| Display options: grid lines, how IDs are shortened, quotes around strings, label for empty strings | Fuego | UX-212 | M2 | Same |
| Saved views per collection, one pinned as the default | FirePilot | UX-213 | M2 | Same |
| Document details panel to view and edit the whole document, run actions, preview subcollections and open history | Fuego | FS-027, FS-028, FS-258 | M7 | Same |
| Quick preview (peek) of a document that keeps the tab, query and scroll position | Fuego | UX-312 | M2 | Same |
| An edit appears in every view that shows the same document | Fuego | FS-205 | M2 | Same |
| Collection-group results shown in the table with full paths | Firefoo, Fuego | FS-046 | M2 | Same |

## Firestore querying

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Query path field filled from the navigator and editable, reaching subcollections | Firefoo | UX-026, UX-027, FS-002 | M2 | Same |
| Visual builder of filters, sort and limit, run with Mod+Enter | Firefoo, FirePilot, Firelize, Fuego | FS-040, FS-043, UX-140 | M2 | Same |
| Every Firestore operator, including is null and is not null | Firefoo, FirePilot, Fuego | FS-040 | M2 | Same |
| Starts-with and between operators | Firefoo, Fuego | FS-206 | M2 | Same |
| List values for in, not-in and array-contains-any, with their limits checked | Firefoo | FS-041, FS-048 | M2 | Same |
| Timestamp and document-reference values in conditions | Firefoo | FS-041, FS-081 | M2 | Same |
| OR conditions and nested AND and OR groups | Fuego | FS-042 | M2 | Same |
| Several order-by clauses, ascending or descending | Firefoo, Fuego | FS-043 | M2 | Same |
| Inserts the order-by a range or != filter needs, with a hint | Firefoo, Fuego | FS-209 | M2 | Same |
| Warns about query rules before running, so that the query is not rejected | Firefoo, FirePilot | FS-048, FS-051 | M2 | Same |
| Limit with no maximum, 0 for all, default limit in settings | Firefoo | FS-043, FS-009 | M2 | Differently: a query without a limit loads page by page; page size is set in Settings |
| Limit and offset | Fuego | FS-043, FS-044 | M2 | Same |
| Start-at, start-after, end-at and end-before cursors, also set from a document's context menu | Fuego | FS-207 | M2 | Same |
| Choose the fields returned (projection) | Fuego | FS-045 | M2 | Same |
| Collection-group queries | Firefoo, Fuego | FS-046 | M2 | Same |
| Server-side count without fetching documents | FirePilot | FS-010, FS-047 | M2 | Same |
| Count of matching documents updated while the query is built | Fuego | FS-202 | M2 | Differently: opt-in, at most once per second, counted by the meter |
| Field-name completion, including nested fields | Firefoo | FS-054 | M2 | Same |
| Missing-index error with a way to create the index | Firefoo, Firelize, Fuego | FS-051, FS-232 | M7 | Same |
| Save queries and reopen them from the navigator and the command palette | Firefoo, Firelize, Fuego | FS-056 | M2 | Same |
| Saved queries tied to a project and collection; edit, rename, delete, run | Firelize, Fuego | FS-056 | M2 | Same |
| Saved queries scoped to a collection group or a set of databases | Fuego | FS-212 | M2 | Same |
| Saved queries shown as clickable chips on the collection, greyed out with a reason when they cannot run; save the current filter | Firexport | FS-213 | M2 | Same |
| Queries kept automatically (recent queries, starred) | FirePilot, Firexport | FS-055, FS-056 | M2 | Differently: recent queries are kept automatically; an entry is kept beyond its retention by saving it as a query, which stands for starring |
| A filter value left blank and asked for at each run; conditions left empty are ignored | Firefoo, Firexport | FS-057, FS-208 | M2 | Same |
| Edit the query as JSON with validation, inline errors and completion | Fuego | FS-050, UX-112 | M2 | Same |
| Paste a query copied from the Firebase console or a REST client | Fuego | FS-210, FS-304 | M7 | Same: a REST query from M2 (FS-210); a console address from M7, once its form has been recorded (FS-304) |
| Run the same query across several collections and databases | Fuego | FS-211 | M2 | Same |
| Copy and paste queries with shortcuts, save a query to a file, copy its JSON | Fuego | FS-214 | M2 | Same |
| Share a query as a link | Fuego | FS-215 | M9 | Same |
| Shortcuts for querying: run, count, refresh, add a filter | FirePilot | UX-140, UX-025 | M2 | Differently: run and refresh have fixed shortcuts; the rest are in the command palette |
| Simple filter popover with a summary, and an advanced builder for complex queries | Fuego | FS-040, FS-042, FS-043 | M2 | Differently: one builder covers both |
| Aggregation results such as COUNT copied or exported as JSON | Firexport | FS-047, UX-105 | M2 | Same |

## Firestore editing

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Short values edited inline; long strings, arrays and maps in a larger editor | Firefoo, Firelize, Fuego | FS-095, UX-107, UX-113 | M2 | Same |
| Edit a whole document as JSON, validated as the user types | Firefoo, Firelize, Fuego | FS-086, UX-112 | M2 | Same |
| JSON save replaces the whole document | Firelize | FS-086 | M2 | Differently: only changed and removed fields are sent |
| JSON editor: format, line-wrap toggle, open links | Firelize, Fuego | UX-216 | M2 | Same |
| Save the edited document to a local JSON file and load one back | Firelize | FS-221 | M2 | Same |
| Snippets and inline hints for GeoPoint, Timestamp and Reference values in the editor | Fuego | FS-220 | M2 | Same |
| Markers that force integer or double type | Fuego | JOB-040, FS-082 | M2 | Same |
| Edit data in the tree view | Firefoo | UX-211 | M2 | Same |
| Form editor: change, add or delete any field, nested included, and save once | Firexport | FS-084, FS-086, FS-087 | M2 | Same |
| Add a field at the top level, inside a map or at the end of an array | Firelize | FS-084 | M2 | Same |
| Rename a field in a document in one write | Firelize | FS-084 | M2 | Same |
| Empty strings can be saved | Firefoo | FS-081 | M2 | Same |
| Create a document with a generated or custom ID, empty or with fields, also in an empty collection | FirePilot, Firelize, Fuego | FS-080, UX-140 | M2 | Same |
| Add a collection or subcollection by creating its first document | Firefoo, Firelize | FS-219 | M2 | Same |
| Duplicate a document, optionally with its subcollections | Firefoo, Fuego | FS-090 | M3 | Same |
| Save only if the document has not changed since it was read; conflicting edits detected | Firexport, Fuego | FS-088 | M2 | Same |
| Delete several selected documents with one confirmation | Firefoo, Fuego | FS-216 | M2 | Same |
| Delete a document without its subcollections | Firefoo, Firelize | FS-091 | M2 | Same |
| Rename a document ID with its subcollections; never overwrite; abort if the source changed; counts shown first; references not updated | Firefoo, Firexport, Fuego | FS-217, FS-121 | M3 | Same |
| Rename or delete a field in every loaded document from the column header | Firefoo | FS-218, UX-205 | M2 | Same |
| Add a field with a constant value to the selected documents or query result | Firefoo | FS-218 | M2 | Same |
| Special characters in paths and field names handled correctly | Firefoo | FS-084, FS-087 | M2 | Same |
| Create, update and delete documents | FirePilot | FS-080, FS-087, FS-091 | M2 | Same |
| Edit without connecting an account, through the browser console's own forms | Firexport | — | — | Not applicable: a browser-extension workaround; FireCraft calls the API with the connection's credential |
| Value editors with JSON Schema validation shown in a footer | Fuego | FS-293 | M8 | Same |

## Firestore databases

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Several Firestore databases per project, found automatically, with a picker; every action runs on the chosen one | FirePilot, Firelize, Firexport, Fuego | FS-001, FS-002 | M2 | Same |
| Database picker shows mode and location, filters as the user types, has a shortcut | Fuego | FS-001, FS-201 | M2 | Same |
| Refresh rescans for databases created meanwhile | Firelize, Fuego | FS-201 | M2 | Same |
| When databases cannot be listed, the reason is shown, (default) is offered and IDs can be typed | Fuego | FS-004 | M2 | Same |
| Standard, named and Enterprise databases in Native mode | Firexport | FS-001, FS-003, FS-093 | M2 | Same |
| Enterprise databases with MongoDB compatibility | Firexport | FS-269 | M8 | Differently: MongoDB access on desktop only, after KC-126 and the security review of its endpoint (SEC-020); the web build cannot open that connection |
| Create a database: ID, location, edition, MongoDB compatibility | Fuego | FS-265 | M7 | Same |
| Enable the Firestore API when it is off | Fuego | FS-268 | M7 | Same: once the Service Usage host has passed its security review (SEC-020); until then the console page is opened |
| Project with no Firestore database shows Create, Refresh and Open console | Fuego | FS-267 | M7 | Same |
| Clone a database as of a past minute into a new database, in the background | Fuego | FS-266 | M7 | Same |

## Firestore indexes

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| List indexes with collection, fields, scope, ID and state; filter by collection, field, state, scope and TTL | Fuego | FS-230 | M7 | Same |
| Create composite indexes: ascending, descending, array, vector with dimension; collection or collection-group scope | Fuego | FS-231 | M7 | Same |
| Create an index pre-filled from a pasted Firebase console link or gcloud command | Fuego | FS-232 | M7 | Same |
| Create the index a failed query needs from inside the app | Fuego | FS-232 | M7 | Same |
| Create text search indexes | Fuego | FS-238 | M7 | Same |
| Edit an index (by recreating it) and delete indexes | Fuego | FS-233 | M7 | Same |
| Compare the indexes of two databases, across projects too, and copy missing ones | Fuego | FS-236 | M7 | Same |
| Single-field exemptions per scope, with reset | Fuego | FS-234 | M7 | Same |
| TTL policies per timestamp field, with state | Fuego | FS-235 | M7 | Same |
| Export firestore.indexes.json in Firebase CLI format, with field overrides and TTL, named per database | Firexport, Fuego | FS-237 | M7 | Same |
| Enterprise-edition index properties, with a warning about unique indexes on export | Firexport, Fuego | FS-238, FS-237 | M7 | Same |
| Index review of a query, with the submitted query editable | Fuego | FS-239 | M7 | Same |
| Index review advice verified with query explain: confirmed, rejected, check failed | Fuego | FS-239 | M7 | Same |
| Index review of the index list: duplicates, equality permutations, possible merges, prefix overlap | Fuego, Fuego (claimed) | FS-240 | M7 | Same |
| Findings typed create, delete, exemption or observation and tiered; reviewed state stored locally | Fuego | FS-241 | M7 | Same |
| Finding actions: create, delete duplicate, open exemption, copy as JSON, indexes-file entry, gcloud command or resource name | Fuego | FS-241 | M7 | Same |
| Review report export: HTML, print or PDF, Markdown, firestore.indexes.json, gcloud script, clipboard | Fuego | FS-242 | M7 | Same |
| Generator for firestore.indexes.json (web tool on the vendor site) | Fuego | FS-231, FS-237 | M7 | Differently: in-app index creation and export rather than a website tool |

## Firestore explain and insights

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Query explain showing the indexes used | Firexport, Fuego | FS-245 | M7 | Same |
| Query analyze: execution time, index entries and documents scanned, billed reads, documents returned | Firexport, Fuego | FS-245 | M7 | Same |
| Warning that analysis can be slow or costly | Fuego | FS-245 | M7 | Same |
| Explain shown as a summary card, raw output or both, choice remembered | Firexport | FS-246 | M7 | Same |
| Enterprise explain: read units, latency, data read, execution tree | Firexport | FS-246 | M7 | Same |
| Pipeline explain: plan tree, indexes used, full-scan warnings | Fuego | FS-285 | M8 | Same |
| Export the top 100 queries from query insights as CSV or JSON | Firexport | FS-247 | M7 | Same: once KC-119 names the data source and its host has passed its security review (SEC-020) |

## Firestore history and point-in-time

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| List the past versions of a document | Firexport, Fuego | FS-258 | M7 | Same |
| Compare a past version with the current one side by side | Firelize, Firexport, Fuego | FS-259 | M7 | Same |
| Restore a whole past version | Firelize, Firexport, Fuego | FS-260 | M7 | Same |
| Restore only chosen fields in one write | Firexport, Fuego | FS-260 | M7 | Same |
| Recover a deleted document by opening its path | Firelize, Firexport, Fuego | FS-200, FS-259, FS-260 | M7 | Same |
| Go to a chosen minute within the retention window | Firelize, Firexport, Fuego | FS-256 | M7 | Same |
| Time picker with calendar, draggable window bar and shortcuts for 1 hour, 1 day and 3 days ago | Fuego | FS-256 | M7 | Same |
| Retention window shown (7 days or 1 hour), with a way to turn on 7 days | Firelize, Firexport | FS-255 | M7 | Same |
| Queries at a past time, with a diff against current data and restore of a selection | Fuego | FS-257, FS-259, FS-260 | M7 | Same |
| Bulk restore of a selection or of everything matching a query, with typed confirmation, deleted documents and named subcollections | Fuego | FS-261 | M7 | Same |
| History on the emulator, starting when the emulator started | Fuego | FS-262 | M7 | Same |
| Pipelines run at a past time | Fuego | FS-284 | M8 | Same |

## Firestore live updates

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Live toggle per table view and per expanded tree node; reloading stops the listeners | Fuego | FS-250, FS-252 | M7 | Differently: the web build polls instead of listening (KC-032) |
| Live query results | Fuego | FS-250, FS-251 | M7 | Differently: the web build polls instead of listening (KC-032) |
| Expanded subcollections update live and stay expanded | Fuego | FS-250 | M7 | Same |

## Firestore pipelines and vector search

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Pipeline builder for Enterprise databases, with JSON, classic and pipeline modes and conversion from classic | Firexport, Fuego | FS-275 | M8 | Same |
| Input stages: collection, collection group, database, documents, literal values | Fuego | FS-276 | M8 | Same |
| Stages that filter and reshape: where, select, add fields, remove fields, replace with | Firexport, Fuego | FS-277 | M8 | Same |
| Stages that order and page: sort, limit, offset | Firexport, Fuego | FS-278 | M8 | Same |
| Aggregate (summarize) with accumulators, and distinct | Firexport, Fuego | FS-279 | M8 | Same |
| Unnest, union, sample, variable binding and raw stages | Firexport, Fuego | FS-280 | M8 | Same |
| Search stage: text or geospatial with a score field; nearest-vector stage | Fuego | FS-281, FS-286 | M8 | Same |
| Expression operators and transforms in conditions | Fuego | FS-282 | M8 | Same |
| Condition groups AND, OR, NOR, XOR, each negatable, and an expression-tree mode | Fuego | FS-282 | M8 | Same |
| Stage cards: collapse, reorder, remove, per-stage JSON; live preview and count | Fuego | FS-283 | M8 | Differently: preview and count run on request, not on every change |
| Pipeline code shown and inserted into the query editor | Firexport | FS-275, FS-295 | M8 | Differently: FireCraft edits the pipeline as JSON and generates code to copy |
| Pipelines saved and shared; create and update times as fields; no live mode | Fuego | FS-284 | M8 | Same |
| Pipeline and MongoDB queries built in the same form | Firexport | FS-269 | M8 | Differently: MongoDB access on desktop only, after KC-126 and the security review of its endpoint (SEC-020); the web build cannot open that connection |
| Nearest-vector search: vector field, pasted query vector, cosine, Euclidean or dot product, distance field, threshold, limit up to 1,000, with filters | Fuego | FS-286, FS-195 | M8 | Same |
| Vector values shown and edited, float32 and float64 | Fuego | FS-025, FS-196 | M8 | Same |

## Firestore analysis

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Charts of query, pipeline or script results: bar, line, area, donut, scatter, number, histogram | Firexport | FS-290, DSH-060 | M8 | Same |
| Save a chart as PNG or SVG; copy it as an image or as data | Firexport | DSH-063 | M8 | Same |
| Charts update live | Firexport | FS-290, FS-250 | M8 | Same |
| Schema analysis of a collection's structure | Firefoo, Firexport | FS-291 | M8 | Same |
| Sampling scan with a read cap and a subcollection depth, keeping names and types only | Firexport | FS-291 | M8 | Same |
| Type definitions for TypeScript, Dart, Kotlin, Java, Swift and Objective-C | Firefoo | FS-294 | M8 | Same |
| Generate a JSON Schema from documents | Firefoo, Fuego | FS-292 | M8 | Same |
| Validate documents against a JSON Schema | Fuego | FS-293 | M8 | Same |
| Code for the current query in Admin and client SDK languages | Fuego | FS-295 | M8 | Same |
| Code for a pipeline in Admin and client SDK languages | Fuego | FS-295 | M8 | Same |
| Map of the query's GeoPoints; clicking a point shows its document | Firefoo | FS-296, UX-220 | M8 | Differently: an outline map drawn from bundled public-domain data; no map tiles are fetched |
| Map of documents with separate latitude and longitude fields | Firefoo | FS-296, UX-220 | M8 | Differently: an outline map drawn from bundled public-domain data; no map tiles are fetched |
| Compare two documents side by side, such as an emulator copy and the cloud original | Fuego | FS-297 | M8 | Same |
| Preview an image stored in Firestore | Firefoo | FS-298, FS-299 | M8 | Differently: bytes values and files in the connection's own buckets only; any other URL opens in the system browser after confirmation |
| Image previews and geopoints shown inside records and the table | Fuego | FS-298, FS-299, FS-024 | M8 | Differently: bytes values and files in the connection's own buckets only; any other URL opens in the system browser after confirmation |
| Preview the document a reference points to; modifier-click follows it | Fuego | FS-204, FS-089 | M2 | Same |

## Firestore Security Rules

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Export Security Rules as firestore.rules, byte for byte | Firexport | FS-272 | M7 | Same |
| View the released, an older or an unreleased ruleset | Firexport | FS-270, FS-271 | M7 | Same |
| Rules checker (web tool on the vendor site) | Fuego | FS-273 | M7 | Differently: an in-app syntax check, SHOULD until KC-127 is confirmed |

## Firestore export

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Export a whole collection, a subcollection, the current query result or a selection | Firefoo, FirePilot, Firelize, Firexport, Fuego | JOB-060, JOB-064 | M3 | Same |
| Export with nested subcollections included, to a chosen depth | Firefoo, Firelize | JOB-062, FS-125 | M3 | Same |
| Export a collection-group query result, each record with its full path | Firexport, Fuego | FS-125 | M3 | Same |
| Export several source paths in one job, each narrowed by its own query | Firelize | JOB-236 | M3 | Same |
| JSON export as an array of records | Firexport, Fuego | JOB-204 | M3 | Same |
| JSON export as a map keyed by document ID or by document path | Firefoo, Firexport, Fuego | JOB-204 | M3 | Same |
| Nested JSON export with each document's subcollections inside it | Firefoo | JOB-205 | M3 | Same |
| JSON Lines export, one document per line with its path, streamed | Firefoo, Firexport, Fuego | JOB-204, JOB-063 | M3 | Same |
| YAML export | Firexport, Fuego | JOB-203 | M3 | Same |
| Lossless export with type markers for timestamps, geopoints, references, bytes, special doubles and 64-bit integers | Firefoo, Fuego | JOB-040, JOB-041, JOB-216 | M3 | Differently: FireCraft's own Typed JSON markers; other tools' markers written only on request (JOB-216) |
| JSON export keeping REST API typed values with create and update times | Firexport | JOB-213, JOB-216 | M3 | Same |
| CSV export with a chosen delimiter and a UTF-8 byte-order mark | Firexport, Fuego | JOB-045, JOB-207 | M3 | Same |
| CSV export with maps and arrays flattened to dotted and numbered columns, or written as JSON text | Firefoo, Firexport, Fuego | JOB-045, JOB-207 | M3 | Same |
| CSV export with ID and path columns and create, update and read time columns | Firefoo, Firexport, Fuego | JOB-045, JOB-207 | M3 | Same |
| Choose the exported fields and their order (all, selected, alphabetical) | Fuego | JOB-062, JOB-207 | M3 | Same |
| Export what the table shows: its visible columns in its order, hidden columns left out | Firefoo, Firexport | JOB-064 | M3 | Same |
| Per-type output formats: timestamps (ISO UTC, spreadsheet local time, Unix milliseconds), references (full name or short path), geopoints (two columns or object), numbers | Firefoo, Firexport, Fuego | JOB-045, JOB-206 | M3 | Same |
| Spreadsheet-ready CSV in one step | Firexport | JOB-208 | M3 | Same |
| JSON export options: ID under a chosen field name, path, metadata, chosen fields | Fuego | JOB-204, JOB-206, JOB-062 | M3 | Same |
| Cap the number of documents exported per collection | Firefoo | JOB-218 | M3 | Same |
| Exported rows ordered by document ID | Firefoo | JOB-217 | M3 | Same |
| Exact values in exports: integers above 2^53, maps and arrays in full, every field however many there are | Firexport | JOB-040, JOB-206 | M3 | Same |
| IDs and field names exported exactly; documents with no fields, geopoints at 0,0 and empty results kept | Firexport | JOB-209 | M3 | Same |
| Large exports streamed to a file the user picks, with no memory limit | Firefoo, Firexport | JOB-063 | M3 | Same |
| Export progress with rows counted and Cancel, leaving no misleading file | Firexport | JOB-002, JOB-003, JOB-219 | M3 | Same |
| Export refuses to write a silently incomplete file | Firexport | JOB-061, JOB-219, PRD-014 | M3 | Differently: a consistent snapshot at one read time, instead of checking for pages a console skipped |
| Badge for exported cells that differ from stored values; "export with originals" for values a console truncated | Firexport | — | — | Not applicable: FireCraft reads complete values from the API, never from a console page |
| Export blocked while the browser translates the page | Firexport | — | — | Not applicable: FireCraft does not read data from a translated web page |
| Export the result of a count aggregation | Firexport | JOB-221 | M3 | Same |
| Export remembers its options and the last folder | Fuego | JOB-202 | M3 | Same |
| Suggested export file name | Firexport | JOB-220 | M3 | Same |
| Export results of a MongoDB-compatible database as Extended JSON | Firexport | JOB-214 | M8 | Same |
| Start an export by drag and drop from the navigator | Firelize | JOB-243 | M3 | Same |
| Per-document transform script applied during export | Fuego | SCR-070, SCR-072 | M9 | Same |

## Firestore import

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Import JSON as a root array, an object keyed by ID or path, or JSON Lines | Firefoo, Firexport, Fuego | JOB-070, JOB-222 | M3 | Same |
| Import YAML as a map, a sequence or a multi-document stream | Fuego | JOB-203, JOB-222 | M3 | Same |
| Import CSV with a header row | Firefoo, Firexport, Fuego | JOB-070, JOB-227 | M3 | Same |
| Import from pasted text | Firexport | JOB-070, JOB-235 | M3 | Same |
| Import files of any size, streamed and written in small batches, including very long lines | Firefoo, Firexport, Fuego | JOB-046, JOB-223, JOB-031 | M3 | Differently: no fixed file cap (one tool caps at 100 MB); per-record limit tied to the destination's document size |
| Import files that use `__time__`, `__lat__`/`__lon__`, `__ref__`, `__bytes__`, `__double__`, `__collections__` and `__path__` markers | Firefoo | JOB-210, JOB-211 | M3 | Same |
| Import files that use `__lat__`/`__lng__`, `__int64__` markers and typed CSV header suffixes | Fuego | JOB-210, JOB-212 | M3 | Same |
| Import files that hold REST API typed values | Firexport | JOB-210, JOB-213 | M3 | Same |
| Files exported by the tool re-import unchanged | Firefoo, Firexport, Fuego | JOB-040, JOB-076, JOB-101 | M3 | Same |
| Document IDs generated (20 characters), from a field (nested by dotted path), from object keys, or from a path (optionally its last segment) | Firefoo, Firexport, Fuego | JOB-072, JOB-224 | M3 | Same |
| Import at the database root using a path column | Firefoo, Fuego | JOB-224, JOB-076 | M3 | Same |
| Conflict modes: create only, replace, merge (shallow or deep), update existing only | Firefoo, Firexport, Fuego | JOB-073, JOB-226 | M3 | Differently: no default mode; the user must choose (SEC-058) |
| Target a new or existing collection or subcollection; choose project and database, with the account and target shown first | Firefoo, Firexport, Fuego | JOB-076, JOB-082, JOB-006 | M3 | Same |
| Skip columns, rename each target field, keep or exclude attributes | Firefoo, Fuego | JOB-229 | M3 | Same |
| Dotted column names create nested maps, numbered ones arrays; backticks keep dots in names | Firefoo, Fuego | JOB-228 | M3 | Same |
| Convert all field names to another naming style at once | Firefoo | JOB-229 | M3 | Same |
| Type suggested per column from a sample; several types allowed per column | Firefoo, Firexport, Fuego | JOB-071, JOB-230 | M3 | Differently: suggestions are shown and confirmed, never applied silently |
| Keep chosen columns as text without conversion | Fuego | JOB-230 | M3 | Same |
| Text conversion for boolean words, 64-bit integers, doubles with NaN and infinities, many timestamp formats, null, arrays, maps, references, geopoints and bytes | Firefoo, Firexport, Fuego | JOB-231 | M3 | Same |
| Fallback for values that do not convert, and a choice for empty cells | Firefoo, Fuego | JOB-232 | M3 | Same |
| Delete-field and server-timestamp placeholders, renameable, off by default | Fuego | JOB-233 | M3 | Same |
| CSV delimiter: comma, semicolon, tab or pipe | Fuego | JOB-227 | M3 | Same |
| CSV in Latin-1 and other encodings | Firefoo | JOB-227 | M3 | Same |
| Preview of the first documents with their types before import | Firefoo, Firexport, Fuego | JOB-234, JOB-007 | M3 | Same |
| Invalid and duplicate records listed and skipped before any write | Firexport | JOB-074, JOB-225 | M3 | Same |
| Failed records downloadable as a report; interrupted import resumable | Firexport | JOB-005, JOB-075 | M3 | Same |
| Import at a high write rate with retries of temporary failures | Firexport | JOB-032, JOB-033, ARC-052 | M3 | Differently: adaptive rate with a user cap, not a fixed rate |
| Import remembers its options | Fuego | JOB-202 | M3 | Same |
| Open an import by dropping a file onto the app | Firelize | JOB-243 | M3 | Same |
| Import options for a job set up from the navigator (options undocumented) | Firelize | JOB-070 to JOB-076 | M3 | Same |
| Import without an account through the console's own forms, up to 100 documents | Firexport | — | — | Not applicable: works by driving a console page; FireCraft always uses the API |
| Per-record transform script applied during import | Fuego | SCR-070, SCR-072 | M9 | Same |

## Firestore transfer, copy and move

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Transfer collections, documents or subcollections between projects, databases and emulators | Firefoo, Firelize, Fuego | JOB-080, FS-120 | M3 | Same |
| Several source paths in one transfer, each narrowed by its own query | Firelize | JOB-236 | M3 | Same |
| Clean the target collections before transferring | Firefoo | JOB-237 | M3 | Same |
| Include subcollections in a transfer, at all depths | Firefoo, Fuego | JOB-081, FS-120, FS-122 | M3 | Same |
| Limit documents per collection in a transfer | Firefoo | JOB-218 | M3 | Same |
| Custom target paths, a prefix rule and several source-to-target pairs | Firefoo, Fuego | JOB-238 | M3 | Same |
| Rewrite document references to point at the target | Firefoo | JOB-042, JOB-239 | M3 | Same |
| Transfer streamed without storing data locally | Firefoo | JOB-081 | M3 | Same |
| Documents with the same ID at the target are overwritten | Firefoo | JOB-073, JOB-081 | M3 | Differently: the conflict rule is chosen for each transfer; none is a default |
| Save a transfer, list saved transfers, reopen, edit and run again | Firefoo | SCR-080, SCR-081, SCR-082, JOB-201 | M9 | Same |
| Duplicate a collection within the same project | Firefoo | FS-120 | M3 | Same |
| Copy filtered or selected documents to any project or database; a read-only target is refused | Fuego | JOB-080, SEC-050 | M3 | Same |
| Mirror production collections into the emulator, or seed the emulator from an export | Firelize, Firexport, Fuego | JOB-083, JOB-101 | M3 | Same |
| Drag a collection or document onto another tab, project or emulator to copy it | Firelize | JOB-243 | M3 | Same |
| Move a collection to another project or database, at the root or under a document, with a new name and all subcollections | Fuego | FS-121, JOB-084, JOB-238 | M3 | Same |
| Move deletes sources only after a confirmed copy, all at the end or one by one; sources changed meanwhile are kept | Fuego | JOB-084, JOB-240 | M3 | Same |
| Rename a collection by copying then deleting progressively, resumable after an interruption | Firefoo, Firexport, Fuego | FS-121, JOB-004, JOB-240 | M3 | Same |
| Typed confirmation of the collection name before a collection rename | Fuego | JOB-241, SEC-052 | M3 | Same |
| Rename a document ID with its subcollections at every depth | Firefoo, Firexport, Fuego | FS-121, FS-080 | M3 | Same |
| Small renames done in one atomic write, with read and write counts shown first | Firexport | JOB-242, JOB-006 | M3 | Same |
| Rename never overwrites; explicit merge needed when the target has documents; aborts if the source changed | Firexport, Fuego | JOB-241, JOB-240 | M3 | Same |
| Rename states that references are not updated and copies get new create times | Firexport, Fuego | FS-121 | M3 | Same |

## Firestore bulk change and delete

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Add a field with a constant value to a collection, a query result or a selection | Firefoo, Fuego | JOB-090, JOB-245 | M3 | Same |
| Rename or delete a field in every document | Firefoo, Fuego | FS-123, JOB-090 | M3 | Differently: applies to a collection or query on the server, not only to loaded documents |
| Two-step bulk update: choose documents by query, then describe the change | Fuego | JOB-090, JOB-091 | M3 | Same |
| Set a field only where absent, only where present, or everywhere | Fuego | JOB-244 | M3 | Same |
| Value from a static value, another field, or another field converted | Fuego | JOB-245 | M3 | Same |
| Dynamic values: increment, array add and remove, minimum and maximum, server time | Fuego | JOB-246, JOB-092 | M3 | Same |
| Generated values: create or update time, UUID, KSUID, Firestore-style ID, random number | Fuego | JOB-247 | M3 | Same |
| Convert to integer, double, string, boolean, timestamp, geopoint, geohash or reference | Fuego | JOB-248, JOB-090 | M3 | Same |
| Case conversions (lower, upper, capitalize, camel, kebab, Pascal, snake, screaming snake, swap) | Fuego | JOB-248 | M3 | Same |
| Choose null, skip, fail or delete when a conversion fails | Fuego | JOB-249 | M3 | Same |
| Custom script to compute a value or convert one | Fuego | JOB-245, SCR-070 | M9 | Same |
| Value from an AI embedding of another field | Fuego | JOB-250 | M12 | Differently: computed by the model endpoint the user configures, under the assistant's egress rules |
| Several changes applied in one job | Fuego | JOB-252 | M3 | Same |
| Delete several selected documents at once | Firefoo, Fuego | JOB-251 | M3 | Same |
| Delete documents by query, optionally with their subcollections | Firelize, Fuego | JOB-251, JOB-093 | M3 | Same |
| Delete a collection or subcollection behind an irreversibility warning | Firelize, Fuego | FS-124, SEC-052, FS-161 | M3 | Same |
| Delete a document without its subcollections; recursion can be switched off | Firefoo, Firelize | JOB-093, FS-091 | M3 | Same |
| Recursive delete as a job with several paths and an optional query | Firelize | JOB-236, FS-124 | M3 | Same |
| Configurable batch sizes, rollback and "millions of documents" | Fuego (claimed) | JOB-031, JOB-032, JOB-135, JOB-001 | M3 | Differently: batches sized automatically by encoded bytes; rollback is undo within the capture limit |

## Backups

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Back up the whole database or chosen collections as one compressed archive | Firefoo | JOB-100, JOB-101, FS-127 | M3 | Same |
| Exports offered for backups and moving data between environments | FirePilot | JOB-100, JOB-103, JOB-080 | M3 | Same |
| Automatic backup before a bulk operation | Fuego (claimed) | JOB-094, JOB-253 | M3 | Same |

## Jobs and background activity

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Background task list with progress, details and Cancel; closing it leaves tasks running | Firefoo | JOB-001, JOB-002, JOB-003, JOB-008 | M3 | Same |
| Pause, resume and stop background jobs | Fuego | JOB-003, JOB-008 | M3 | Same |
| Interrupted jobs resume after a crash or quit | Fuego | JOB-004, JOB-200 | M3 | Same |
| In-progress and history panels with counters and run time | Fuego | JOB-002, JOB-008 | M3 | Differently: history kept for 30 days rather than capped at 100 entries |
| Log of failed tasks | Firefoo | JOB-005 | M3 | Same |
| Review and change a job's details before it starts | Firelize | JOB-006 | M3 | Same |
| Preview before export, import and bulk operations | Firefoo, Firexport, Fuego | PRD-022, JOB-007, JOB-091, JOB-234 | M3 | Same |
| Notice when a job completes | Firexport | JOB-010 | M3 | Same |
| Run a job again, or continue after a given point | Fuego | JOB-201, JOB-004 | M3 | Same |
| Saved export and update configurations, scoped to a collection, database or project, run from the palette and shared as a file | Fuego | SCR-080, SCR-081, SCR-083, SCR-084 | M9 | Same |
| Job dialogs remember their settings | Fuego | JOB-202 | M3 | Same |

## Authentication users

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| List users in a table loaded page by page, ordered by user ID | Firefoo, FirePilot, Firelize, Fuego | AU-002, AU-003 | M4 | Same |
| Default columns: user ID, email, phone, display name, providers, created, last sign-in, email verified, disabled, custom claims | Firefoo, Firexport, Fuego | AU-001 | M4 | Same |
| Extra columns: photo URL, password set, password updated, last active, sessions valid since | Firefoo, Firexport, Fuego | AU-001, AU-200 | M4 | Same |
| Column picker with reorder, hide, widen and restore defaults; user ID always first; one layout shared across projects | Firexport, Fuego | AU-001, AU-201 | M4 | Same |
| Sort users by sign-up and sign-in times and other columns | Firefoo | AU-004 | M4 | Same |
| Sign-up and sign-in times shown to the minute | Firefoo | AU-035 | M4 | Same |
| Show the number of users | Fuego | AU-202 | M4 | Differently: shown only as a server count if KC-150 confirms one; never estimated |
| Exact search by user ID, email or E.164 phone, with automatic detection of the kind, run with Enter and cleared with a button or an empty field | Firelize, Fuego | AU-020, AU-021, AU-022, AU-206 | M4 | Same |
| Search by provider plus the user's ID at that provider | Fuego | AU-023 | M4 | Same |
| Several search conditions combined with OR | Fuego | AU-025, AU-205 | M4 | Same |
| Search by display name or by claim value | Fuego (claimed) | AU-024 | M4 | Differently: local filter over loaded users; the API cannot search by part of a value (KC-052) |
| Filter users by provider, verified, disabled and date ranges | Fuego (claimed) | AU-203 | M4 | Differently: local filter over loaded users, labeled |
| Saved filter presets | Fuego (claimed) | AU-204 | M4 | Same |
| User details: identity fields, providers with each provider's fields, created, last sign-in, password updated and token times, custom claims, second factors | Firefoo, Firelize, Firexport, Fuego | AU-030, AU-031, AU-032, AU-033, AU-034 | M4 | Same |
| Copy a user as JSON, or copy the user ID, email or a field value | Firexport, Fuego | AU-207 | M4 | Same |
| Create a user with an optional custom user ID, email, phone, name, photo URL, password, verified and disabled flags | Firefoo, Firelize, Firexport, Fuego | AU-040 | M4 | Same |
| Create a user with custom claims and linked providers in one step | Firexport | AU-209 | M4 | Same |
| Password generator for new users and password changes | Firelize, Fuego | AU-208 | M4 | Same |
| Edit email, phone (E.164), display name, photo URL, disabled and email-verified flags, saving only changed fields and sending no email | Firefoo, FirePilot, Firelize, Firexport, Fuego | AU-041, AU-049 | M4 | Same |
| Set a new password; show only whether a password is set | Firefoo, Firexport | AU-042, AU-200 | M4 | Same |
| Edit custom claims as JSON with a byte counter, writing only changed claims | Firefoo, FirePilot, Firexport, Fuego | AU-033, AU-045, AU-049 | M4 | Same |
| Claims editor with typed rows and nesting; reserved claim names flagged | Firexport | AU-211 | M4 | Same |
| Manage linked providers: link and unlink | Firexport, Fuego | AU-044, AU-210 | M4 | Same |
| Refuse an edit when the email, phone or provider is taken or the user changed meanwhile | Firexport | AU-050, AU-212 | M4 | Same |
| Disable and enable a user | Firefoo, FirePilot, Firexport, Fuego | AU-041, AU-060 | M4 | Same |
| Mark an email as verified or unverified | Firefoo, FirePilot, Fuego | AU-041 | M4 | Same |
| Delete a user after a confirmation | Firelize, Firexport, Fuego | AU-047, AU-048 | M4 | Same |
| Disable or delete many users at once | Firefoo | AU-060, AU-061, AU-063, AU-064 | M4 | Same |
| Change custom claims of many users at once | Fuego (claimed) | AU-060, AU-062 | M4 | Same |
| Revoke refresh tokens for selected users or for all users | Fuego | AU-005, AU-046, AU-060 | M4 | Same |
| Selection cleared when the list is loaded again | Firefoo | AU-007 | M4 | Same |
| Keyboard shortcuts for Authentication (search, delete, copy) | Fuego | UX-140, UX-141 | M4 | Differently: FireCraft's own bindings |
| Edit users from a script through the Admin SDK | Firefoo | SCR-024 | M9 | Same |

## Authentication import, export and transfer

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Export users to CSV and JSON | Firefoo, Firexport, Fuego | AU-071, AU-072, AU-213 | M4 | Same |
| Export users to JSON Lines and YAML | Fuego | AU-071, AU-213 | M4 | Same |
| Export all users, the selection or search results | Firexport | AU-005, AU-071 | M4 | Same |
| Export options: metadata, claims, flattened claims, delimiter, JSON shape, timestamp format, Admin SDK field names | Firexport, Fuego | AU-214, JOB-045 | M4 | Same |
| Export with password hashes on request | Fuego | AU-073 | M4 | Same |
| Import users from CSV, JSON and JSON Lines | Firefoo, Firexport, Fuego | AU-074, AU-075, AU-215 | M4 | Same |
| Import JSON as a map by user ID, an array or a single user, and YAML | Fuego | AU-215 | M4 | Same |
| Map file columns to user fields on import | Firexport | AU-216 | M4 | Same |
| Skip accounts that already exist and list them | Firexport | AU-076 | M4 | Same |
| Import providers, metadata and a default for missing claims | Fuego | AU-217 | M4 | Same |
| Up to 1,000 users per import call, with no duplicate check | Fuego | AU-074, AU-075 | M4 | Differently: duplicates are found in the dry run |
| Import password hashes with every supported hash algorithm and its parameters | Fuego | AU-112, AU-225 | M10 | Same |
| Import users into a chosen tenant | Fuego | AU-110 | M10 | Same |
| Transfer users between projects | Firefoo | AU-078, AU-113 | M10 | Same |
| Transform each user with a script during import or export | Fuego | SCR-070 | M9 | Same |
| Scheduled backups of users | Fuego (claimed) | AU-071, SCR-080, SCR-086 | M9 | Differently: a saved export job with a schedule, run while the app is open, or by the operating system's scheduler through the CLI |

## Authentication advanced

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Tenant selector and a view per tenant | Fuego | AU-110 | M10 | Same |
| Statistics per tenant | Fuego (claimed) | AU-224 | M10 | Same |
| View second factors | Firexport, Fuego | AU-032 | M4 | Same |
| Add and edit phone second factors; read-only when other factor kinds exist | Fuego | AU-114 | M10 | Same |
| Create custom tokens with claims | Fuego | AU-218, AU-221, AU-222, AU-223 | M10 | Same |
| Obtain ID tokens by signing in with a custom token | Fuego | AU-219, AU-221, AU-222, AU-223 | M10 | Same |
| Generate password-reset, email-verification and email sign-in links, localhost allowed | Fuego | AU-220, AU-221, AU-222, AU-223 | M10 | Same |
| Explain that email and password sign-in is turned off when adding a user with a password | Firexport | AU-111, AU-226 | M10 | Same |

## Cloud Storage browsing

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| List buckets and switch between them | FirePilot, Fuego | ST-001, ST-002 | M5 | Same |
| Bucket cards with location, storage class, versioning and hierarchical namespace | Fuego | ST-200 | M5 | Same |
| Filter, reorder, rename (display name) and hide buckets; search buckets by name | Fuego | ST-201 | M5 | Same |
| Reopen the last bucket and folder | Fuego | ST-202 | M5 | Same |
| Folder tree and path bar | Fuego | ST-004, ST-005 | M5 | Same |
| List and grid views with size, type and time | Fuego | ST-011, ST-012, ST-013 | M5 | Same |
| Compact icon view | Fuego | ST-203 | M5 | Same |
| Search by text or glob with prefix, delimiter, start and end offset and page size | Fuego | ST-204 | M5 | Same |
| Include soft-deleted objects in a search | Fuego | ST-100, ST-204 | M10 | Same |
| Regular-expression, size and date filters | Fuego (claimed) | ST-205 | M5 | Differently: local filters over loaded items |
| Copy an object's gs:// URI | Fuego | ST-006 | M5 | Same |
| Keyboard shortcuts for Storage (search, delete) | Fuego | UX-140, UX-141 | M5 | Differently: FireCraft's own bindings |

## Cloud Storage files

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Preview images, resized | FirePilot, Fuego | ST-030, ST-031 | M5 | Same |
| Preview text files | FirePilot, Fuego | ST-032, ST-033 | M5 | Same |
| Edit a text file with syntax coloring and save it | Fuego | ST-207, ST-208 | M5 | Same |
| Full code editor with overview and diff | Fuego (claimed) | ST-208 | M5 | Same |
| Preview PDF files | Fuego | ST-104 | M10 | Same |
| Preview audio files | Fuego (claimed) | ST-104 | M10 | Same |
| Play video files | Fuego | ST-104 | M10 | Differently: played by the route KC-169 selects; a file no route can play shows its details and opens in the default app on desktop |
| Metadata: content type, size, times, MD5, download URL, storage URI | Fuego | ST-006, ST-020, ST-021, ST-023, ST-024 | M5 | Same |
| Edit custom metadata, keeping the download token | Fuego | ST-022, ST-067, ST-206 | M5 | Same |
| Version history of an object | Fuego | ST-100, ST-212, ST-213 | M10 | Same |
| Upload a new version at the same path | Fuego | ST-209 | M5 | Same |
| Saves and uploads that do not overwrite a concurrent change | Fuego | ST-044, ST-067, ST-207 | M5 | Same |
| Upload files and folders | FirePilot, Fuego | ST-040, ST-041, ST-042, ST-043, ST-045 | M5 | Same |
| Resumable uploads | Fuego (claimed) | ST-046 | M5 | Same |
| Download files and folders | Fuego | ST-050, ST-051, ST-054 | M5 | Same |
| ZIP and parallel downloads | Fuego (claimed) | ST-211, ARC-044 | M5 | Same |
| Rename, copy and move files | Fuego | ST-060, ST-061, ST-062 | M5 | Same |
| Drag to move and Alt-drag to copy across folders and buckets | Fuego | ST-062, ST-063, ST-210 | M5 | Same |
| Delete files with a shortcut | Fuego | ST-064, ST-065, UX-141 | M5 | Same |
| Signed URLs with 15 minutes, 1 hour, 1 day, 7 days or custom expiry; several files with copy all and copy as JSON | Fuego | ST-101, ST-214, ST-216 | M10 | Same |
| Sign as the key's account or as an impersonated service account | Fuego | ST-215 | M10 | Same |

## Realtime Database browsing

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Tree view loaded lazily | Fuego | RT-010, RT-011, UX-110 | M6 | Same |
| Panel (column) view | Fuego | RT-203 | M6 | Same |
| Table view with up to 50 child columns | Fuego | RT-021, RT-022, RT-204 | M6 | Same |
| Sum and average in table column headers | Fuego | RT-204 | M6 | Same |
| Raw JSON view up to 10 MB | Fuego | RT-020, RT-205 | M6 | Same |
| Keys paged at 25 to 1,000 per page, default 100, in key order | Fuego | RT-012 | M6 | Same |
| Large nodes show keys only | Fuego | RT-010, RT-015, RT-016 | M6 | Differently: key cap and byte guard instead of a fixed 1 MB rule |
| Count children, up to one million | Fuego | RT-206 | M6 | Same |
| Show priorities | Fuego | RT-123 | M10 | Same |
| Row previews and preview of a node's children | Fuego | RT-207 | M6 | Same |
| Push-ID creation time on hover | Fuego | RT-208 | M6 | Same |
| Generate and decode push IDs | Fuego | RT-209 | M6 | Same |
| Details panel: path, type, child count, size, priority | Fuego | RT-123, RT-210 | M10 | Same |
| View, generate and validate a JSON Schema for a node | Fuego | RT-245 | M8 | Same |
| Compare a node across databases | Fuego | RT-246 | M8 | Same |
| Copy a node's key, path, value, console link or REST URL | Fuego | RT-211 | M6 | Same |
| Select many nodes by checkbox, shift-click or rectangle for bulk actions | Fuego | RT-212 | M6 | Same |
| Generate read or listener code for Web, Node, Python, Go, Java and curl | Fuego | RT-247 | M8 | Same |
| Search children by key prefix | Fuego | RT-213 | M6 | Same |
| Query by key, value or child with equal-to and start or end bounds | Fuego | RT-030, RT-031, RT-033 | M6 | Same |
| Order a query by priority | Fuego | RT-123 | M10 | Same |
| Start-after and end-before bounds, a key tie-breaker, first or last limit of 1 to 10,000 | Fuego | RT-032, RT-214 | M6 | Same |
| Save queries | Fuego | RT-035 | M6 | Same |
| Placeholders in saved queries | Fuego | RT-215 | M6 | Same |
| Add a missing index rule from a failed query | Fuego | RT-034, RT-216 | M10 | Same |
| Live updates toggled per tab | Fuego | RT-060, RT-061, RT-062 | M6 | Same |
| Setting to turn live on by default | Fuego | RT-225 | M6 | Same |
| Live pauses in hidden windows and background tabs, stops after 15 idle minutes, shows its state | Fuego | RT-224 | M6 | Same |
| Live limits of 5 views per database and 10 in total | Fuego | RT-067, RT-226 | M6 | Differently: 5 per connection and 10 in total, both configurable |
| Download counter per tab and session totals of bytes down and up | Fuego | RT-068, RT-090, RT-092 | M6 | Same |
| Keyboard shortcuts for Realtime Database | Fuego | UX-140, UX-141 | M6 | Differently: FireCraft's own bindings |

## Realtime Database editing

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Edit a value in a details panel as text, number, boolean or JSON | Fuego | RT-045 | M6 | Same |
| Review the difference before saving | Fuego | RT-217 | M6 | Same |
| Checks before saving: depth 32, key length, arrays, empty objects | Fuego | RT-046, RT-218 | M6 | Same |
| Conflict-checked saves with reapply, use theirs and replace | Fuego | RT-049, RT-219 | M6 | Same |
| Inline editing in the table | Fuego | RT-220 | M6 | Same |
| Add a child under a chosen key or a generated push key | Fuego | RT-042, RT-221 | M6 | Same |
| Write the server time or an increment | Fuego | RT-122 | M10 | Same |
| Rename, move and copy nodes | Fuego | RT-047, RT-048 | M6 | Same |
| Delete, with the key or database name typed for large deletes | Fuego | RT-043, RT-222 | M6 | Same |
| Read-only paths or a read-only database, enforced in the app | Fuego | RT-223 | M6 | Same |

## Realtime Database rules and access

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| View and copy security rules | Fuego | RT-080, RT-081 | M6 | Same |
| Rules history of 50 versions | Fuego | RT-238 | M10 | Differently: local history of versions FireCraft read or published (KC-163) |
| Check rules with line and column errors | Fuego | RT-239 | M10 | Same |
| Apply rules with a diff and a guard against concurrent changes | Fuego | RT-120, RT-240 | M10 | Same |
| Rule coverage highlighting on the emulator | Fuego | RT-241 | M10 | Same |
| Read and write as an unauthenticated client | Fuego | RT-242, RT-243 | M10 | Same |
| Read and write as a chosen user with custom claims | Fuego | RT-121, RT-243 | M10 | Same |
| Save as admin a value prepared under another identity | Fuego | RT-243 | M10 | Same |
| Compare results across identities | Fuego | RT-244 | M10 | Same |

## Realtime Database import, export and jobs

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Export a node, a selection, a query result or a whole database | Fuego | RT-070, RT-071, RT-227 | M6 | Same |
| Export to JSON and JSON Lines | Fuego | RT-070 | M6 | Same |
| Export to CSV (comma, semicolon, tab, pipe) and YAML | Fuego | RT-228 | M6 | Same |
| Export keeping priorities | Fuego | RT-229 | M10 | Same |
| Partial export files written safely | Fuego | RT-230 | M6 | Same |
| Import JSON or JSON Lines with a preview | Fuego | RT-073, RT-074, RT-076, JOB-007 | M6 | Same |
| Import modes replace-merge, replace-all and skip | Fuego | RT-073, RT-231 | M6 | Same |
| Optionally delete keys whose imported value is null | Fuego | RT-232 | M6 | Same |
| Skip invalid children on import | Fuego | RT-233 | M6 | Same |
| Copy, move, rename and delete as jobs | Fuego | RT-043, RT-047, RT-048, RT-212 | M6 | Same |
| Update-children job with set, delete and rename operations | Fuego | RT-234 | M6 | Same |
| Server time and increment operations in the update-children job | Fuego | RT-122, RT-234 | M10 | Same |
| Script operations inside Realtime Database jobs | Fuego | SCR-070 | M9 | Same |
| Switch that avoids running function triggers | Fuego | RT-237 | M6 | Differently: emulator connections only unless KC-166 finds a means for real projects |
| Pause, resume and cancel jobs | Fuego | JOB-003, JOB-008, RT-076 | M6 | Same |
| Continue a job after a given path | Fuego | JOB-004, RT-235 | M6 | Same |
| Run a job again | Fuego | JOB-201, JOB-005, RT-076 | M6 | Same |
| Dialogs remember their settings | Fuego | RT-236 | M6 | Same |
| Saved job configurations (macros) | Fuego | SCR-080, SCR-081 | M9 | Same |

## Realtime Database instances

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Add a database by URL | Fuego | RT-003, RT-005 | M6 | Same |
| Create a database in us-central1, europe-west1 or asia-southeast1 | Fuego | RT-201 | M10 | Same |
| Rename, hide and reorder databases in lists | Fuego | RT-200 | M6 | Same |
| Database settings view | Fuego | RT-202 | M10 | Same |
| Copy a database to another database | Fuego | RT-048, RT-077 | M6 | Same |

## Scripting

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Run JavaScript against Firestore with an Admin SDK-style `db` | Firefoo, Firelize, Firexport | SCR-001, SCR-020, SCR-021 | M9 | Differently: embedded interpreter with no Node.js; every call is a registered command |
| TypeScript scripts | Firelize | SCR-002 | M9 | Differently: types are removed, not checked |
| Authentication from scripts (list, edit users) | Firefoo, Firelize | SCR-024 | M9 | Same |
| Realtime Database reads and updates from scripts | Fuego | SCR-026 | M9 | Same |
| An async `run()` function or a top-level-await template, its return value shown in table, tree or JSON | Firefoo, Firelize | SCR-003, SCR-048 | M9 | Same |
| Output console plus results as a table or JSON | Firefoo, Firelize, Firexport | SCR-047, SCR-048 | M9 | Same |
| Collection-group results shown in the table | Firefoo | SCR-048 | M9 | Same |
| Bundled packages for utilities, dates, CSV, async helpers, UUIDs and JWT | Firefoo | SCR-028, SCR-029 | M9 | Differently: built-in helper functions instead of third-party packages |
| `fetch` for outbound HTTP from scripts | Firefoo, Fuego | SCR-092 | M9 | Decision needed: rests on OD-12, awaiting the owner (OA-10); drafted as HTTPS origins the user approved for that script, never with a FireCraft credential |
| File system access from scripts | Firefoo | SCR-090, SCR-091 | M9 | Differently: files the user picks, or one folder the user grants for the run on desktop; no free access to the disk |
| Count aggregation in scripts | Firefoo | SCR-021 | M9 | Same |
| Editor with completion and syntax highlighting | Firefoo | SCR-060 | M9 | Same |
| Example scripts in the documentation | Firefoo, Firelize | SCR-065 | M9 | Same |
| Script state kept between runs | Firefoo | SCR-050 | M9 | Same |
| Batched writes in scripts | Firelize | SCR-021, SCR-022 | M9 | Same |
| Switch project, emulator or database inside a script | Firelize, Fuego | SCR-040, SCR-021 | M9 | Differently: only among connections the user allowed for that run |
| Breakpoint call with Resume and Cancel | Firelize | SCR-046 | M9 | Same |
| Run with a button or `Mod+Enter`; Stop takes effect at once | Firelize, Firexport | SCR-013, SCR-060 | M9 | Same |
| Save, Save As and Open script files, with an unsaved marker | Firelize | SCR-062 | M9 | Same |
| Format code and toggle line wrap | Firelize | SCR-061, SCR-060 | M9 | Same |
| Export script results as CSV or JSON, or chart them | Firexport | SCR-049 | M9 | Same |
| Last script kept per database | Firexport | SCR-063 | M9 | Same |
| Scripts run in a sandbox with no network access | Firexport | SCR-010 | M9 | Same |
| Values, read and write counts and errors as the Admin SDK gives them; errors on the right line; empty results say what was read | Firexport | SCR-031, SCR-032, SCR-002 | M9 | Same |
| Pipeline queries from scripts on Enterprise databases | Firexport | SCR-023 | M9 | Same |
| Scripts read-only by default, writes blocked before reaching Google | Firexport | SCR-041 | M9 | Same |
| Script stops before any request when its code names a different project | Firexport | SCR-030 | M9 | Same |
| Pasted setup code (Admin SDK init, key file, dotenv, environment variables) runs against the open database | Firexport | SCR-030, SCR-029 | M9 | Same |
| Scripts inside Firestore update, export and import, user import and export, and Realtime Database jobs | Fuego | SCR-070, SCR-071 | M9 | Differently: transforms cannot write; the job writes what they return |
| Script helpers: IDs, random values, get, pick and omit, GeoPoint, vector and FieldValue types | Fuego | SCR-021, SCR-028 | M9 | Same |
| Limits on run time, query size and response size | Fuego | SCR-011, SCR-012, SCR-014 | M9 | Same |
| Test a job script on 10 items with writes disabled; skip or stop on error | Fuego | SCR-072, SCR-073 | M9 | Same |
| Script library: save, load, manage and sync | Fuego | SCR-064 | M11 | Differently: synced only through settings sync to the user's own project |

## Command line

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| CLI for Firestore: projects, document get, list, create, set, update, delete, collections, query, export, import with dry run, index export, database clone | Fuego | PRD-020, ARC-035, SCR-100, SCR-106 | M9 | Same |
| CLI for Realtime Database and for users, including tokens, links and tenants | Fuego | PRD-020, SCR-100 | M10 | Same |
| CLI `open`, `config` and `completion` commands | Fuego | SCR-108, SCR-104 | M9 | Same |
| CLI command that starts the automation server | Fuego | SCR-120 | M9 | Same |
| CLI output as JSON, JSON Lines or text | Fuego | SCR-101 | M9 | Same |
| Environment variables for project, database and instance defaults and debugging | Fuego | SCR-103 | M9 | Same |
| Documented exit codes | Fuego | SCR-102 | M9 | Same |
| Default query limit for CLI reads | Fuego | SCR-105 | M9 | Differently: no maximum; large reads need an explicit flag |
| Install the CLI from the app's Help menu | Fuego | SCR-107 | M9 | Same |

## Automation interface

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| MCP server exposing read and write tools across Firestore, Realtime Database, indexes, users, Storage, jobs, exports, projects and bookmarks | Fuego | SCR-120, SCR-121, SCR-122, SCR-131 | M9 | Same |
| MCP over standard input and output from the CLI | Fuego | SCR-120 | M9 | Same |
| In-app MCP server on a loopback port with a bearer token | Fuego | SCR-124 | M9 | Same |
| Optional HTTPS for the in-app server | Fuego | SCR-130 | M9 | Same |
| Optional announcement of the server on the local network | Fuego | SCR-132 | M9 | Decision needed: drafted as not offered, because FireCraft contacts no host the user did not choose (OD-14); the address is shown in Settings instead |
| Compatibility mode for older clients | Fuego | SCR-129 | M9 | Same |
| MCP prompts and resources | Fuego | SCR-126 | M9 | Same |
| Setup snippets for common MCP clients | Fuego | SCR-128 | M9 | Same |

## Cost and usage counters

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Count the reads, writes and deletes the tool caused, by source and collection | Firexport | PRD-016, FS-140, FS-141, PRD-052 | M2 | Differently: counts FireCraft's own requests; use through the Firebase console cannot be seen |
| Usage over this session, today, yesterday, the last 7 and 30 days, stored locally for 30 days | Firexport | PRD-051 | M2 | Same |
| Counts include query runs, filters and documents leaving a live query | Firexport | FS-140, FS-142, PRD-052 | M7 | Same |
| Exact read units on Enterprise databases | Firexport | PRD-054 | M8 | Same |
| Short explanation of each counter | Firexport | PRD-053 | M2 | Same |
| Hide the usage view and still open it elsewhere | Firexport | PRD-055 | M2 | Same |
| Read and write cost of each operation stated before it runs | Firefoo, Firexport | FS-143, JOB-006, JOB-102 | M3 | Same |
| Per-tab download counter and session totals downloaded and uploaded | Fuego | PRD-050, PRD-056, PRD-016 | M6 | Same |
| Billable reads from query analysis | Firexport, Fuego | FS-193 | M7 | Same |

## Masking of personal data

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Masked view switch that makes the view read-only | Fuego | JOB-256 | M10 | Same |
| Masking methods: shape-preserving mask, placeholder, repeatable fake data, hash | Fuego | JOB-255 | M10 | Same |
| Detectors for email, phone, IP address, card numbers (Luhn) and field names; custom fields; excluded collections | Fuego | JOB-254 | M10 | Same |
| Optional offline name-recognition model, downloaded on demand | Fuego | JOB-259 | M10 | Differently: a model file the user supplies; FireCraft never downloads one |
| Export applies masking first and the transform script last | Fuego | JOB-257, SCR-074 | M10 | Same |
| Writes of masked data refused | Fuego | JOB-258 | M10 | Same |

## Tabs, panes and windows

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Opening an item opens it in a tab; choosing an item that is already open focuses its tab instead of opening another | Firefoo | UX-020, UX-305 | M2 | Same |
| Open an item in a new tab by middle-click or modifier-click | Fuego | UX-020 | M2 | Same |
| Duplicate a tab | Firefoo | UX-021 | M2 | Same |
| Reorder tabs by dragging | Firefoo, Firelize | UX-021 | M2 | Same |
| Pin a tab | Fuego (claimed) | UX-021 | M2 | Same |
| Rename a tab's title | Firefoo | UX-307 | M2 | Same |
| Reopen a closed tab by shortcut | Firefoo | UX-308 | M2 | Same |
| Clear a tab's results from its toolbar | Firefoo | UX-311 | M2 | Same |
| Split the workspace into panes, drag tabs between panes, focus the next pane and move a tab into it by shortcut | Firefoo, Fuego (claimed) | UX-022, UX-310 | M2 | Same |
| Open tabs are restored after a restart or an update | Firefoo | UX-024 | M2 | Same |
| Each tab has its own project and environment, and a tab can be switched between projects or between a project and its emulator | Firelize | UX-004, UX-309 | M2 | Same |
| Tab types: collection, query result (including live results), single document, collection group | Fuego | UX-306, FS-190 | M7 | Same: the types arrive in M2 and results that update live in M7 |
| Tab shortcuts: new, close, next, previous, go to tab N, go to last tab | Firefoo, Firelize, Fuego | UX-140, UX-349 | M2 | Same |
| Several native windows; open any item or project in a new window; tabs and data of different projects side by side across windows; works with macOS Stage Manager | Firelize, Fuego | UX-300, UX-301, UX-302, UX-313 | M11 | Differently: on the web a second window is a second browser tab that cannot write while the first holds the store (ARC-045) |
| State is shared live across windows: an edit appears in every window that shows the same document | Fuego | UX-300 | M11 | Same |
| Always-on-top window and fullscreen | Fuego | UX-303 | M11 | Differently: always-on-top is desktop only; the web uses the browser's fullscreen |

## Navigation

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Switch between a project's services from a sidebar or selector (Firestore, Authentication, scripts and so on) | Firefoo, Firelize, Fuego | UX-001 | M0 | Same |
| Project home page: services and saved workspaces listed, first steps shown on empty service pages | Fuego | UX-320, UX-160 | M11 | Same |
| Command palette that jumps to open tabs, collections, Authentication and saved queries | Firefoo, FirePilot, Fuego | UX-025, UX-316 | M2 | Same |
| Command palette reaches the collections of every connected project and switches project | FirePilot | UX-025, UX-316 | M2 | Same |
| Command palette with fuzzy matching and Recent, Commands, Go to and Utilities groups | Fuego | UX-025, UX-316 | M2 | Same |
| Palette utilities that generate IDs: UUID v4 and v7, short ID, NanoID, KSUID, Firestore ID, push ID, random number | Fuego | UX-317 | M2 | Same |
| Open a document directly by typing or pasting its ID or path | FirePilot | UX-026 | M2 | Same |
| Paste a Firebase console or Firebase Studio URL, or an app link, to open the matching item in the app | Fuego | UX-318 | M9 | Differently: console URLs are mapped only where their format is known (KC-188); Studio URLs once their format is established |
| Path bar shared by all views, editable inline, with the document ID pre-selected or a trailing slash ready for a new ID | Firelize, Fuego | UX-027, UX-314 | M2 | Same |
| Context menu on each path segment | Fuego | UX-314 | M2 | Same |
| Context menu on an item: open in new tab, open in new window, quick preview, bookmark, copy path, copy ID | Firelize, Fuego | UX-028, UX-313 | M11 | Same |
| Peek: a light preview of a document, file or node that keeps the current tab, query and scroll position | Fuego | UX-312 | M2 | Same |
| Find in page with next, previous and close | Fuego | UX-108 | M2 | Same |
| Show or hide the sidebar; a hidden sidebar opens on hover | Fuego | UX-002, UX-319 | M11 | Same |

## Global search

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Search collection names across all connected projects | FirePilot, Fuego | UX-321, UX-322 | M11 | Same |
| One search across Storage paths (with glob), users, collection names, root document IDs and Realtime Database names and keys | Fuego | UX-321, UX-323 | M11 | Same |
| Choose the search scope: all projects, the current one, or chosen ones | Fuego | UX-322 | M11 | Same |
| Open a result in the explorer, a new window or a peek, or a collection name as a collection-group query | Fuego | UX-324 | M11 | Same |
| Saved queries with a search placeholder run as part of global search | Fuego | UX-325 | M11 | Same |
| The command palette falls back to global search when nothing matches | Fuego | UX-326 | M11 | Same |

## Bookmarks and saved workspaces

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Bookmark collections, documents, queries, buckets, files and Realtime Database nodes | Fuego | UX-327 | M11 | Same |
| Bookmarks shown in the sidebar, a home bar and a dashboard widget, renamable, with icons | Fuego | UX-328, DSH-031 | M11 | Same |
| Mark saved queries as favourites | Fuego | UX-327, UX-328 | M11 | Same |
| Saved workspaces: named sets of tabs, created from the project home or by shortcut | Fuego | UX-330, UX-331, UX-350 | M11 | Same |
| Realtime Database workspaces of several tabs with an icon, a color and a local-only option | Fuego | UX-330, UX-332 | M11 | Same |

## Links and shareable files

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| App links for projects, documents, collections, queries, Storage, users, indexes and Realtime Database nodes, opened by the desktop app | Fuego | UX-333, UX-335, UX-337, UX-338 | M9 | Differently: the web app opens `https` links with the target after `#`, because a browser cannot register the scheme (UX-336) |
| Share a query as a text file, a bundle file or a link, and copy its JSON | Fuego | UX-333, UX-340, UX-343, FS-050 | M9 | Same |
| Copy and paste a query by shortcut | Fuego | UX-343 | M2 | Same |
| Bundle files holding backups, workspaces, dashboards, queries and saved jobs, with a manifest and an integrity check, opened by dragging onto the window or double-clicking | Fuego | UX-340, UX-341, UX-342, LOC-040 | M9 | Differently: a FireCraft file never contains credentials, where the competitor's backup holds decrypted keys; settings backup is the settings export (LOC-040) |
| Saved export and update configurations shared as files and run from the palette or bookmarks | Fuego | UX-340, UX-327, SCR-080, SCR-084 | M11 | Same |
| Copy an item's app link, Firebase console link or REST URL | Fuego | UX-333, UX-339, RT-211 | M9 | Same |

## Dashboards and charts

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Several dashboards, each with a free layout of widgets | Fuego | DSH-001, DSH-002, DSH-003 | M11 | Same |
| Input widget whose value feeds other widgets' queries | Fuego | DSH-040, DSH-041 | M11 | Same |
| Collection or query list widget | Fuego | DSH-020 | M11 | Same |
| Single document widget | Fuego | DSH-021 | M11 | Same |
| Aggregation widget with comparison to an earlier period | Fuego | DSH-022 | M11 | Same |
| Chart widgets | Fuego | DSH-023, DSH-060 | M11 | Same |
| Top list widget | Fuego | DSH-024 | M11 | Same |
| Map widget plotting GeoPoints, latitude and longitude fields, geohashes or coordinate arrays | Fuego | DSH-025 | M11 | Differently: points on an outline map drawn from bundled data; no tiles are fetched |
| Notes widget | Fuego | DSH-026 | M11 | Same |
| Authentication user count widget | Fuego | DSH-027 | M11 | Same |
| Cloud Storage file or listing widget | Fuego | DSH-028 | M11 | Same |
| Realtime Database node widget showing a value or a list | Fuego | DSH-029 | M11 | Same |
| Realtime Database aggregation (thousands of children, with period comparison), chart (bars, line, pie, donut) and top-list widgets | Fuego | DSH-030, DSH-023 | M11 | Same |
| Widgets refresh live or every 30 seconds to 15 minutes | Fuego | DSH-050, DSH-053 | M11 | Same |
| Clone a widget | Fuego | DSH-005 | M11 | Same |
| Download size of each widget refresh shown | Fuego | DSH-051, PRD-016 | M11 | Same |
| Dashboards shared in bundle files | Fuego | DSH-070, UX-340 | M11 | Same |

## Assistant

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Chat assistant in its own panel, aware of the current view | Fuego | AST-060 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Choice of AI provider and model, local or remote, with a test button | Fuego | AST-002, AST-003, AST-004, AST-007, AST-008 | M12 | Decision needed: rests on OD-12; remote providers need allow-list rows (SEC-020) and are not reachable from the reference web deployment (ASQ-1) |
| A local model keeps all data on the device | Fuego | AST-003, AST-023 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Model list fetched from the vendor's online catalog | Fuego | AST-006 | M12 | Differently: models are listed by the user's own endpoint or typed; no catalog is fetched |
| Confirmation before data leaves, showing the exact payload and a masked version | Fuego | AST-021, AST-022 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Data-access scope and write modes; writes off by default, never on production, each confirmed | Fuego | AST-041, AST-042, AST-043, AST-044 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Assistant tools: list collections, read the schema, count, query, read and write Realtime Database data | Fuego | AST-040, AST-045, AST-047 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Specialist help for schema improvement, index suggestions and sample data | Fuego | AST-064, AST-065, AST-066 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Answers shown as cards: JSON, query, results, samples, widget, question | Fuego | AST-060, AST-068 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Log of tool calls and of AI traffic | Fuego | AST-091, AST-092 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Conversations encrypted at rest | Fuego | AST-090 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Plain-language query box that writes and runs a query | Firexport, Fuego | AST-061 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10); FireCraft uses an endpoint the user configures, and the query is shown for review before it runs |
| AI names a saved query; optional automatic sending, off by default | Firexport | AST-067, AST-020 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10); FireCraft never sends automatically |
| AI suggests a better chart for a result | Firexport | AST-068 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| AI writes or fixes script code, as a diff with undo, limited to selected lines or per failed line | Firexport, Fuego | AST-063, SCR-060 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Before writing code, sample collections within a read cap and keep only field names and types | Firexport | AST-069 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Generate a JSON Schema from documents with AI help | Fuego | AST-064 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Generate documents as pipeline input with AI | Fuego | AST-065 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Ask AI about index advice | Fuego | AST-066 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |
| Turn text into a query vector for vector search | Fuego | AST-080, FS-286 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10); the text leaves the device for the embedding model the user configured |
| Create embeddings for one document or in bulk into a target field, choosing source field, provider, model, dimensions and limit | Fuego | AST-081, AST-082, AST-083 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10); document text leaves the device for the embedding model the user configured |
| Use the assistant from the command line, with the provider set by environment variable | Fuego | AST-102, SCR-103 | M12 | Decision needed: rests on OD-12, awaiting the owner (OA-10) |

## Browser extension

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| A browser extension for Chromium-based browsers and Firefox | Firexport, Fuego | EXT-001, EXT-002 | M12 | Differently: its JavaScript entry points fall under an exception to ARC-001 (EXT-001) |
| Developer-tools panel that records a page's Firestore listeners, queries, reads, writes, batches, transactions, aggregations and pipelines, and its Realtime Database, Storage and Authentication calls | Fuego | EXT-020, EXT-023 | M12 | Same |
| Filter recorded calls by kind and path, and see the documents of each call | Fuego | EXT-021, EXT-022, EXT-024 | M12 | Same |
| Cost estimate from bundled prices, marked as a minimum, per 1,000 visits, with a breakdown chart, per-project location, edition and free-tier settings, and an emulator-against-production comparison | Fuego | EXT-040, EXT-041, EXT-042, EXT-043, EXT-044 | M12 | Same |
| Export a recording as JSON, with or without document contents | Fuego | EXT-050, EXT-051 | M12 | Same |
| Copy a recorded query as code in many languages | Fuego | EXT-025, FS-295 | M12 | Same |
| Popup showing the page's project, SDK version and products, its configuration, and the signed-in user with claims and token on request | Fuego | EXT-060, EXT-061 | M12 | Same |
| Popup converters (REST values and typed JSON, timestamps, push-ID dates, ID tokens), console link lists and an optional badge | Fuego | EXT-062, EXT-063 | M12 | Same |
| Console helpers: copy path, link or exact JSON, readable dates on hover, export the query rows the console shows | Fuego | EXT-070, EXT-071, EXT-074 | M12 | Same |
| Console helpers for Storage preview and download, user JSON without hashes, opening the index dialog, Realtime Database values and REST URLs, with a button placement setting | Fuego | EXT-072, EXT-073, EXT-080 | M12 | Differently: the helpers copy and hand over; previewing and downloading Storage files happens in FireCraft (ST-030, ST-050) |
| Open the current item in the desktop app or add it there, through native messaging with a link fallback, with the connection status shown | Fuego | EXT-080, EXT-081, EXT-082, EXT-083, EXT-084 | M12 | Same |
| Extension interface in English, Italian, German, Spanish and French | Fuego | EXT-007, UX-347 | M12 | Same |
| No account and no telemetry; prices bundled; talks only to the local app | Fuego | EXT-004, EXT-005, EXT-006 | M12 | Same |
| Uninstall survey and links to the vendor's site | Firexport, Fuego | — | — | Not applicable: vendor surveys and promotion |
| Works inside the Firebase console from data the console page already loaded, with no extra permission | Firexport | EXT-071 | M12 | Differently: in the FireCraft web app instead of inside the console; the companion only exports rows the console loaded |
| Export query results and collections to files from inside the console | Firexport | JOB-060 | M3 | Differently: in the FireCraft web app instead of inside the console |
| Import CSV, JSON or JSON Lines into a collection from inside the console | Firexport | JOB-070 | M3 | Differently: in the FireCraft web app instead of inside the console |
| Edit whole documents and change document or collection IDs from inside the console | Firexport | FS-086, FS-217, FS-121 | M3 | Differently: in the FireCraft web app instead of inside the console |
| Document history and restore from inside the console | Firexport | FS-258, FS-260 | M7 | Differently: in the FireCraft web app instead of inside the console |
| Run Admin SDK scripts from inside the console | Firexport | SCR-001, SCR-021 | M9 | Differently: in the FireCraft web app instead of inside the console |
| Saved quick queries, explain cards, query insights export and result charts inside the console | Firexport | FS-056, FS-246, FS-247, FS-290 | M8 | Differently: in the FireCraft web app instead of inside the console |
| Rules and index export from inside the console | Firexport | FS-272, FS-237 | M7 | Differently: in the FireCraft web app instead of inside the console |
| View, edit, add, import and export Authentication users from inside the console | Firexport | AU-001, AU-040, AU-041, AU-071, AU-074 | M4 | Differently: in the FireCraft web app instead of inside the console |
| Go to a document by pasting its ID inside the console | Firexport | UX-026 | M2 | Differently: in the FireCraft web app instead of inside the console |
| Count the console's own reads, writes and deletes by source and collection, kept 30 days | Firexport | PRD-016, EXT-040 | M12 | Differently: FireCraft's cost meter counts its own requests per session, and the companion estimates a recorded page's calls; the console's internal traffic is not counted |

## Themes and display

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Light, dark and system themes | Firefoo, FirePilot, Firexport, Fuego | UX-060 | M0 | Same |
| An additional dark theme with blue-black surfaces | Fuego | UX-344 | M11 | Same |
| Choose the accent color | Fuego | UX-345 | M11 | Same |
| Zoom the interface | Fuego | UX-068 | M0 | Same |
| Custom or native title bar, with button style and position, a menu on F10 and an environment variable override | Fuego | UX-007, UX-304 | M11 | Differently: chosen in Settings; window buttons keep the platform's position and style |
| Option to show data in a monospace font | Firefoo | UX-346 | M2 | Same |
| Toasts with a chosen style, position and duration | Fuego | UX-353 | M2 | Differently: position and duration are chosen; toasts have the one style of the design system, in the chosen theme |
| Notification center | Fuego | UX-354 | M3 | Same |
| Interface languages: English, Spanish, Brazilian Portuguese, German, French, Japanese, Korean, Simplified and Traditional Chinese; a language setting | Firexport, Fuego | UX-347, UX-348 | M11 | Same |
| A look that matches the Firebase console, with an option to hide the product's logo | Firexport | UX-001 | M0 | Differently: FireCraft is its own app with its own design system and adds nothing to the console's pages |

## Keyboard

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Shortcuts for running and refreshing a query, counting, adding a filter and running a script | FirePilot, Firelize, Firexport, Fuego | UX-140, UX-350, FS-201, SCR-060 | M11 | Same |
| Keyboard-first: every action has a shortcut | FirePilot | PRD-010, UX-025, UX-350 | M11 | Same |
| Shortcuts use Cmd on macOS and Ctrl elsewhere | FirePilot, Fuego | UX-140 | M2 | Same |
| Full shortcut list by area | Fuego | UX-142 | M2 | Same |
| Change shortcuts, including the command palette's | Fuego | UX-350 | M11 | Same |
| App shortcuts: settings, quit, reload, app information, documentation, settings backup and restore | Firefoo, Firelize, Fuego | UX-140, UX-349, UX-350, UX-352 | M11 | Same |
| A shortcut per project, and projects 1 to 9 opened by shortcut | Fuego | UX-350 | M11 | Differently: the user binds "switch to connection" to any keys; `Mod+1`…`Mod+8` go to tabs by default |

## Help and onboarding

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Built-in guide to every feature with live previews, ordered by use, and start-up steps | Firexport | UX-357, UX-165, PRD-021 | M13 | Differently: bundled guide pages; no ordering by use, because nothing is measured |
| One-time hints pointing at features | Firexport | UX-356 | M13 | Same |
| News: toolbar badge, notices and "New" tags | Firexport | UX-355 | M13 | Differently: release notes bundled with each version; no news feed is fetched |
| Feedback form with attachments | Firexport, Fuego | — | — | Not applicable: vendor feedback form; Help opens the public issue tracker instead (UX-358) |
| Shortcuts to the documentation and app information | Fuego | UX-142, UX-166, UX-349 | M11 | Same |
| Documentation gives the read and write cost of each operation | Firefoo | PRD-015, PRD-021 | M13 | Differently: sizes and costs are estimated in the preview before each operation, and described in the user guide |
| Free website tools: pricing calculator, index file generator, rules checker | Fuego | EXT-040, FS-237, FS-273 | M12 | Differently: offered inside FireCraft and its companion rather than as website tools |

## Settings and sync

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Settings window opened with Mod+, | Firefoo, Firelize | UX-164 | M0 | Same |
| Reset all settings to defaults | Firexport | UX-164, LOC-051 | M1 | Differently: changes take effect at once (UX-061) rather than on save |
| Back up settings to a file and restore them | Fuego | LOC-040, LOC-045 | M1 | Differently: the file never contains credentials (SEC-065) |
| Sync settings to a Storage bucket or Firestore collection in the user's own project | Fuego | LOC-052, LOC-053, SEC-115 | M11 | Same |
| Sync workspaces and other saved views | Fuego | LOC-053 | M11 | Same |
| Sync conflict strategies: ask, keep local, keep remote, latest change | Fuego | LOC-055 | M11 | Same |
| Push, pull and preview a sync, and sync on a schedule | Fuego | LOC-054, LOC-056 | M11 | Same |
| Sync saved queries and settings through the vendor's cloud after Google sign-in | Firexport | LOC-052 | M11 | Not applicable: no vendor cloud (PRD-004); the same result comes from sync to the user's own project |

## Updates

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Install updates automatically, with a setting to turn that off | Firefoo, FirePilot, Firelize | SEC-025, REL-050, REL-051, REL-052 | M13 | Differently: FireCraft never installs by itself; it checks, shows the release notes, and can download and verify the installer for the user to run |
| Check for updates on demand and show the changes | Firexport, Fuego | REL-050, REL-051 | M13 | Same |
| Email notice of new versions | Fuego | — | — | Not applicable: needs a vendor mailing list (PRD-006); users can watch the repository's releases |
| Signed update packages | FirePilot | SEC-084, SEC-085 | M13 | Same |
| Download earlier versions, with checksums | Fuego | REL-053, SEC-084 | M1 | Same |

## Platforms and installation

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Windows x64 installer | Firefoo, FirePilot, Firelize, Fuego | PRD-002, REL-010, REL-056 | M1 | Same |
| Windows MSI package | FirePilot | REL-054 | M13 | Same |
| Windows portable executable | Fuego | REL-011 | M1 | Same |
| Windows ARM64 installer and portable build | Fuego | REL-055 | M13 | Same |
| Start menu and desktop shortcuts, and the app starts when installation ends | Firelize | REL-056 | M1 | Same |
| macOS on Apple silicon and Intel | Firefoo, FirePilot, Firelize, Fuego | PRD-002 | M0 | Same |
| macOS 11 and 12 supported | Firelize, Fuego | PRD-062 | M1 | Differently: the build is set to start on macOS 11 and 12 where the toolchain allows, but only macOS 13 and later is tested |
| Linux x64 as deb and rpm packages | Firefoo, FirePilot, Firelize, Fuego | PRD-060, REL-057, REL-058 | M11 | Same |
| Linux AppImage | FirePilot, Fuego | REL-057 | M11 | Same |
| Linux archive or standalone binary for systems without deb or rpm | Firefoo, Fuego | REL-057 | M11 | Same |
| Linux on ARM64 | Fuego | PRD-060, REL-057 | M11 | Same |
| Published system requirements: operating-system versions, memory and disk | Firelize, Fuego | PRD-061 | M13 | Same |
| Installed packages register the app's link scheme and bundle file type, so links and double-clicked files open in the app | Fuego | REL-059, REL-060 | M11 | Same |
| Runs in a web browser | Firexport | PRD-002 | M0 | Differently: a standalone web app for Chrome, Edge, Firefox and Safari, not an add-on inside the Firebase console |

## Privacy and outside services

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| No vendor backend: the app talks straight to Google's APIs | Firefoo, FirePilot, Firelize, Fuego | PRD-004, SEC-020 | M0 | Same |
| Licence checks that send the key, a device ID, the IP address, the OS and the version to a vendor server | Firefoo, Firelize, Firexport, Fuego | PRD-004 | — | Not applicable: no licence server |
| Update checks against a vendor server | Firefoo, FirePilot, Fuego | SEC-025, SEC-026 | M13 | Differently: off until the user turns it on; one request to api.github.com with no identifier |
| Usage telemetry and crash reports sent to the vendor | Firelize, Firexport, Fuego | PRD-005, SEC-043 | — | Not applicable: FireCraft sends none; crash notes stay on the device |
| Feedback forms and uninstall surveys sent to the vendor | Firexport, Fuego | ARC-082 | — | Not applicable: no vendor service; the user can copy redacted diagnostics into a public issue |
| News and notices from the vendor inside the app | Firexport | PRD-004 | — | Not applicable: would fetch vendor content |
| A statement of what leaves the device | Firefoo, FirePilot, Firelize, Firexport, Fuego | SEC-093 | M1 | Same |

## Licensing and pricing

| Capability | Offered by | Requirement | Stage | Coverage |
| --- | --- | --- | --- | --- |
| Free tier limited to one project | FirePilot, Firexport, Fuego | PRD-001 | — | Not applicable: everything is free with no limits |
| Paid plans by subscription, lifetime purchase or team seats, paid through a payment provider, with refunds | Firefoo, FirePilot, Firelize, Firexport, Fuego | PRD-001 | — | Not applicable: no payment of any kind |
| Free trial, then fall back to the free tier | Firefoo, FirePilot, Firelize, Fuego | PRD-001 | — | Not applicable: no trial is needed |
| Licence key activation with device limits and one active device at a time | Firefoo, FirePilot, Firelize, Firexport, Fuego | PRD-001, PRD-006 | — | Not applicable: no licence key or account |
| Licence page and diagnostics when the licence server cannot be reached | Fuego | — | — | Not applicable: no licence server |
