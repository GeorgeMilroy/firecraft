# 007 · Cloud Firestore

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

Firestore is the service FireCraft users open most often. This document defines how FireCraft
finds a project's Firestore databases, browses collections and documents, queries them, and reads
and edits documents, and what is specific to Firestore when the shared data jobs of
[spec 011](011-data-jobs.md) copy, move, export, import or change data in bulk. Layout and shared
views come from [spec 006](006-app-shell-design-system.md); safety rules come from
[spec 003](003-security-privacy.md), section 7. Every external fact cited here is in the
[knowledge register](../research/knowledge-register.md).

## 2. Scope by milestone

| Milestone | Delivers |
| --- | --- |
| M2 · Firestore explorer | Database choice, collection tree, paging, counting on demand, table, tree, JSON and card views, inspector, query builder, local filter, query history and saved queries, creating, editing, duplicating and deleting single documents, cost counting, activity log and undo for these edits |
| M3 · Firestore data movement | Copying, moving and renaming collections and documents with nested data; recursive deletion; field rename and removal across a collection; Firestore specifics of export, import, transfer and backup |
| Later | Live updates, point-in-time views and restore, index and TTL management, query explain, pipeline queries, vector search and vector editing, managed export and import, Security Rules |

## 3. Databases and navigation

A project can hold several named databases. FireCraft treats the database as part of every
Firestore location: a tab, a breadcrumb, a saved query and a log entry each name their database.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-001 | The Firestore navigator MUST list the databases of the connection's project (KC-011) and show for each its ID, edition, location and whether point-in-time recovery is enabled (KC-040). | M2 | C, UI |
| FS-002 | The user MUST be able to open any database of a connection. Two databases of one project MUST be openable in tabs side by side, and each tab's breadcrumb (UX-027) MUST begin with the database ID. | M2 | UI |
| FS-003 | A database of type Datastore mode, or an Enterprise database whose Firestore API is disabled (KC-040), MUST be listed but MUST NOT open. Selecting it MUST show an `Unsupported` error (ARC-050) that states which property prevents opening it and that FireCraft supports only Firestore databases with the Firestore API enabled. | M2 | U, UI |
| FS-004 | When the credential may not list databases, FireCraft MUST show the `Permission` error and MUST let the user type a database ID to open, with `(default)` offered first. | M2 | UI, C |
| FS-005 | The navigator MUST show the root collections of the open database, read with `listCollectionIds` on the database root, and the subcollections of a document, read with `listCollectionIds` on that document (KC-030). Children MUST load only when a node is expanded (UX-110) and MUST be paged. | M2 | C, UI |
| FS-006 | Opening a collection MUST open its documents in the workspace. Expanding a collection in the navigator MAY list its documents a page at a time, and expanding a document lists its subcollections. | M2 | UI |
| FS-007 | A document path that has subcollections but no document MUST be reachable: Go to path (UX-026) opens any syntactically valid document path, and the view then states "No document at this path", lists the path's subcollections and offers to create the document. | M2 | C, UI |
| FS-008 | A collection listing SHOULD also show document paths that have no document but have subcollections, marked distinctly from real documents, if the API offers this (see FQ-3). | M2 | C, UI |
| FS-009 | Listings and query results MUST load in pages of 50 documents by default. The page size MUST be configurable per tab and in Settings, from 10 to 1,000. "Load more" appends the next page, and the view states how many documents are loaded and whether more exist (UX-161). | M2 | UI, C |
| FS-010 | FireCraft MUST NOT count the documents of a collection or query automatically. A **Count** action runs a count aggregation of the current collection or query (KC-030) on demand and shows the result with the time it was taken. | M2 | C, UI |
| FS-011 | Pages after the first SHOULD be read at the `readTime` of the first page while that time is less than one hour old (KC-037), and the view shows "as of" that time. After that, the next page is read at the current time and the view states that the result spans two points in time. | M2 | C, UI |
| FS-012 | Documents and query results MUST be held in memory only (SEC-091). **Refresh** (`Mod+R`) re-reads the loaded pages. | M2 | U, R |

