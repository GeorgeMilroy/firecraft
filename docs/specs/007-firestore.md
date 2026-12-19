# 007 · Cloud Firestore

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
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
| M7 · Firestore operations | Live updates; document history, views at a past time and restore; index, exemption and TTL management, index comparison, export and review; query explain and analyze; Security Rules viewing, listing, comparing and export; creating and cloning databases |
| M8 · Firestore Enterprise and analysis | Pipeline queries; vector search and vector editing; MongoDB-compatible databases where KC-126 allows; charts of results; schema analysis, JSON Schema validation and generation; type and code generation; an outline map of GeoPoints; comparing documents; image previews |
| Later | Managed export, import and bulk deletion (FS-197); editing and releasing Security Rules |

## 3. Databases and navigation

A project can hold several named databases. FireCraft treats the database as part of every
Firestore location: a tab, a breadcrumb, a saved query and a log entry each name their database.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-001 | The Firestore navigator MUST list the databases of the connection's project (KC-011) and show for each its ID, edition, location and whether point-in-time recovery is enabled (KC-040). | M2 | C, UI |
| FS-002 | The user MUST be able to open any database of a connection. Two databases of one project MUST be openable in tabs side by side, and each tab's breadcrumb (UX-027) MUST begin with the database ID. | M2 | UI |
| FS-003 | A database of type Datastore mode, or an Enterprise database whose Firestore API is disabled (KC-040), MUST be listed but MUST NOT open. Selecting it MUST show an `Unsupported` error (ARC-050) that states which property prevents opening it and that FireCraft supports only Firestore databases with the Firestore API enabled. An Enterprise database whose only data access is MongoDB-compatible follows FS-269. | M2 | U, UI |
| FS-004 | When the credential may not list databases, FireCraft MUST show the `Permission` error and MUST let the user type a database ID to open, with `(default)` offered first. | M2 | UI, C |
| FS-005 | The navigator MUST show the root collections of the open database, read with `listCollectionIds` on the database root, and the subcollections of a document, read with `listCollectionIds` on that document (KC-030). Children MUST load only when a node is expanded (UX-110) and MUST be paged. | M2 | C, UI |
| FS-006 | Opening a collection MUST open its documents in the workspace. Expanding a collection in the navigator MAY list its documents a page at a time, and expanding a document lists its subcollections. | M2 | UI |
| FS-007 | A document path that has subcollections but no document MUST be reachable: Go to path (UX-026) opens any syntactically valid document path, and the view then states "No document at this path", lists the path's subcollections and offers to create the document. | M2 | C, UI |
| FS-008 | A collection listing MUST be able to show, on request, document paths that have no document but have subcollections, marked distinctly from real documents, using the list method's option for missing documents (KC-110), paged with a limit and page tokens but without an order or a field mask, which that option cannot be combined with (KC-110). | M2 | C, UI |
| FS-009 | Listings and query results MUST load in pages of 50 documents by default. The page size MUST be configurable per tab and in Settings, from 10 to 1,000. "Load more" appends the next page, and the view states how many documents are loaded and whether more exist (UX-161). | M2 | UI, C |
| FS-010 | FireCraft MUST NOT count the documents of a collection or query automatically, unless the user has turned on automatic counts (FS-202). A **Count** action runs a count aggregation of the current collection or query (KC-030) on demand and shows the result with the time it was taken. | M2 | C, UI |
| FS-011 | Pages after the first SHOULD be read at the `readTime` of the first page while that time is less than one hour old (KC-037), and the view shows "as of" that time. After that, the next page is read at the current time and the view states that the result spans two points in time. | M2 | C, UI |
| FS-012 | Documents and query results MUST be held in memory only (SEC-091). **Refresh** (shortcut in spec 006, section 10) re-reads the loaded pages. | M2 | U, R |
| FS-200 | In a collection view the user MUST be able to go to a document by typing or pasting its ID, used exactly as given (leading and trailing spaces and characters such as parentheses included) after validation against KC-036. The document opens whether or not it is in the loaded pages, and a missing ID follows FS-007. | M2 | C, UI |
| FS-201 | The database picker MUST show each database's ID, edition, mode and location, filter as the user types, and be operable by keyboard and by a shortcut. Its **Refresh** MUST list the databases again (KC-011) so that databases created meanwhile appear. | M2 | C, UI |
| FS-202 | The user MUST be able to turn on, per connection and off by default, automatic counts: a count of each root collection shown in the navigator, and a count of the current query repeated when the query changes, at most once per second. Each count is labeled with its time, uses the aggregation of FS-010 and is counted by the meter (FS-142). | M2 | C, UI |

## 4. Views

Firestore uses the shared views of spec 006 (UX-100 to UX-114) and adds only how Firestore values
map onto them.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-020 | A collection or query result MUST be viewable as a table, a tree and JSON (UX-100, UX-110, UX-111), switched by a segmented control without reading the data again. | M2 | UI |
| FS-021 | At the Compact width the table MUST default to a card list (UX-043). Each card shows the document ID and the first four fields in the current column order, or the columns the user pinned. | M2 | UI |
| FS-022 | Table columns MUST be the union of the top-level field names of the loaded documents. Columns found in a later page are appended without reordering existing ones. The document ID column is pinned (UX-101). | M2 | U, UI |
| FS-023 | Every cell MUST show its value's type by icon or label as well as color (UX-123). A column whose documents hold different types shows each cell's own type; absent, null and empty string stay distinct (UX-102). | M2 | UI |
| FS-024 | Values MUST be shown exactly (UX-066): integers as full 64-bit decimals (KC-035); doubles marked as doubles so that `42` and `42.0` are told apart; NaN and infinities by name; timestamps to the microsecond in the user's time zone with UTC on hover (ARC-072); bytes as length and a hex preview; geopoints as latitude and longitude text in the format of UX-212, drawn on a map only by the map view (UX-220) from bundled data and never from fetched tiles (SEC-031); references as paths that can be followed (FS-089). | M2 | U, UI |
| FS-025 | A vector value MUST be shown as its dimension count and its values, and MUST round-trip unchanged through every view, copy and export (KC-035a, FQ-5). | M2 | U, C |
| FS-026 | String values MUST be rendered inert (SEC-030). A value that looks like a URL is not fetched (SEC-031) and opens only through SEC-032. | M2 | U, UI |
| FS-027 | The **inspector** for a selected document MUST have three sections: Fields (a typed key-value tree), JSON (Typed JSON per JOB-040, with plain JSON as a labeled lossy option per JOB-044), and Metadata. | M2 | UI |
| FS-028 | Metadata MUST show the full path, the ID, the create time and the update time, the number of fields, and an estimated size against the document size limit of the database's edition (KC-036), labeled as an estimate. Subcollections are listed on demand. | M2 | UI, U |
| FS-029 | When the estimated size of a document is within 10% of the limit, the inspector and the editor MUST warn. | M2 | UI |
| FS-203 | Firestore MUST supply, as metadata columns (UX-203) and as system fields for previews and templates (UX-209, UX-210): document ID, full path, create time, update time, the read time of the page, and the estimated size of FS-028, labeled as an estimate. | M2 | U, UI |
| FS-204 | A reference value MUST offer a preview of its target document, read on request with one counted read (FS-140) and shown as a peek (UX-312). A modifier-click follows the reference (FS-089). | M2 | C, UI |
| FS-205 | After FireCraft writes or deletes a document, every open view that shows that document MUST show its new state, taken from the write's response or from one re-read, without the user refreshing. | M2 | UI, E |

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
| FS-044 | Paging MUST use cursors (KC-034): the next page starts after the last loaded document's order values. **Previous** returns to the cursor of the page before, kept locally for the tab. An offset is sent only when the user sets one, in the builder or the JSON form; the builder states that skipped documents are billed as reads (KC-112). | M2 | C, UI |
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
| FS-057 | A saved query MAY declare typed parameters (`$since`, `$status`). Running it MUST ask for each value with the typed editor of its type, and wildcard segments of its pattern are asked for the same way. A condition value marked "ask when run" (FS-208) is such a parameter. | M2 | UI, U |
| FS-058 | Saved queries MUST be exportable and importable as a settings file that holds only the `savedQueries` section (LOC-045). It contains no credentials and is validated before it is applied (SEC-065). | M2 | U |
| FS-206 | The builder MUST offer **starts with** on strings and **between** (an inclusive range) as conveniences that it expands into two range conditions on the same field, and the JSON form (FS-050) shows the expansion. The upper bound for starts with MUST be the least string greater than every string with that prefix, and MUST be property-tested. | M2 | U, P, UI |
| FS-207 | The user MUST be able to set start-at, start-after, end-at and end-before cursors (KC-034) by entering a value for each order field, or from a document's context menu ("start after this document"). The view shows the active cursors. | M2 | C, UI |
| FS-208 | Any condition value MUST be markable as "ask when run", which makes it a typed parameter of the query (FS-057); for each such condition the user chooses whether an empty answer is an error or drops the condition. Running such a query from the builder, the history or a saved query asks for the values first. | M2 | U, UI |
| FS-209 | When a query has inequality conditions, the builder MUST show the ordering the server will apply, and where KC-111 requires an order on an inequality field ahead of the user's orders, MUST add it and say that it did. | M2 | U, C, UI |
| FS-210 | The user MUST be able to paste a query as FireCraft's query JSON, as a REST `structuredQuery` alone or inside a `runQuery` body with its `parent`, or as a Firebase console URL in a form recorded in KC-113. FireCraft parses it locally, never fetches the URL, reports each part it cannot represent, and opens the result in the builder. | M2 | U, UI |
| FS-211 | The user MUST be able to run one query against several targets at once: collection paths, collection groups, databases of one connection, and databases of different connections. Results MUST be labeled by target; each target is validated and may fail on its own (for example for a missing index); and cancelling stops every target. | M2 | C, UI |
| FS-212 | A saved query's scope MUST also be settable to a collection group and to a chosen set of databases, across connections. Running it on a target outside its scope MUST be refused with the reason. | M2 | U, UI |
| FS-213 | Saved queries whose scope matches the open collection MUST be shown as chips above its results: a click runs one, a pencil edits it, and a chip that cannot run there is disabled with the reason (UX-083). **Save current query** saves the active query as a saved query in one step. | M2 | UI |
| FS-214 | The user MUST be able to copy the current query and paste it into another builder with shortcuts, and save one query to a file and open one from a file, in the JSON form of FS-050. | M2 | U, UI |
| FS-215 | A query MUST be shareable as a FireCraft link that opens it in the builder of the receiver's matching connection. The link holds no credentials and no result data. | M9 | U, E |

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
| FS-216 | The user MUST be able to delete several selected documents in one command, confirmed once with their count (UX-162, SEC-052). Documents in the selection that have subcollections are handled as FS-091 says, and undo restores every deleted document within the capture limit (JOB-130). | M2 | C, UI |
| FS-217 | Renaming a document from the document view MUST, when the document and its nested data fit in one atomic commit (KC-031), move them in one commit that requires the new path not to exist and every source to be unchanged since read; otherwise it runs as the move of FS-121. Before either, FireCraft MUST show the number of documents, reads and writes, and state that create times change and references elsewhere are not updated. | M3 | C, E, UI |
| FS-218 | From a column header or a selection, the user MUST be able to add a field with a typed value, rename a field, or delete a field in the loaded or selected documents, as one command with a preview of the changes (UX-114). Each write carries the precondition of FS-088, and documents that lack the field are skipped and counted. | M2 | C, UI |
| FS-219 | The user MUST be able to add a collection, at the root or under a document, by naming it and creating its first document (FS-080). The dialog says that a collection exists only while it holds a document. | M2 | C, UI |
| FS-220 | The Typed JSON editor MUST offer completion snippets for every Typed JSON marker (JOB-040) and show, without any request, an inline hint for each timestamp in the display time zone and for each reference's database and path. | M2 | UI |
| FS-221 | In the document editor the user MUST be able to save the document to a Typed JSON file and load a Typed JSON file into the editor. A loaded file changes nothing remotely until the user saves, which follows FS-086. | M2 | U, UI |