## 4. Views

Firestore uses the shared views of spec 006 (UX-100 to UX-114) and adds only how Firestore values
map onto them.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-020 | A collection or query result MUST be viewable as a table, a tree and JSON (UX-100, UX-110, UX-111), switched by a segmented control without reading the data again. | M2 | UI |
| FS-021 | At the Compact width the table MUST default to a card list (UX-043). Each card shows the document ID and the first four fields in the current column order, or the columns the user pinned. | M2 | UI |
| FS-022 | Table columns MUST be the union of the top-level field names of the loaded documents. Columns found in a later page are appended without reordering existing ones. The document ID column is pinned (UX-101). | M2 | U, UI |
| FS-023 | Every cell MUST show its value's type by icon or label as well as color (UX-123). A column whose documents hold different types shows each cell's own type; absent, null and empty string stay distinct (UX-102). | M2 | UI |
| FS-024 | Values MUST be shown exactly (UX-066): integers as full 64-bit decimals (KC-035); doubles marked as doubles so that `42` and `42.0` are told apart; NaN and infinities by name; timestamps to the microsecond in the user's time zone with UTC on hover (ARC-072); bytes as length and a hex preview; geopoints as latitude and longitude text, never as a map (SEC-031); references as paths that can be followed (FS-089). | M2 | U, UI |
| FS-025 | A vector value MUST be shown as its dimension count and its values, and MUST round-trip unchanged through every view, copy and export (KC-035a, FQ-5). | M2 | U, C |
| FS-026 | String values MUST be rendered inert (SEC-030). A value that looks like a URL is not fetched (SEC-031) and opens only through SEC-032. | M2 | U, UI |
| FS-027 | The **inspector** for a selected document MUST have three sections: Fields (a typed key-value tree), JSON (Typed JSON per JOB-040, with plain JSON as a labeled lossy option per JOB-044), and Metadata. | M2 | UI |
| FS-028 | Metadata MUST show the full path, the ID, the create time and the update time, the number of fields, and an estimated size against the document size limit of the database's edition (KC-036), labeled as an estimate. Subcollections are listed on demand. | M2 | UI, U |
| FS-029 | When the estimated size of a document is within 10% of the limit, the inspector and the editor MUST warn. | M2 | UI |

## 5. Query builder

The query builder edits one structured query (KC-034) against a collection or a collection group.
It never sends a query it can tell will be rejected.