## 7. Collections and structure

These operations run as jobs and use the machinery of spec 011. This section adds only what is
specific to Firestore.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-120 | The user MUST be able to copy a document or a collection, with nested data to a chosen depth, to another path, database or connection, as a transfer (JOB-080 to JOB-083). Depth is bounded by the subcollection limit (KC-036). | M3 | E |
| FS-121 | **Move** of documents and collections MUST follow JOB-084. **Rename** of a collection or document is a move to a new ID under the same parent, and its plan MUST state that it is a copy followed by a delete, that the copies get new create and update times, and that references elsewhere that point to the old paths are not changed. Move and rename follow JOB-240 to JOB-242. | M3 | E, UI |
| FS-122 | Documents that do not exist but have subcollections (FS-007) MUST be carried by copy and move as paths: their subcollections are copied and no empty document is created at the destination. | M3 | C, E |
| FS-123 | Renaming or removing a field across a collection, a collection group or a query result MUST use JOB-090 to JOB-092. Field paths are given in the builder's field-path form, may be nested, and documents that lack the field are skipped and counted. The same field changes over the loaded or selected documents of one view are also available interactively from M2 (FS-218). | M3 | E |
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
| `firestore.fields.bulk_update` | write; destructive when it removes or renames a field | call for the loaded or selected documents of one view below the threshold of JOB-001 (from M2, FS-218); job for whole collections, collection groups and query results (from M3, FS-123) | Restores previous values of the changed fields within the capture limit |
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
| `firestore.documents.delete_many` | destructive | call; job above the threshold of JOB-001 or when the scope is a query | Recreates each deleted document within the capture limit. Scope: selected documents (FS-216) or a query (JOB-251) |
| `firestore.documents.rename` | destructive | call (one atomic commit, FS-217); larger trees use `firestore.documents.move` | Renames back if the new documents are unchanged |
| `firestore.queries.run_many` | read | call | — (FS-211) |
| `firestore.documents.explain` | read; analyze runs the query | call | — (FS-245, FS-246) |
| `firestore.query_insights.export` | read | call | — (writes only a local file; FS-247) |
| `firestore.documents.watch` | read | call that streams until stopped | — (FS-250 to FS-252) |
| `firestore.documents.history` | read | call | — (FS-258) |
| `firestore.documents.restore` | destructive | call | Restores the version that was current before the restore (FS-260) |
| `firestore.documents.restore_bulk` | destructive | job | As `restore`, per document within the capture limit (FS-261) |
| `firestore.indexes.list` | read | call | — (FS-230) |
| `firestore.indexes.create` | write | job that follows the long-running operation | Deletes the index (FS-231, FS-232, FS-236) |
| `firestore.indexes.recreate` | destructive | job | Not undoable once the old index is deleted; the plan says so (FS-233) |
| `firestore.indexes.delete` | destructive | call | Recreates the index from the logged definition; it must build again (FS-233) |
| `firestore.indexes.compare` | read | call | — (FS-236) |
| `firestore.indexes.export` | read | call | — (writes only a local file; FS-237) |
| `firestore.field_indexes.update` | write; destructive when it removes indexing | call | Restores the previous field configuration (FS-234) |
| `firestore.ttl_policies.update` | destructive when it sets a policy; write when it removes one | call | Removes or restores the policy; documents Google already deleted are not restored (FS-235) |
| `firestore.index_review.run` | read | call | — (FS-239, FS-240) |
| `firestore.index_review.mark_reviewed` | local | call | Not logged; a finding can be unmarked (FS-241) |
| `firestore.index_review.export` | local | call | — (writes only a local file; FS-242) |
| `firestore.databases.create` | write | job that follows the long-running operation | Not undoable: FireCraft does not delete databases; the confirmation says so (FS-265) |
| `firestore.databases.clone` | write | job that follows the long-running operation | Not undoable: FireCraft does not delete databases; the confirmation says so (FS-266) |
| `firestore.apis.enable` | write | call | Not undoable: FireCraft does not turn APIs off; the confirmation says so (FS-268) |
| `firestore.rules.list` | read | call | — (FS-270, FS-271) |
| `firestore.rules.get` | read | call | — (FS-270, FS-272) |
| `firestore.rules.check` | read | call | — (FS-273) |
| `firestore.pipelines.execute` | read | call | — (FS-275 to FS-284) |
| `firestore.pipelines.explain` | read | call | — (FS-285) |
| `firestore.schema.analyze` | read | call | — (FS-291) |
| `firestore.schema.validate` | read; local when only loaded documents are checked | call | — (FS-293) |
| `firestore.schema.save` / `firestore.schema.delete` | local | call | Not logged; a kept analysis or attached schema can be replaced or deleted (FS-291, FS-293) |

The Effect column gives the effect of an invocation as ARC-032 defines it; where two are listed,
the command declares the stronger. Copying a value, path or snippet to the clipboard is
interface-only (ARC-030) and has no command. So are drawing and copying a chart, the map view,
generating code, type definitions or a JSON Schema from data already read, comparing documents
already read, parsing a pasted query or index link, and saving a chart, a generated file or one
document to a file the user chooses.

From M7, `firestore.documents.get`, `firestore.documents.list`, `firestore.documents.query` and
`firestore.documents.aggregate` take an optional `read_time` parameter (FS-257); a read at a past
time is still a `read`.

Create and update times are set by the server, so no undo restores them; JOB-137 requires this to
be stated in the delete confirmation.

## 10. Platform and emulator differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-170 | Every Firestore feature in this document MUST work on desktop and web, except where the capability matrix (ARC-046) records a cause: live updates (desktop listens, web polls; KC-032, FS-250), streamed export (web per the matrix), and jobs that run only while the tab is open (JOB-011). | M2 | W, E |
| FS-171 | On an Enterprise database FireCraft MUST apply that edition's limits: 16 MiB document size (KC-036) and 18 MiB request size (KC-031). | M2 | U |
| FS-172 | On an emulator connection FireCraft MUST authenticate with the emulator's admin token (KC-020), and the status bar MUST state that Security Rules are not applied to this access. | M2 | C, UI |
| FS-173 | On an emulator connection, if listing databases fails, FireCraft MUST offer `(default)` and a typed database ID (FS-004) (FQ-6). | M2 | C, UI |
| FS-174 | On a Local connection the query view MUST state that index requirements were not checked against a real database. | M2 | UI |
| FS-175 | Clearing the emulator's data (KC-021) MUST NOT be offered as a command (SEC-060). | M2 | U |