```text
FROM  orders  [ ] all collections named "orders"
WHERE ( status == "paid"  AND  total >= 40 )  OR  tags array-contains-any ["vip","gift"]
ORDER BY createdAt desc, total asc     LIMIT 50     SELECT status, total
▶ Run   Σ Count · Sum · Average   { } Edit as JSON   ★ Save
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-040 | A condition MUST consist of a field path, an operator and, except for unary operators, a value. The operators MUST be every operator in KC-034: `<`, `<=`, `>`, `>=`, `==`, `!=`, `array-contains`, `in`, `array-contains-any`, `not-in`, and the unary IS_NAN, IS_NULL, IS_NOT_NAN and IS_NOT_NULL. | M2 | C, UI |
| FS-041 | Condition values MUST be entered with the typed editors of FS-081, and the list operators (`in`, `not-in`, `array-contains-any`) with a list editor. | M2 | UI |
| FS-042 | Conditions MUST be combinable in AND and OR groups, nested to any depth the user needs (KC-034). | M2 | C, UI |
| FS-043 | The user MUST be able to order by several fields, each ascending or descending, and set a limit. | M2 | C, UI |
| FS-044 | Paging MUST use cursors (KC-034): the next page starts after the last loaded document's order values. **Previous** returns to the cursor of the page before, kept locally for the tab. An offset is sent only when the user sets one in the JSON form. | M2 | C, UI |
| FS-045 | The user MUST be able to choose the fields returned (projection, KC-034). A projected document is marked as partial wherever it is shown, and editing it MUST first read the whole document. | M2 | C, UI |
| FS-046 | A query MUST be runnable as a collection-group query over all collections with a given ID (KC-034). Its results show each document's full path. | M2 | C, UI |
| FS-047 | The user MUST be able to run count, sum and average aggregations of a query on demand (KC-030, FQ-1), with the results labeled by function and field. | M2 | C, UI |
| FS-048 | Before sending, FireCraft MUST check every limit in KC-034: at most 30 values for `in` and `array-contains-any`, at most 10 for `not-in`, at most 30 disjunctions after conversion to disjunctive normal form, and no `not-in` together with `!=`, `in`, `array-contains-any` or OR. A violation is an `InvalidInput` error that names the condition and the rule, and the query is not sent. | M2 | U, UI |
| FS-049 | The conversion to disjunctive normal form used by FS-048 MUST be property-tested for equivalence with the original filter. | M2 | P |
| FS-050 | The query MUST be viewable and editable as JSON in the structured-query form of the REST API (KC-034, KC-035). Changes in either the builder or the JSON appear in the other; JSON the builder cannot show stays editable as JSON with a note saying why. | M2 | U, UI |
| FS-051 | When the server rejects a query because it needs an index, FireCraft MUST show a dedicated state that explains that a composite index is required, lists the fields, directions and collection or collection group the query uses, and offers to copy them as text. A link in the error, if present, opens only through SEC-032 (FQ-2). | M2 | U, UI |
| FS-052 | A running query MUST be cancellable (ARC-037), and its results MUST appear as the response stream is parsed (KC-033, ARC-036). | M2 | C, UI |
| FS-053 | A **local filter** MUST filter, sort and search the rows already loaded, without a request and without an index. It MUST be labeled "Loaded rows only", show "N of M loaded rows", and follow UX-103 and UX-108. When the local filter can be expressed as a server query, FireCraft offers to run it as one. | M2 | UI |
| FS-054 | Field paths in the builder MUST be completed from the fields of loaded documents. Completion uses local data only. | M2 | UI |
| FS-055 | **Query history** MUST record each query run, per connection and database, with its time and parameter values but no results (SEC-091), keep the last 100 by default, and be clearable. | M2 | U, UI |
| FS-056 | A query MUST be savable under a name, for one connection or for all, and for a collection pattern whose segments may be wildcards (`users/{uid}/orders`). Saved queries appear in the navigator and the command palette (UX-025). | M2 | UI, U |
| FS-057 | A saved query MAY declare typed parameters (`$since`, `$status`). Running it MUST ask for each value with the typed editor of its type, and wildcard segments of its pattern are asked for the same way. | M2 | UI, U |
| FS-058 | Saved queries MUST be exportable and importable as a settings file that holds only the `savedQueries` section (LOC-045). It contains no credentials and is validated before it is applied (SEC-065). | M2 | U |

## 6. Reading and editing documents

Every edit is a field-level update conditional on the document being unchanged since it was read,
unless the user deliberately chooses otherwise. All edits go through the safety policy and the
activity log (SEC-050 to SEC-057, JOB-120).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-080 | **Create** MUST offer a generated ID of 20 characters drawn from `A`–`Z`, `a`–`z` and `0`–`9`, produced locally from the `Random` port, or a custom ID validated against KC-036 (at most 1,500 bytes, no `/`, not `.` or `..`, not matching `__.*__`) before sending. Create MUST NOT overwrite an existing document. | M2 | U, C |
| FS-081 | There MUST be a typed editor (UX-113) for every value type in KC-035: null, boolean, integer (64-bit range), double (including NaN and both infinities), timestamp (microsecond precision, entered in any time zone and stored in UTC), string, bytes (base64 or hex, or loaded from a file), reference (a path validated against FS-080's rules for each segment), geopoint, array and map. | M2 | U, UI |
| FS-082 | Integer and double MUST be distinct, explicit choices. Typing `42` into a double keeps a double; FireCraft never changes a value's numeric type as a side effect of editing. | M2 | U, UI |
| FS-083 | The editor MUST NOT allow an array directly inside an array (KC-035) and MUST NOT allow nesting deeper than 20 levels (KC-036). | M2 | U |
| FS-084 | The user MUST be able to add, remove and rename a field at any depth. A rename removes the old field and sets the new one in a single update. | M2 | C, UI |
| FS-085 | Changing a field's type MUST be a separate action (UX-113) that shows the converted value first and refuses a conversion that loses information unless the user confirms it. | M2 | U, UI |
| FS-086 | The user MUST be able to edit a whole document as Typed JSON (JOB-040), validated as they type (UX-112). Saving shows the difference from the document as read (UX-114) and sends only the changed and removed fields. | M2 | U, UI, C |
| FS-087 | Every edit MUST be sent as an update whose mask lists only the changed field paths, leaving all other fields untouched (KC-030). | M2 | C |
| FS-088 | Every edit MUST by default carry a precondition that the document's update time is the one read (KC-030, SEC-057). On a `Conflict` FireCraft shows both versions (UX-114) and offers: apply my changes to the new version, overwrite with mine, or discard mine. | M2 | C, UI |
| FS-089 | A reference value MUST be followable: within the same database it opens its target (UX-020); in another database of the same project it opens that database; otherwise it shows the full name and does not switch connection. A missing target shows `NotFound`. | M2 | UI, C |
| FS-090 | **Duplicate** MUST create a copy of a document under a generated or custom ID in the same collection. Duplicating with nested data runs as a transfer (JOB-080) from M3. | M2 | C, UI |
| FS-091 | **Delete** MUST first check for subcollections (FS-005). A document without them is deleted after confirmation (UX-162, SEC-052). A document with them follows JOB-093; until M3 only the document itself can be deleted, and the confirmation says that its subcollections remain. | M2 | C, UI |
| FS-092 | The user MUST be able to copy a document's path, its ID, the document as Typed JSON or as plain JSON (labeled lossy), and a single field value, through UX-105 and SEC-033. | M2 | UI |
| FS-093 | Before sending a write FireCraft MUST validate, using the database's edition (ARC-054): document size (KC-036), nesting depth (KC-036), field name length of 1,500 bytes (KC-036), ID rules (KC-036) and request size (KC-031). A violation names the field and the rule. | M2 | U |
| FS-094 | A field holding a vector MUST be preserved unchanged by every edit of other fields. Editing a vector's value is not offered before verification of KC-035a; the editor shows it read-only and says why. | M2 | C, UI |
| FS-095 | Cells of scalar values MUST be editable in place in the table (UX-105) under the same rules as the inspector. | M2 | UI |

## 7. Collections and structure

These operations run as jobs and use the machinery of spec 011. This section adds only what is
specific to Firestore.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-120 | The user MUST be able to copy a document or a collection, with nested data to a chosen depth, to another path, database or connection, as a transfer (JOB-080 to JOB-083). Depth is bounded by the subcollection limit (KC-036). | M3 | E |
| FS-121 | **Move** of documents and collections MUST follow JOB-084. **Rename** of a collection or document is a move to a new ID under the same parent, and its plan MUST state that it is a copy followed by a delete, that the copies get new create and update times, and that references elsewhere that point to the old paths are not changed. | M3 | E, UI |
| FS-122 | Documents that do not exist but have subcollections (FS-007) MUST be carried by copy and move as paths: their subcollections are copied and no empty document is created at the destination. | M3 | C, E |
| FS-123 | Renaming or removing a field across a collection, a collection group or a query result MUST use JOB-090 to JOB-092. Field paths are given in the builder's field-path form, may be nested, and documents that lack the field are skipped and counted. | M3 | E |
| FS-124 | Deleting a collection, or a document with its subcollections, MUST run as a job that follows JOB-093 and JOB-094 and requires the confirmation of SEC-052 on Production. | M3 | E, UI |
| FS-125 | Export MUST read at one `readTime` per JOB-061 (KC-037), MUST accept a collection group as its scope, and MUST record each document with its full path so that nested data at any depth restores to the same place (JOB-076). | M3 | C, E |
| FS-126 | Import, transfer and restore MUST validate every document against the limits of the *destination* database's edition (KC-036, KC-031) during the dry run, so that data from an Enterprise database that exceeds Standard limits is reported before any write. | M3 | U, E |
| FS-127 | A backup (JOB-100) MUST discover every root collection with `listCollectionIds` and walk subcollections recursively, and its header MUST record the database ID and edition. | M3 | E |

## 8. Cost accounting

The session cost meter (PRD-016, UX-005) counts what FireCraft issued. It is not a bill. Where
FireCraft cannot know how Google counts a request, the meter marks the figure with `~` and its
tooltip says it is an estimate.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-140 | The meter MUST count, per connection and database, one read for each document returned by get, batchGet, list or runQuery, including projected documents. | M2 | U, C |
| FS-141 | The meter MUST count one write for each document created or updated, and one delete for each document deleted, as confirmed by the response. Writes rejected by a precondition or an error are counted separately as failed and not added to the totals. | M2 | U, C |
| FS-142 | Aggregations, `listCollectionIds` calls and queries that return no documents MUST be counted as requests and shown as estimated reads with `~` until FQ-4 is answered. | M2 | U, UI |
| FS-143 | Plans and confirmations (JOB-006, JOB-102) MUST estimate operations with the same rules, so that a plan's estimate and the meter after the run can be compared. | M3 | U |
| FS-144 | Counts for a Local connection MUST be shown in the same way and labeled as emulator requests. | M2 | UI |

## 9. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-160 | The commands below MUST be registered with the effect, execution and undo shown (ARC-030, ARC-032, JOB-137), and every Firestore interface action MUST map to one of them in the headless-parity table (ARC-034). | M2 | U, R |
| FS-161 | The confirmation of a command that is not undoable, or not undoable at its size (JOB-130), MUST say so and say what cannot be restored. | M2 | UI |

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `firestore.databases.list` | read | call | — |
| `firestore.collections.list` | read | call | — |
| `firestore.documents.list` | read | call | — |
| `firestore.documents.get` | read | call | — |
| `firestore.documents.query` | read | call | — |
| `firestore.documents.aggregate` | read | call | — |
| `firestore.documents.create` | write | call | Deletes the document if unchanged (JOB-133) |
| `firestore.documents.update` | write; destructive when it removes a field | call | Restores the previous values of the changed fields (JOB-133) |
| `firestore.documents.duplicate` | write | call | Deletes the copy if unchanged |
| `firestore.documents.delete` | destructive | call | Recreates the document with its ID and fields; create time is not restored |
| `firestore.documents.delete_recursive` | destructive | job | As delete, for each captured document within the capture limit (JOB-130); otherwise not undoable |
| `firestore.documents.copy` | write; destructive when it overwrites | job | Deletes the copies that are unchanged; overwritten documents are restored within the capture limit |
| `firestore.documents.move` | destructive | job | Recreates the sources and deletes unchanged copies, within the capture limit |
| `firestore.collections.copy` | write; destructive when it overwrites | job | As `documents.copy` |
| `firestore.collections.move` | destructive | job | As `documents.move`; also used for rename |
| `firestore.collections.delete` | destructive | job | As `delete_recursive` |
| `firestore.fields.bulk_update` | write; destructive when it removes or renames a field | job | Restores previous values of the changed fields within the capture limit |
| `firestore.data.export` | read | job | — (writes only a local file) |
| `firestore.data.import` | write; destructive when it overwrites or merges | job | Deletes created documents and restores overwritten or merged ones within the capture limit |
| `firestore.data.transfer` | write; destructive when it overwrites or merges | job | As import, at the destination |
| `firestore.data.backup` | read | job | — |
| `firestore.data.restore` | write; destructive when it overwrites or merges | job | As import |
| `firestore.queries.save` | local | call | Not logged; the saved query can be edited or deleted |
| `firestore.queries.delete` | local | call | Not logged; not restorable |
| `firestore.history.clear` | local | call | Not logged; not restorable |
| `firestore.queries.list` / `firestore.history.list` | local | call | — |
| `firestore.queries.export` / `firestore.queries.import` | local | call | Import: the imported queries can be deleted |

The Effect column gives the effect of an invocation as ARC-032 defines it; where two are listed,
the command declares the stronger. Copying a value, path or snippet to the clipboard is
interface-only (ARC-030) and has no command.

Create and update times are set by the server, so no undo restores them; JOB-137 requires this to
be stated in the delete confirmation.

## 10. Platform and emulator differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-170 | Every Firestore feature in this document MUST work on desktop and web, except where the capability matrix (ARC-046) records a cause: live updates (Later, KC-032), streamed export (web per the matrix), and jobs that run only while the tab is open (JOB-011). | M2 | W, E |
| FS-171 | On an Enterprise database FireCraft MUST apply that edition's limits: 16 MiB document size (KC-036) and 18 MiB request size (KC-031). | M2 | U |
| FS-172 | On an emulator connection FireCraft MUST authenticate with the emulator's admin token (KC-020), and the status bar MUST state that Security Rules are not applied to this access. | M2 | C, UI |
| FS-173 | On an emulator connection, if listing databases fails, FireCraft MUST offer `(default)` and a typed database ID (FS-004) (FQ-6). | M2 | C, UI |
| FS-174 | On a Local connection the query view MUST state that index requirements were not checked against a real database. | M2 | UI |
| FS-175 | Clearing the emulator's data (KC-021) MUST NOT be offered as a command (SEC-060). | M2 | U |

## 11. Later

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-190 | Live updates of an open collection or document SHOULD be offered: over gRPC on desktop and by polling on the web (KC-032). | Later | C, W |
| FS-191 | Views at a past time and restore from a past time SHOULD use `readTime` within the window the database allows (KC-037, KC-040). | Later | C, E |
| FS-192 | Composite indexes, single-field exemptions and TTL policies SHOULD be listable and manageable (KC-039), including creating the index that FS-051 describes. | Later | C |
| FS-193 | Query explain SHOULD show the indexes used and, on request, execution statistics (KC-038). | Later | C, UI |
| FS-194 | Pipeline queries SHOULD be offered on Enterprise databases (KC-041). | Later | C |
| FS-195 | Vector search SHOULD be offered with `findNearest`, enforcing its limits of 1,000 results and 2,048 dimensions (KC-034). | Later | U, C |
| FS-196 | Editing vector values SHOULD be offered once KC-035a is verified. | Later | U, C |
| FS-197 | Managed export, import and bulk deletion SHOULD be offered as long-running operations (KC-042). | Later | C |
| FS-198 | Viewing and editing Firestore Security Rules SHOULD be offered (FQ-8). | Later | C |

## 12. Acceptance scenarios

Each scenario is an end-to-end test (E) against the Firestore emulator, seeded by the test harness.
Scenarios A1 to A9 are due in M2 and A10 in M3.

**A1 · Nested data with a missing parent.** Given `users/u1/sessions/s1` exists and `users/u1`
does not, when the user expands `users` and goes to path `users/u1`, then the view says there is
no document at this path, lists `sessions`, and opening it shows `s1`.
Proves FS-005, FS-006, FS-007.

**A2 · Paging and counting.** Given `orders` holds 120 documents, when the user opens it, then 50
are shown with "more exist" and no count request was sent; when they choose Load more, Previous and
Count, then 100 rows, then the first page, then 120 are shown, and the meter shows 100 reads plus
an estimated count.
Proves FS-009, FS-010, FS-044, FS-140, FS-142.

**A3 · A query the builder refuses.** Given the query builder on `orders`, when the user adds
`status not-in` with 11 values, then the run is refused with a message naming `not-in` and the
limit of 10 and no request is sent; when they remove one value and add an OR group, then the run
is refused for combining `not-in` with OR.
Proves FS-040, FS-042, FS-048.

**A4 · Builder and JSON agree.** Given a query with an OR group, two order fields, a projection
and a limit, when the user opens it as JSON, changes the limit there and returns, then the builder
shows the new limit and running it returns only the projected fields, marked partial.
Proves FS-043, FS-045, FS-050.

**A5 · Types survive an edit.** Given a document with `count: 42` (integer), `ratio: 42.0`
(double) and a 64-bit integer above 2⁵³, when the user renames `ratio` to `share` and saves, then
the emulator holds `share` as a double, `count` and the large integer unchanged, and the request's
update mask named only `ratio` and `share`.
Proves FS-081, FS-082, FS-084, FS-087.

**A6 · Conflict on save.** Given the user has `orders/o1` open, when the harness changes `o1` and
the user then saves an edit, then the save is rejected, both versions are shown, and choosing
"apply my changes to the new version" keeps the harness's change and the user's.
Proves FS-088.

**A7 · Delete and undo.** Given `orders/o2` with no subcollections, when the user deletes it and
chooses Undo in the toast, then `o2` exists again with the same ID and fields, and the activity
log shows both operations.
Proves FS-091, FS-160.

**A8 · Saved query with a parameter.** Given a saved query "Paid since" on pattern
`shops/{shop}/orders` with parameter `$since` of type timestamp, when the user runs it from the
command palette, then FireCraft asks for `shop` and `$since`, runs the query, and the history
records both values.
Proves FS-055, FS-056, FS-057.

**A9 · Local filter is labeled.** Given 50 of 120 documents loaded, when the user filters loaded
rows by `status == "paid"`, then the view says "Loaded rows only", shows the matching count out of
50, and no request was sent; choosing "run on server" sends a query.
Proves FS-053.

**A10 · Rename a collection with nested data.** Given `drafts` with 30 documents, some with
subcollections, when the user renames it to `archive` and confirms the plan, then every document
and subcollection exists under `archive`, nothing remains under `drafts`, and the plan stated that
references are not updated.
Proves FS-120, FS-121, FS-122.

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| FQ-1 | Knowledge check needed: which aggregation functions `runAggregationQuery` supports (count, sum, average), how many may be sent in one request, and how sum and average treat non-numeric and mixed integer and double values. FS-047 is blocked until verified. | M2 |
| FQ-2 | Knowledge check needed: the error status and payload returned when a query needs an index, and whether it carries a link to create the index. Shapes FS-051. | M2 |
| FQ-3 | Knowledge check needed: whether listing documents can include paths that have subcollections but no document (and with which parameter). Decides FS-008. | M2 |
| FQ-4 | Knowledge check needed: how Google bills aggregation queries, `listCollectionIds`, queries that return no documents, and writes rejected by a precondition. Until answered, FS-142 marks them as estimates. | M2 |
| FQ-5 | Knowledge check needed: the REST encoding of vector values (KC-035a). FS-025 and FS-094 must be proven against the emulator and a real database before M2 ends. | M2 |
| FQ-6 | Knowledge check needed: whether the Firestore emulator supports named databases and the database list method. Shapes FS-173. | M2 |
| FQ-7 | Knowledge check needed: the exact forms of the `currentDocument` precondition (exists, update time) on patch, delete and commit writes, which FS-080, FS-088 and undo (JOB-132) depend on. | M2 |
| FQ-8 | Knowledge check needed: the API for reading and writing Firestore Security Rules, and the egress host it uses. Any new host needs a deep security review (SEC-020). | Later |
| FQ-9 | Knowledge check needed: how document size is calculated, so that FS-028 and FS-093 estimate it correctly. | M2 |
| FQ-10 | Knowledge check needed: the quoting rules for field paths with special characters in update masks, orders and filters. FS-084, FS-087 and FS-123 depend on them. | M2 |
| FQ-11 | Knowledge check needed: the valid ranges of timestamp and geopoint values, for the editors of FS-081. | M2 |
| FQ-12 | Knowledge check needed: the exact enum values of `firestoreDataAccessMode` that mean the Firestore API is disabled on an Enterprise database (KC-040). Shapes FS-003. | M2 |
| FQ-13 | Should Duplicate and Rename of a single document with subcollections be offered in M2 for small trees (under JOB-001's thresholds), rather than waiting for M3 jobs? | M2 |