## 11. Advanced, and after 1.0

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-190 | Each open collection, query result, document and expanded tree node MUST be able to update live: by listening on desktop and by polling on the web (KC-032, KC-122), as FS-250 to FS-252 specify. | M7 | C, W |
| FS-191 | Views at a past time, document history and restore from a past time MUST use `readTime` within the window the database allows (KC-037, KC-040), as FS-255 to FS-262 specify. | M7 | C, E |
| FS-192 | Composite indexes, single-field exemptions and TTL policies MUST be listable and manageable (KC-039), including creating the index that FS-051 describes, comparing two databases, export in the Firebase CLI format and index review, as FS-230 to FS-242 specify. | M7 | C |
| FS-193 | Query explain MUST show the indexes used and, on request, execution statistics (KC-038), as FS-245 to FS-247 specify. | M7 | C, UI |
| FS-194 | Pipeline queries MUST be offered on Enterprise databases (KC-041), as FS-275 to FS-285 specify. | M8 | C |
| FS-195 | Vector search MUST be offered with `findNearest`, enforcing its limits of 1,000 results and 2,048 dimensions (KC-034), with the inputs of FS-286. | M8 | U, C |
| FS-196 | Editing vector values MUST be offered once KC-035a is verified, including float32 elements if KC-129 confirms them. | M8 | U, C |
| FS-197 | Managed export, import and bulk deletion SHOULD be offered as long-running operations (KC-042). | Later | C |
| FS-198 | Viewing, listing, comparing and exporting Firestore Security Rules MUST be offered as FS-270 to FS-273 specify (KC-127). Editing and releasing them SHOULD be offered after 1.0 (FQ-8). | M7 | C, UI |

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
| FQ-2 | Knowledge check needed: the error status and payload returned when a query needs an index, and whether it carries a link to create the index, and that link's form (KC-113). Shapes FS-051 and FS-232. | M2 |
| FQ-3 | Knowledge check needed: confirm KC-110 (`showMissing` on list, and what it cannot be combined with) against the REST reference and the emulator. Decides FS-008. | M2 |
| FQ-4 | Knowledge check needed: how Google bills aggregation queries, `listCollectionIds`, queries that return no documents, and writes rejected by a precondition. Until answered, FS-142 marks them as estimates. | M2 |
| FQ-5 | Knowledge check needed: the REST encoding of vector values (KC-035a). FS-025 and FS-094 must be proven against the emulator and a real database before M2 ends. | M2 |
| FQ-6 | Knowledge check needed: whether the Firestore emulator supports named databases and the database list method. Shapes FS-173. | M2 |
| FQ-7 | Knowledge check needed: the exact forms of the `currentDocument` precondition (exists, update time) on patch, delete and commit writes, which FS-080, FS-088 and undo (JOB-132) depend on. | M2 |
| FQ-8 | Knowledge check needed: the Firebase Rules API methods for listing, reading and checking Firestore rulesets and the release name of each database (KC-127), on `firebaserules.googleapis.com`, which needs its deep security review (SEC-020) before M7. Writing and releasing rules stays after 1.0. | M7 |
| FQ-9 | Knowledge check needed: how document size is calculated, so that FS-028 and FS-093 estimate it correctly. | M2 |
| FQ-10 | Knowledge check needed: the quoting rules for field paths with special characters in update masks, orders and filters. FS-084, FS-087 and FS-123 depend on them. | M2 |
| FQ-11 | Knowledge check needed: the valid ranges of timestamp and geopoint values, for the editors of FS-081. | M2 |
| FQ-12 | Knowledge check needed: the exact enum values of `firestoreDataAccessMode` that mean the Firestore API is disabled on an Enterprise database (KC-040). Shapes FS-003. | M2 |
| FQ-13 | Should Duplicate and Rename of a single document with subcollections be offered in M2 for small trees (under JOB-001's thresholds), rather than waiting for M3 jobs? FS-217 answers this for a rename that fits one atomic commit; it is scheduled for M3 and could move to M2 for that case. | M2 |
| FQ-14 | Knowledge check needed: KC-111, whether an explicit order must begin with an inequality field when a query has inequalities on several fields, and the implicit order the server applies. Shapes FS-209. | M2 |
| FQ-15 | Knowledge check needed: KC-112, whether documents skipped by an offset are billed as reads. Shapes the FS-044 notice and the meter (FS-140). | M2 |
| FQ-16 | Knowledge check needed: KC-113, the forms of Firebase console URLs that carry a collection path or a query (FS-210, M2) and the encoding of the console's index-creation link (FS-232, M7). If the query form cannot be recorded by M2, FS-210 drops console URLs as an input. | M2 |
| FQ-17 | Knowledge check needed: KC-114 to KC-117, the index resource and its Enterprise properties, text search indexes, TTL behavior, and the `firestore.indexes.json` format. Shapes FS-230 to FS-242. | M7 |
| FQ-18 | Knowledge check needed: KC-118, the execution statistics that explain returns on Standard and Enterprise databases, and KC-119, where query insights can be read and from which host. Shapes FS-245 to FS-247. | M7 |
| FQ-19 | Knowledge check needed: KC-120, how past versions of a document are found and whether `get` accepts `readTime`, and KC-121, whether the emulator honors read times. Shapes FS-258 and FS-262. | M7 |
| FQ-20 | Knowledge check needed: KC-122, the `Listen` stream over gRPC and the pure-Rust client that reaches it from desktop (ADR-0004). Shapes FS-250 to FS-252. | M7 |
| FQ-21 | Knowledge check needed: KC-125, creating and cloning databases and enabling the Firestore API through Service Usage. Shapes FS-265, FS-266 and FS-268. | M7 |
| FQ-22 | Knowledge check needed: KC-123, the pipeline stages, accumulators and expressions with their JSON form and stability, and KC-124, the `findNearest` parameters. Shapes FS-275 to FS-286. | M8 |
| FQ-23 | Knowledge check needed: KC-126, how a MongoDB-compatible database is reached and authenticated, and whether a pure-Rust driver can do it. Shapes FS-269. | M8 |
| FQ-24 | Knowledge check needed: KC-128, the terms and size of the bundled outline map data, and KC-129, pipeline support per SDK language and float32 vector elements. Shapes UX-220, FS-295, FS-296 and FS-196. | M8 |

## 14. Indexes

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-230 | The user MUST be able to list a database's composite indexes (KC-039, KC-114) with collection group, fields and their order, array or vector configuration, query scope, state and ID, and filter the list by collection group, field, state, scope and whether a field has a TTL policy. | M7 | C, UI |
| FS-231 | The user MUST be able to create a composite index with ascending, descending, array-contains and vector fields (with dimension) at collection or collection-group scope. FireCraft validates the definition before sending (KC-114), follows the long-running operation, and shows the index's state until it is ready or fails. | M7 | C, UI |
| FS-232 | Creating an index MUST be pre-fillable from the index-required state of FS-051, from a pasted Firebase console index link decoded locally and never fetched (KC-113), from a pasted `gcloud` index-creation command, and from a pasted `firestore.indexes.json` entry (KC-117). The user reviews the decoded definition before creating. | M7 | U, UI |
| FS-233 | The user MUST be able to delete an index after a confirmation that says queries needing it will fail, and to edit an index, which FireCraft MUST perform by creating the changed index and deleting the old one only after the new one is ready, stating this plan first (KC-114). | M7 | C, UI |
| FS-234 | The user MUST be able to list single-field index settings, add an exemption that turns ascending, descending and array-contains indexing on or off per scope for a field, and reset a field to the database's defaults (KC-039). | M7 | C, UI |
| FS-235 | The user MUST be able to list TTL policies with their state, and set or remove one on a timestamp field (KC-116). Setting one is `destructive`: its confirmation MUST state that Google will delete documents whose field is in the past, outside FireCraft's activity log and undo. | M7 | C, UI |
| FS-236 | The user MUST be able to compare the indexes, exemptions and TTL policies of two databases, in one connection or two, see which exist in only one or differ, and create chosen missing ones in the other database. | M7 | C, UI |
| FS-237 | The user MUST be able to export a database's composite indexes, field overrides and TTL policies as a `firestore.indexes.json` file in the Firebase CLI format (KC-117), named after the database when it is not `(default)`, and MUST be warned about each setting the format cannot express. | M7 | U |
| FS-238 | On Enterprise databases the index views MUST show and create the edition's index properties (KC-114). Text search indexes SHOULD be listable and creatable once KC-115 is verified. | M7 | C, UI |
| FS-239 | An **index review** of a query MUST take a query from the builder, editable before review, apply documented index rules locally to say which indexes it needs and whether existing ones serve it, and offer to check each finding with query explain (FS-245), marking it Confirmed, Rejected or Check failed. | M7 | U, C, UI |
| FS-240 | An index review of a database MUST examine its index list locally and report exact duplicates, indexes that differ only in the order of equality fields, indexes another index could replace, and indexes whose fields are a prefix of another's. | M7 | U, UI |
| FS-241 | Each review finding MUST state its kind (create, delete, exemption or observation), its tier (safe, trade-off or information) and its rule, and offer: create or delete (FS-231, FS-233), open the field's exemption (FS-234), and copy the definition as JSON, as a `firestore.indexes.json` entry, as a `gcloud` command or as a resource name. A finding marked reviewed MUST stay marked, per database, in the store. | M7 | U, UI |
| FS-242 | An index review MUST be exportable as a self-contained HTML file with no scripts, as Markdown, as a `firestore.indexes.json` of the indexes to create, as a `gcloud` script, and to the clipboard. PDF export SHOULD be offered. | M7 | U, UI |

## 15. Query explain and insights

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-245 | The user MUST be able to explain a query or aggregation, which returns its plan and the indexes used without running it, and to analyze it, which runs it and shows results returned, duration, read operations, index entries and documents scanned, and billing details where returned (KC-038, KC-118). Analyze MUST warn first that it reads and is billed like the query. | M7 | C, UI |
| FS-246 | Explain results MUST be shown as a summary card, as the raw response, or both, with the choice remembered. On Enterprise databases the card shows read units, latency, data read and the execution plan as a tree (KC-118). | M7 | UI |
| FS-247 | The user SHOULD be able to export the database's query insights (top queries with their statistics) as CSV or JSON once KC-119 is answered. If the source needs a host outside the allow list, this waits for the review that SEC-020 requires. | M7 | C, R |

## 16. Live updates

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-250 | Each collection, query-result, document and expanded tree-node view MUST have a live toggle. On desktop a live view listens for changes (KC-032, KC-122); on the web it polls at an interval the user sets (default 10 seconds) and says that it polls. Expanded nodes stay expanded as data changes, and Refresh stops the view's listeners and restarts those that were on. | M7 | C, W, UI |
| FS-251 | A live view MUST show its state (connecting, live, polling, paused, failed) and mark rows added, changed, and removed or no longer matching since the last change, not by color alone (UX-123). A change to a document the user is editing MUST NOT replace the edit; it is handled as a conflict (FS-088) when the user saves. | M7 | UI, E |
| FS-252 | Live views MUST be bounded: by default at most 5 per database and 10 in total (configurable), paused while their tab or window is hidden, and stopped after 15 minutes without input, each with a stated reason. Documents delivered by a listener or a poll MUST be counted by the meter (FS-140). | M7 | U, UI |

## 17. Document history and point-in-time reads

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-255 | Wherever a past time is chosen, FireCraft MUST show the window it can read: one hour, or the retention period and earliest version time when point-in-time recovery is on (KC-037, KC-040). When it is off, FireCraft MUST say so and offer to open the database's settings page in the Firebase console in the system browser. | M7 | C, UI |
| FS-256 | The time picker MUST offer a calendar with time entry, a bar of the available window that can be dragged, and shortcuts for one hour, one day and three days ago. Beyond the last hour it MUST round to whole minutes as KC-037 requires and say so. | M7 | U, UI |
| FS-257 | The user MUST be able to open a collection, a query (a collection group or an aggregation included) or a document as of a chosen past time. Such a view MUST be read-only and labeled with its time, and its rows can be compared with and restored to the current data (FS-259, FS-260). | M7 | C, UI |
| FS-258 | The user MUST be able to list a document's past versions within the window, each with its update time, found by reads at earlier times as KC-120 describes. Each read is counted (FS-140), and the user can stop the search or set how many versions to find. | M7 | C, UI |
| FS-259 | The user MUST be able to compare any listed version with the current document or with another version (UX-114). A deleted document opened by its path (FS-200) shows its last version against nothing. | M7 | UI |
| FS-260 | The user MUST be able to restore a past version whole, or only chosen fields, in one write conditional on the current document being unchanged since read (FS-088), including recreating a deleted document. The restore is logged and undoable (JOB-133). | M7 | C, E |
| FS-261 | The user MUST be able to restore, as a job, the selected documents or every document that matched a query at a chosen past time to their state at that time, including documents deleted since and, optionally, named subcollections. The plan shows a sample of the differences (SEC-053), and on Production the typed confirmation of SEC-052 is required. | M7 | E, UI |
| FS-262 | On an emulator connection, past-time views and history SHOULD be offered if the emulator honors read times (KC-121), stating that history begins when the emulator started. | M7 | C |

## 18. Databases

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-265 | The user MUST be able to create a database with an ID, a location, an edition and, for Enterprise, MongoDB compatibility, with point-in-time recovery and delete protection as options (KC-125). The ID is validated before sending, and creation runs as a job that follows the long-running operation. | M7 | C, E |
| FS-266 | The user MUST be able to clone a database as of a chosen past minute into a new database in the same project (KC-125), as a job that follows the long-running operation, choosing the time with the picker of FS-256. | M7 | C, E |
| FS-267 | When a project has no Firestore database, the Firestore view MUST say so and offer Create database (FS-265), Refresh (FS-201) and opening the project's Firestore page in the Firebase console in the system browser. | M7 | UI |
| FS-268 | When the Firestore API is disabled for a project, FireCraft MUST name the API and offer to open its enablement page in the system browser. Enabling it from the app, through the Service Usage API (KC-125), MUST be offered once that host has passed the review SEC-020 requires; it is a `write` command whose confirmation names the API and the project. | M7 | UI, C, R |
| FS-269 | An Enterprise database whose data access is only MongoDB-compatible MUST be listed with that mode. On desktop, reading and querying it over the MongoDB protocol MUST be offered once KC-126 is verified and its endpoint has passed the review SEC-020 requires; the web build states that it cannot open such a database, because a page cannot open the connection the protocol needs. Until then FS-003 applies. If KC-126 shows that it cannot be done within the principles of spec 001, the capability goes to the owner under PRD-023. | M8 | C, R |

## 19. Security Rules

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-270 | The user MUST be able to view the Security Rules released for each database (KC-127), read-only, with syntax coloring, the release time and the ruleset name. | M7 | C, UI |
| FS-271 | The user MUST be able to list the project's rulesets, including ones never released, open any of them, and compare two (UX-114). | M7 | C, UI |
| FS-272 | The user MUST be able to export any ruleset as a `firestore.rules` file that holds its source exactly as stored, byte for byte, and copy it. | M7 | U, C |
| FS-273 | The user SHOULD be able to check a rules source for errors without releasing it, each error shown at its line and column, once KC-127 confirms the method. | M7 | C, UI |

## 20. Pipeline queries and vector search

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-275 | On Enterprise databases the user MUST be able to build a pipeline query (KC-041, KC-123) in a stage builder or as JSON, switch between the two, and convert a structured query into an equivalent pipeline. A pipeline that a structured query can express MAY be converted back. | M8 | U, C, UI |
| FS-276 | A pipeline MUST be able to start from a collection, a collection group, the whole database, a list of document paths, or literal values the user types. | M8 | C, UI |
| FS-277 | The builder MUST offer the stages that filter and reshape documents: where, select, add fields, remove fields and replace with. | M8 | C, UI |
| FS-278 | The builder MUST offer the stages that order and page: sort, limit and offset. | M8 | C, UI |
| FS-279 | The builder MUST offer distinct, and aggregate with grouping and the accumulators of KC-123: count, count distinct, conditional count, sum, average, minimum, maximum, first, last, array and distinct array. | M8 | C, UI |
| FS-280 | The builder MUST offer the stages that combine and restructure: unnest, union, sample and variable binding, and a raw stage whose JSON is sent as written. | M8 | C, UI |
| FS-281 | The builder MUST offer the search stages of KC-123: nearest-vector search (FS-286), text search, and geospatial search by center and maximum distance, each with a field for the score. | M8 | C, UI |
| FS-282 | Conditions and computed fields MUST be built from the expression groups of KC-123: comparison, array, set, string (prefix, suffix, contains, wildcard, regular expression), existence, absence, error and type tests, and transforms (case, trim, reverse, length, type, storage size, vector length, parent). Groups combine with AND, OR, NOR and XOR, each negatable, and an expression-tree mode edits any expression. | M8 | U, C, UI |
| FS-283 | Each stage MUST be a card that can be collapsed, reordered, removed and edited as JSON. The user can preview the output of any stage and count it, each on request (FS-010). | M8 | UI |
| FS-284 | Pipeline results MUST appear in the same views as query results, with create and update times available as fields. Pipelines MUST be savable and shareable like queries (FS-056, FS-214), runnable at a past time (FS-257), and are not offered live. | M8 | C, UI |
| FS-285 | Pipeline explain MUST show the plan tree, the indexes used and a warning for each full scan, and analyze adds execution statistics (KC-123). | M8 | C, UI |
| FS-286 | Nearest-vector search, in the query builder and as a pipeline stage, MUST take a vector field, a query vector typed, pasted or taken from a document's vector field, a distance measure (cosine, Euclidean or dot product), a limit of at most 1,000, an optional distance result field and threshold, and pre-filter conditions. FireCraft validates the dimension count (at most 2,048) before sending (KC-034, KC-124). | M8 | U, C, UI |

## 21. Analysis

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-290 | The user MUST be able to chart a query, pipeline or aggregation result with the chart component (DSH-060 to DSH-065), choosing fields from the result's columns. A chart of a live view redraws as the view changes, and charting reads nothing more. | M8 | UI |
| FS-291 | **Schema analysis** MUST sample a collection or collection group up to a document count and read budget the user sets (default 2,000 reads), optionally descending into subcollections to a chosen depth, and report each field path with its types, the share of documents that have it, mixed types and maps whose keys look like IDs. The result holds names, types and counts only, no values, and may be kept in the store with its time. | M8 | C, U, UI |
| FS-292 | The user MUST be able to generate a JSON Schema from a schema analysis or from chosen documents, with Firestore types expressed as Typed JSON (JOB-040), and copy or save it. | M8 | U |
| FS-293 | The user MUST be able to validate loaded or sampled documents against a JSON Schema and see each failure with its document and path, and to attach a schema to a collection pattern so that the document editor shows its findings in a footer before saving, as warnings that do not block. | M8 | U, UI |
| FS-294 | The user MUST be able to generate type definitions from a schema analysis for TypeScript, Dart, Kotlin, Java, Swift and Objective-C, and copy or save them. | M8 | U |
| FS-295 | The user MUST be able to generate code for the current query in the Admin SDKs for Node.js, Python, Go, Java, C#, PHP and Ruby and the client SDKs for the web, Android (Kotlin, Java) and Apple platforms (Swift), and for a pipeline in the languages KC-129 lists. The code is text to copy; FireCraft never runs it. | M8 | U |
| FS-296 | The user MUST be able to show the GeoPoint fields of loaded results, or a pair of numeric fields chosen as latitude and longitude, in the map view (UX-220). Selecting a point selects its document. | M8 | UI |
| FS-297 | The user MUST be able to compare two documents side by side (UX-114), chosen from any databases and connections, such as an emulator copy and its production original. Each is read on request. | M8 | C, UI |
| FS-298 | A bytes value whose content is a PNG, JPEG, GIF or WebP image MUST be previewable on request in the cell, the inspector and a peek, decoded locally under limits on dimensions and decoded size. A value that fails to decode is shown as bytes. | M8 | U, UI |
| FS-299 | A string that is a `gs://` URI or a Firebase Storage download URL of a bucket in the connection's resource set (SEC-027) MUST be previewable on request by reading the object through the Storage API, under FS-298's limits. Any other URL MUST NOT be fetched and opens only through SEC-032. | M8 | U, UI, R |
