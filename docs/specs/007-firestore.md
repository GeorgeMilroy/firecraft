# 007 · Cloud Firestore

| | |
| --- | --- |
| Status | Approved |
| Version | 0.3 |
| Last updated | 2026-12-21 |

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
| M2 · Firestore explorer | Database choice, collection tree, paging, counting on demand, table, tree, JSON and card views, inspector, query builder, local filter, query history and saved queries, creating, editing, duplicating and deleting single documents, deleting or changing a field in up to 500 named documents at once in one commit (JOB-261), cost counting, activity log and undo for these edits |
| M3 · Firestore data movement | Copying, moving and renaming collections and documents with nested data; recursive deletion; field rename and removal across a collection; deleting or changing larger sets of documents as jobs; Firestore specifics of export, import, transfer and backup |
| M7 · Firestore operations | Live updates; document history, views at a past time and restore; index, exemption and TTL management, index comparison, export and review; query explain and analyze; Security Rules viewing, listing, comparing and export; creating and cloning databases; pasting Firebase console addresses (FS-304) |
| M8 · Firestore Enterprise and analysis | Pipeline queries; vector search and vector editing; MongoDB-compatible databases where KC-126 allows; charts of results; schema analysis, JSON Schema validation and generation; type and code generation; an outline map of GeoPoints; comparing documents; image previews |
| Later | Managed export, import and bulk deletion (FS-197); editing and releasing Security Rules |

## 3. Databases and navigation

A project can hold several named databases. FireCraft treats the database as part of every
Firestore location: a tab, a breadcrumb, a saved query and a log entry each name their database.
Whether a database can be opened is judged from the properties of its database resource
(KC-040), never from the answer to a data request: an Enterprise database is created with
Firestore data access off unless asked otherwise (KC-470), so such databases are common, and the
answer a data request then receives is not documented (KC-472).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-001 | The Firestore navigator MUST list the databases of the connection's project (KC-011), read with `firestore.databases.list` the first time the user opens Firestore for the connection (CON-040) and again on Refresh (FS-201), together with the database IDs added by hand (CON-104), each marked so. For each database it MUST show its ID, its edition (`databaseEdition`), its mode (`type`), whether Firestore data access is enabled (`firestoreDataAccessMode`), its location (`locationId`) and whether point-in-time recovery is enabled (`pointInTimeRecoveryEnablement`) (KC-040). This is the one list of a database's attributes: the database picker (FS-201, CON-114) and every other view of databases show it. A database added by hand whose attributes are not known shows "not known" for each. The listing writes each database ID to `known_names` (UX-026). An empty list follows CON-115; a refused one follows FS-004 and CON-041. | M2 | C, UI |
| FS-002 | The user MUST be able to open any database of a connection. Two databases of one project MUST be openable in tabs side by side, and each tab's breadcrumb (UX-027) MUST begin with the database ID. | M2 | UI |
| FS-003 | A database MUST be listed but MUST NOT open when its `type` is `DATASTORE_MODE` (KC-471) or its `firestoreDataAccessMode` is `DATA_ACCESS_MODE_DISABLED` (KC-040). A `firestoreDataAccessMode` that is absent or `DATA_ACCESS_MODE_UNSPECIFIED` is read as the edition's default: enabled on Standard, disabled on Enterprise (KC-470). FireCraft MUST judge this from these properties alone, never from the answer to a data request. Selecting such a database MUST show an `Unsupported` error (ARC-050) with the code `firestore.database_unsupported`, which names the property and its value, says that FireCraft opens only Firestore databases with Firestore data access enabled, and, for an Enterprise database, says that its access mode can be changed after creation (KC-470). Until M8 an Enterprise database whose only data access is MongoDB-compatible is refused in the same way; from M8, FS-269 decides. | M2 | U, UI |
| FS-004 | When the database listing is refused in the category `Permission` (ARC-051), FireCraft MUST show that error with the permission the answer names, when it names one, and MUST let the user type a database ID to open, with `(default)` offered first. A typed ID other than `(default)` is checked against KC-522 before anything is sent, and one that fails is refused under the field with `firestore.database_id_invalid`, naming the rule. A database that answers its first request is saved with the connection as CON-104 says (`addedResources`, LOC-070); one that answers `NotFound` is not saved. Until its attributes are known it opens, and the limits of FS-093 are those of Standard edition. | M2 | UI, C |
| FS-005 | The navigator MUST show the root collections of the open database, read with `listCollectionIds` on the database root, and the subcollections of a document, read with `listCollectionIds` on that document (KC-030, KC-466), through `firestore.collections.list`. Children MUST load only when a node is expanded (UX-110), in pages of 100 IDs: FireCraft always sends `pageSize` 100 and follows `nextPageToken`, and the node offers **Load more** while a token remains (KC-466). IDs are shown in the order the server returns them. A refused listing shows its error on its node (ARC-050) and leaves the other nodes usable. Each collection path read is written to `known_names` for completion (UX-026). | M2 | C, UI |
| FS-006 | Opening a collection MUST open its documents in the workspace in a collection tab (FS-300), in the table view (FS-020), as UX-020 says; the documents are read as a query with no condition, ordered by document name and paged as FS-009 says. Expanding a collection in the navigator MUST list its documents with `documents.list`, paged with page tokens in pages of the size of FS-009 (KC-465), and expanding a document lists its subcollections (FS-005). | M2 | UI |
| FS-007 | Go to path (UX-026) MUST open any document path whose segments are even in number and each valid under KC-517, and any collection path, odd in number, as a collection (FS-006). Any other input is refused under the field with `navigation.path_invalid`, naming the first invalid segment and the rule (UX-026). When no document exists at a document path, the view states "No document at this path", lists the path's subcollections (FS-005) or states that it has none, and offers to create the document (FS-080). | M2 | C, UI |
| FS-008 | A collection listing MUST offer a toggle **Show paths without documents**, off by default, that lists, with `documents.list` and its `showMissing` option (KC-110), the document paths that have no document but have documents below them. Each such row is marked by an icon and the text "No document" (UX-123), shows no create or update time, and opens as FS-007 says. While the toggle is on, the listing is in the default order of `documents.list` (KC-465), paged with page tokens in pages of the size of FS-009 and without offset or cursors, read as FS-011 says of a listing, and sorting on the server (UX-103) is disabled with the reason (UX-083), because `showMissing` cannot be combined with an order (KC-110, KC-532). | M2 | C, UI |
| FS-009 | Listings and query results MUST load in pages of `behavior.firestore_page_size` documents (default 50, from 10 to 1,000). A tab may set its own page size in the same range, kept with the tab in `workspace_session`; a value outside the range is refused with `settings.invalid_value`. A query page asks for exactly the page size as its `limit`, never one more; when the query has a limit of its own (FS-043), each page asks for the smaller of the page size and what is left of that limit, and paging stops when it is reached. A query view says "more may exist" while its last page came back full and its limit is not reached, and the next page starts after the last loaded document by the cursor of FS-044, never by `offset`. The last **Load more** can therefore return nothing, which Google bills as one read (KC-501) and the meter counts (FS-140). A listing (`documents.list`: FS-006, FS-008) always sends its own `pageSize`, follows `nextPageToken`, and says that more exist exactly while a token is returned (KC-465); one of its pages may hold fewer documents than asked. **Load more** appends the next page, and the view states how many documents are loaded and whether more exist or may exist (UX-161). | M2 | U, UI, C |
| FS-010 | FireCraft MUST NOT count the documents of a collection or query automatically, unless the user has turned on automatic counts (FS-202). A **Count** action runs one `count` aggregation of the current collection or query (KC-193) on demand, through `firestore.documents.aggregate`, and shows the result with the time it was taken. A count the server does not finish within its 60 seconds is shown as failed, with the server's answer (KC-193). | M2 | C, UI |
| FS-011 | The pages of a query after the first, those of a collection tab included (FS-006), SHOULD be read at the `readTime` of the query's first page while that time is less than 55 minutes old by the device clock, inside the one-hour window of KC-037, and the view shows "as of" that time. Each page is a `runQuery`. The read time of the first page is the `readTime` of the last message of its answer: the times within one answer may increase, and the documents before a message are then unchanged up to its time (KC-584); the emulator gives every message the same time (KC-569). A later page sends that time in its request body (KC-546, KC-569); a count of the query (FS-010) taken while its pages are read at that time is sent with it in its body too (KC-568). After that, the next page is read at the current time and the view states, with both times, that the result spans two points in time. A listing made with `documents.list` (the navigator's expansion, FS-006; FS-008) is read page by page at the time of each request, and its view says "loaded page by page" where a query's says "as of": its answer carries no read time (KC-465), and FireCraft sends no `readTime` to `documents.list` on any connection in M2, because the emulator refuses one written in a request's address (KC-566). Refresh starts again from a new first page. | M2 | C, UI |
| FS-012 | Documents and query results MUST be held in memory only (SEC-091). **Refresh** (shortcut in spec 006, section 10) re-reads the loaded pages. | M2 | U, R |
| FS-200 | In a collection view the user MUST be able to go to a document by typing or pasting its ID, used exactly as given (leading and trailing spaces and characters such as parentheses included) after validation against KC-517; an ID that fails it is refused under the field with `navigation.path_invalid`, naming the rule. The ID is sent as one path segment encoded as FS-306 says, and is never trimmed or normalised. The document opens whether or not it is in the loaded pages, and a missing ID follows FS-007. | M2 | C, UI |
| FS-201 | The database picker is held by CON-114, opens by the shortcut of spec 006, section 10, and MUST show for each database the attributes of FS-001. Its **Refresh** lists the databases again (KC-011) as CON-111 says, so that databases created meanwhile appear and those that have gone are marked. | M2 | C, UI |
| FS-202 | The user MUST be able to turn on, per connection, automatic counts, kept as the connection's member `automaticCounts` (LOC-070) and off by default: a count of each of the first 50 root collections shown in the navigator, and a count of the current query, sent once the query has passed FS-048 and stayed unchanged for one second, and at most once per second. Each count is labeled with its time, uses the aggregation of FS-010 and is counted by the meter (FS-142). Turning them on states that each count is billed at least one read, and one read for each 1,000 index entries it reads (KC-193); on a Production connection that statement is a confirmation (UX-162) that the user must accept. | M2 | C, UI |
| FS-306 | Wherever FireCraft puts a document ID or a collection ID into the address of a request (the path of `get` and `documents.list`, the parent of `runQuery`, `runAggregationQuery` and `listCollectionIds`), it MUST percent-encode every byte of the ID other than the ASCII letters, digits and `-._~`, a character outside ASCII as its UTF-8 bytes, so that `+` is sent as `%2B` and `é` as `%C3%A9`. A name in a request body (a `name`, a `referenceValue`, a document in a write) is sent unencoded, and a name in an answer is read as unencoded (KC-547). A unit test checks the encoding, and a contract test creates, reads, lists, queries ordered by the document name and names in a cursor (FS-044) each of the IDs `per%cent`, `hash#tag`, `what?`, `with space`, `plus+sign`, `café` and `a.b`. | M2 | U, C |

### Tabs and context menus

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-300 | Firestore MUST give its tabs the types of the table below (UX-306), each with its icon and its name in the tab's accessible description. | M2 | UI |
| FS-301 | The context menu of each kind of Firestore item MUST offer the actions of the table below that are due in M2, each also in the command palette (UX-028); those of tabs, panes, path segments and column headers are spec 006's (UX-021, UX-022, UX-314, UX-205). An action that does not apply to the item, such as a write on a read-only connection or database (SEC-050, SEC-110), is shown disabled with the reason (UX-083). | M2 | UI |

| Tab type | What it shows | Opened by |
| --- | --- | --- |
| Database | The root collections of one database, with its attributes (FS-001) | Opening a database (FS-002) |
| Collection | The documents of one collection path, with its query builder (FS-006, section 5) | Opening a collection (FS-006, FS-007) |
| Query result | A query opened from the history, a saved query, a pasted query or a file, or run against several targets (FS-055, FS-056, FS-210, FS-211, FS-214) | Running such a query |
| Collection-group query | A query over every collection with one ID (FS-046) | Choosing the collection group in the builder or the navigator |
| Document | One document, with its inspector and editor (FS-027, FS-086) | Opening a document or a path with no document (FS-007, FS-200) |

| Item | Context-menu actions in M2 |
| --- | --- |
| Database | Open, Open in new tab, Refresh (FS-201), Copy ID |
| Collection (navigator node, path segment) | Open, Open in new tab, New document (FS-080), Count (FS-010), Query the collection group with this ID (FS-046), Copy path, Copy ID |
| Document (row, tree node, navigator node) | Open, Open in new tab, Peek (UX-312), Duplicate (FS-090), Delete (FS-091), Add collection (FS-219), Start after this document (FS-207), Save to file (FS-221), Copy path, Copy ID, Copy as Typed JSON, Copy as plain JSON (FS-092) |
| Path with no document (FS-007, FS-008) | Open, Open in new tab, Create document here (FS-080), Copy path |
| Field or cell | Edit (FS-095), Change type (FS-085), Rename field, Remove field (FS-084), Copy value (FS-092); on a reference also Follow (FS-089) and Preview (FS-204) |
| Several selected documents | Delete the selection (FS-216), Add, rename or remove a field (FS-218), Copy, Copy as JSON (UX-105) |
| Saved query | Run, Edit, Peek, Rename, Delete (FS-056), Export (FS-058) |
| Query history entry | Run, Open in builder, Save as query (FS-055), Copy query (UX-343) |

## 4. Views

Firestore uses the shared views of spec 006 (UX-100 to UX-114) and adds only how Firestore values
map onto them.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-020 | A collection or query result MUST be viewable as a table, a tree and JSON (UX-100, UX-110, UX-111), switched by a segmented control without reading the data again. | M2 | UI |
| FS-021 | At the Compact width the table MUST default to a card list (UX-043). Each card shows the document ID and the first four fields in the current column order, or the columns the user pinned. | M2 | UI |
| FS-022 | Table columns MUST be the union of the top-level field names of the loaded documents, in the order in which each name first appears in them, unless a column layout is remembered for the resource pattern (UX-101), which then orders the columns it names. Columns found in a later page are appended without reordering existing ones. At most 500 field columns are created; beyond that the view says how many fields are not shown as columns, and they remain visible in the tree and JSON views and the inspector. The document ID column is pinned (UX-101). | M2 | U, UI |
| FS-023 | Every cell MUST show its value's type by icon or label as well as color (UX-123). A column whose documents hold different types shows each cell's own type; absent, null and empty string stay distinct (UX-102). Editing a cell and pasting into it (UX-206) use the type of that cell's value, not a type of the column. | M2 | UI |
| FS-024 | Values MUST be shown exactly (UX-066): integers as full 64-bit decimals (KC-035); doubles as the shortest decimal text that reads back to the same double, always with a decimal point or an exponent and a double mark, so that `42` and `42.0` are told apart and `-0.0` is shown as such; NaN and the infinities by name; timestamps to the microsecond in the display time zone, with UTC on hover and on focus (ARC-072), a display format that shows fewer digits marking the value as shown approximately (UX-066, UX-212); bytes as their length and a hex preview of the first 16 bytes; geopoints as latitude and longitude text in the format of UX-212, never drawn on fetched map tiles (SEC-031); references as paths that can be followed (FS-089). The map view arrives in M8 (FS-296). | M2 | U, UI |
| FS-025 | A map value whose only fields are `__type__`, holding the string `__vector__`, and `value`, holding an array of doubles, is a vector, as the emulator stores and serves it (KC-531). FireCraft MUST show it as its dimension count and its first 8 values, with all its values in the JSON view and the inspector, and MUST round-trip it unchanged through every view, every copy and Typed JSON (JOB-040). Any other map value with a reserved key is shown as the map the server returned, read-only (FS-094). The check of this encoding against a real database is FQ-5's. | M2 | U, C |
| FS-026 | String values MUST be rendered inert (SEC-030). A value that looks like a URL is not fetched (SEC-031) and opens only through SEC-032. | M2 | U, UI |
| FS-027 | The **inspector** for a selected document MUST have three sections: Fields (a typed key-value tree), JSON (Typed JSON per JOB-040, with plain JSON as a labeled lossy option per JOB-044), and Metadata. | M2 | UI |
| FS-028 | Metadata MUST show the full path, the ID, the create time and the update time, the number of fields, and the size of the document computed as KC-511 describes, a nested map counting only its field names and values, against the document size limit of the database's edition (KC-036, KC-486), labeled as an estimate. Subcollections are listed on request (FS-005). | M2 | UI, U |
| FS-029 | When the estimated size of a document (FS-028) is at least 90% of its edition's limit, the inspector and the editor MUST show a warning that states the size and the limit; above the limit the editor refuses to save, as FS-093 says. | M2 | UI |
| FS-203 | Firestore MUST supply, as metadata columns (UX-203) and as system fields for previews and templates (UX-209, UX-210): document ID, full path, create time, update time, the read time of the page, and the estimated size of FS-028, labeled as an estimate. | M2 | U, UI |
| FS-204 | A reference value MUST offer a preview of its target document, read on request with one counted read (FS-140) and shown as a peek (UX-312), opened by `Shift+Space` on the reference, by a click with Alt (Option on macOS) held, or from its context menu. The plain activation of the reference's own control follows it (FS-089), and a click with `Mod` held follows it in a new tab (UX-020). | M2 | C, UI |
| FS-205 | After FireCraft writes or deletes a document, every open view of the same connection and database that shows that document MUST show its new state without the user refreshing, taken from what was sent and the update time of the write result (FS-087, KC-571), or, when the write held a value the server computes, from one re-read counted by the meter (FS-140). A write result holds no create time (KC-479), so after a create the views show the create time as not known until the document is next read. In a query result, a document that no longer matches the query stays in place, marked "no longer matches" until the next run or refresh, and a deleted document is marked deleted (UX-123). | M2 | UI, E |

## 5. Query builder

The query builder edits one structured query (KC-034) against a collection or a collection group.
On a Standard database it never sends a query that breaks a limit Google documents for it
(FS-048).

```text
FROM  orders  [ ] all collections named "orders"
WHERE ( status == "paid"  AND  total >= 40 )  OR  tags array-contains-any ["vip","gift"]
ORDER BY createdAt desc, total asc     LIMIT 50     SELECT status, total
▶ Run   Σ Count · Sum · Average   { } JSON form   ★ Save
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-040 | A condition MUST consist of a field path, an operator and, except for unary operators, a value. The operators MUST be every operator in KC-034: `<`, `<=`, `>`, `>=`, `==`, `!=`, `array-contains`, `in`, `array-contains-any`, `not-in`, and the unary IS_NAN, IS_NULL, IS_NOT_NAN and IS_NOT_NULL. | M2 | C, UI |
| FS-041 | Condition values MUST be entered with the typed editors of FS-081, and the list operators (`in`, `not-in`, `array-contains-any`) with a list editor. | M2 | UI |
| FS-042 | Conditions MUST be combinable in AND and OR groups nested to at least 5 levels (KC-034); deeper nesting is allowed while the query passes FS-048. | M2 | C, UI |
| FS-043 | The user MUST be able to order by several fields, each ascending or descending, and set a limit from 1 to 1,000,000, or none; a query without a limit loads page by page (FS-009). When the query orders by a field, or has a `!=` or `not-in` condition on it, the builder states that documents without that field are not returned (KC-490). | M2 | C, UI |
| FS-044 | Query results MUST be paged with cursors (KC-034, KC-469): FireCraft sends the full order that KC-111 gives the query, ending with the document name, and the next page starts just after the last loaded document, by a `startAt` cursor whose `before` is false and which holds that document's value of each of those fields, the document name as FS-305 sends it (KC-544). Whenever a cursor holds a value for the document name (here, FS-207), FireCraft writes `__name__` out as the last entry of `orderBy`, in the direction of the last order before it, or ascending when there is none, and never relies on the order the server adds by itself, because a cursor with more values than the written order has fields is refused (KC-469, KC-564). Each page then starts exactly after the last loaded document, inside a run of equal values as across runs (KC-562), also when the orders have mixed directions (KC-563). **Previous** removes the last loaded page from the view and returns to the pages before it, from memory and without a request; **Load more** then reads that page again. An offset is sent only when the user sets one, in the builder or the JSON form; the builder states that each skipped document is billed as a read (KC-112), and the meter counts them (FS-140). | M2 | C, UI |
| FS-045 | The user MUST be able to choose the fields returned (projection, KC-034). A projected document is marked as partial wherever it is shown, and editing it MUST first read the whole document. | M2 | C, UI |
| FS-046 | A query MUST be runnable as a collection-group query over all collections with a given ID (KC-034). Its results show each document's full path. | M2 | C, UI |
| FS-047 | The user MUST be able to run, on demand, one to five aggregations of a query in one request (KC-460), each a count, a sum or an average of a field, with the results labeled by function and field. A sum is shown as the integer or the double the server returned (KC-462), and an average as a double, or as null when no value was numeric (KC-463). The result states which documents it covers: when aggregations on several fields are combined, or the query orders by a field, only documents that hold each of those fields (KC-530). A sixth aggregation is refused before sending, as FS-048 refuses a query. | M2 | C, UI |
| FS-048 | Before sending, FireCraft MUST check every limit of KC-034 and KC-492: at most 30 values for `in` and `array-contains-any` and at most 10 for `not-in`; at most 30 disjunctions in disjunctive normal form; at most one `array-contains` in a disjunction, and not together with `array-contains-any` in it; no `not-in` together with `!=`, `in`, `array-contains-any` or OR; at most one `not-in` or `!=`, IS_NOT_NULL and IS_NOT_NAN counting as `!=`; range or inequality conditions on at most 10 fields; and conditions plus orders plus the depth of the parent (1 for a subcollection) at most 100 in disjunctive normal form. On a Standard database, or one whose edition is not known, a violation is refused as `InvalidInput` with the code `firestore.query_invalid`, naming the condition and the rule, and the query is not sent. Google gives these as Standard-edition limits (KC-492), so on an Enterprise database a violation is shown as a warning that names the rule, and the user may send the query. | M2 | U, UI |
| FS-049 | The conversion to disjunctive normal form used by FS-048 MUST be property-tested for equivalence with the original filter. | M2 | P |
| FS-050 | The query MUST be viewable and editable as JSON in the query JSON of FS-303, whose `structuredQuery` is the structured-query form of the REST API (KC-034, KC-035). Changes in either the builder or the JSON appear in the other; JSON the builder cannot show stays editable as JSON with a note saying why. | M2 | U, UI |
| FS-051 | When a query sent to a real database is refused in a category other than `Auth`, `Permission`, `Quota`, `Network` and `Cancelled`, FireCraft MUST show the error's category (ARC-050) and the server's message as inert text (SEC-030), and beside them a section **Index this query may need** that lists, derived from the query itself, the collection or collection group and each field with its direction or array setting in the order of FS-209, with an action that copies this text. The section says that on a Standard database a query that needs a missing composite index is refused with a message that carries a link to create it (KC-474), and that FireCraft derived the list from the query. A link in the message opens only through SEC-032; creating the index from FireCraft arrives in M7 (FS-232). | M2 | U, C, UI |
| FS-052 | A running query MUST be cancellable (ARC-037), and its results MUST appear as the response stream is parsed (KC-033, ARC-036). The stream may end with an error after some documents (KC-468): the documents received stay shown, and the view says that the result is incomplete, with the error (UX-161). | M2 | C, UI |
| FS-053 | A **local filter** MUST filter, sort and search the rows already loaded, without a request and without an index, with the conditions of FS-040 and a text search over the displayed values. In it a range condition matches only values of the type of its operand, integers and doubles counting as one type, as the emulator's range filters do (KC-545). It MUST be labeled "Loaded rows only", say that the server's result may differ, show "N of M loaded rows", and follow UX-103 and UX-108. When the local filter uses only conditions of FS-040 and, added to the query, passes FS-048, FireCraft offers **Run on server**, which adds them to the query in the builder and runs it. | M2 | UI |
| FS-054 | Field paths in the builder MUST be completed from the fields of loaded documents. Completion uses local data only. | M2 | UI |
| FS-055 | **Query history** MUST record each query run by `firestore.documents.query` and `firestore.documents.aggregate` in `query_history` (spec 004): its connection, database and time, its query JSON (FS-303) and the parameter values given, but no results (SEC-091). A run whose query and values equal those of the newest entry of its connection and database updates that entry's time instead of adding one. What is kept and for how long is LOC-032's (`retention.query_history_items`, `retention.query_history_days`). The history is clearable per connection and in full (`firestore.history.clear`), and an entry is kept beyond its retention by saving it as a query (FS-056). | M2 | U, UI |
| FS-056 | A query MUST be savable under a name, unique among the saved queries of its scope, in `saved_queries` (spec 004): its ID (a UUID version 4, LOC-045), name, scope, target and query JSON (FS-303). Its scope is one connection, a chosen set of databases across connections (FS-212), or all connections, where it runs on the database of the tab it is run in. Its target is a collection pattern, the resource pattern of spec 006, section 8, in which a segment in braces (`users/{uid}/orders`) matches exactly one document ID, or a collection group. Saved queries appear in the navigator and the command palette (UX-025, UX-316). | M2 | UI, U |
| FS-057 | A saved query MAY declare typed parameters (`$since`, `$status`). Running it MUST ask for each value with the typed editor of its type, and wildcard segments of its pattern are asked for the same way. A condition value marked "ask when run" (FS-208) is such a parameter. | M2 | UI, U |
| FS-058 | Saved queries MUST be exportable and importable as a settings file that holds only the `savedQueries` section (LOC-045), whose shape the settings file's JSON Schema fixes (LOC-071). It contains no credentials and is validated before it is applied (SEC-065). On import a scope entry is matched to the connection with the same ID, or else to one with the same project ID and destination class (SEC-054); an entry with no match is kept and shown unresolved (FS-212), and the import summary counts such entries. | M2 | U |
| FS-206 | The builder MUST offer **starts with** on strings and **between** (an inclusive range) as conveniences that it expands into two range conditions on the same field, and the JSON form (FS-050) shows the expansion. Strings are ordered by their UTF-8 bytes (KC-489), so starts with `p` MUST expand into `>= p` and `< s(p)`, where `s(p)` is `p` with its last code point below U+10FFFF replaced by the next code point that is not a surrogate and the code points after it dropped; when `p` is empty or holds only U+10FFFF, only `>= p` is sent. `s` MUST be property-tested. | M2 | U, P, UI |
| FS-207 | The user MUST be able to set start-at, start-after, end-at and end-before cursors (KC-034) by entering a value for each order field, or from a document's context menu ("start after this document"). A cursor that holds the document name is sent as FS-044 says. The view shows the active cursors. | M2 | C, UI |
| FS-208 | Any condition value MUST be markable as "ask when run", which makes it a typed parameter of the query (FS-057); for each such condition the user chooses whether an empty answer is an error or drops the condition. Running such a query from the builder, the history or a saved query asks for the values first. | M2 | U, UI |
| FS-209 | For a query with inequality conditions on a Standard database, the builder MUST show the order the server applies (KC-111): the user's orders, then each field with an inequality condition that they do not name, in lexicographic order of the field name, then the document name, the added fields in the direction of the last order or ascending when there is none. On an Enterprise database it MUST say that the order is not stable unless the query orders by the document name, and offer to add that order (KC-111). | M2 | U, C, UI |
| FS-210 | The user MUST be able to paste a query as FireCraft's query JSON (FS-303), as a REST `structuredQuery` alone, or inside a `runQuery` body with its `parent`. FireCraft parses it locally, reports each part it cannot represent, refuses text above 1 MiB or nested deeper than 64 (SEC-061), and opens the result in the builder. A Firebase console address is not accepted in M2, and the refusal says so (FS-304). | M2 | U, UI |
| FS-211 | The user MUST be able to run one query against up to 20 targets at once: collection paths, collection groups, databases of one connection, and databases of different connections. Each target is validated on its own (FS-048, with its own edition) and run separately, within its connection's request bound (ARC-044). Results appear in one query-result tab (FS-300) in one table with a pinned Target column naming the connection with its environment tag, the database and the path; each target is paged on its own, and the view states for each how many documents are loaded and whether more may exist (UX-161). A target that fails, for example for a missing index (FS-051) or `Permission`, shows its error in its own line of a summary and does not stop the others (PRD-014). Such results are read-only, and each row offers **Open in tab** to edit its document. Cancelling stops every target (ARC-037), and each target's reads are counted for its own connection (FS-140). | M2 | C, UI |
| FS-212 | A saved query whose scope is a set of databases (FS-056) MUST hold each of them by connection ID, project ID and database ID. Running it on a target outside its scope MUST be refused as `InvalidInput` with `firestore.query_out_of_scope`, naming the scope. A scope entry whose connection no longer exists, or that an import could not match (FS-058), is shown as unresolved and is skipped when the query runs, with the reason. | M2 | U, UI |
| FS-213 | Saved queries whose scope and target match the open collection MUST be shown as chips above its results, at most 8, the rest in a menu named **More**: a click runs one, asking for its parameters first (FS-057), a pencil edits it, and a chip that cannot run there is disabled with the reason (UX-083): its connection is not ready (CON-053), or the query breaks a limit of this database's edition (FS-048). **Save current query** saves the active query in one step under the name of the collection ID followed by the date and time, which the user can change at once. | M2 | UI |
| FS-214 | The user MUST be able to save the current query to a `.json` file in the query JSON of FS-303, and open one from such a file; a file is refused above 1 MiB or nested deeper than 64 (SEC-061), and is validated against the format's schema before it replaces the current query. On the web the file is saved by download and opened with the browser's picker. Copying and pasting a query through the clipboard is held by UX-343. | M2 | U, UI |
| FS-215 | A query MUST be shareable as a FireCraft link that opens it in the builder of the receiver's matching connection. The link holds no credentials and no result data. | M9 | U, E |
| FS-303 | FireCraft's **query JSON** MUST be one JSON object with the members `firecraft` (`"query"`), `formatVersion` (1), `database` (a database ID, or absent for the database of the tab it is used in), `parent` (the path relative to the database of the document under which the query runs, empty for the database root, with wildcard segments as FS-056 writes them), `structuredQuery` (the REST form, KC-034, KC-035, KC-496) and, when the query has any, `parameters` (each with its name, its type from KC-035 and whether an empty answer is an error or drops its condition: FS-057, FS-208). A parameter stands in `structuredQuery` in place of a value as `{"$parameter": "<name>"}`. It is the one form of a query in a file (FS-214), on the clipboard (UX-343), in the JSON view (FS-050), in the history (FS-055) and in saved queries (FS-056). Its shape MUST be fixed by a JSON Schema kept at `docs/formats/query-v1.schema.json`, generated from the code and reviewed as a format users rely on (REL-005). A reader MUST refuse a newer version with a clear message, read every older one, and refuse text above 1 MiB or nested deeper than 64 (SEC-061). | M2 | U, P |
| FS-304 | The user MUST be able to paste a Firebase console or Google Cloud console address of a collection, a document or a query into Go to path (UX-026) and the query builder, parsed locally and never fetched, once the forms of KC-113 have been recorded by hand. Parts the address carries that FireCraft cannot represent are reported as FS-210 says. | M7 | U, UI |
| FS-305 | The builder MUST offer the document ID as a field for conditions, orders and cursors, entered as an ID and sent as a `referenceValue` holding the full name of the document under the query's collection (`projects/{p}/databases/{d}/documents/{path}`), never as a string, which is refused (KC-034, KC-544). An order on the document ID descending with no order before it is sent as the user built it, and FireCraft does not refuse it before sending. When an emulator connection answers it with 400 FAILED_PRECONDITION whose message holds "descending key scans" (KC-544, KC-565), the error shown says that the emulator does not serve a descending order on the document ID alone and that adding an order on a field before it works (KC-562). Whether a real database serves it is FQ-25's. | M2 | C, UI |

## 6. Reading and editing documents

Every edit is a field-level update conditional on the document being unchanged since it was read,
unless the user deliberately chooses otherwise. All edits go through the safety policy and the
activity log (SEC-050 to SEC-057, JOB-120). A failed precondition is recognised by reading the
document again, not by the answer's status alone, because the statuses of a failed precondition
are settled for the emulator (KC-541, KC-570) but not yet for a real database (FQ-7).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-080 | **Create** MUST offer a generated ID of 20 characters drawn uniformly from `A`–`Z`, `a`–`z` and `0`–`9`, by rejection sampling of bytes from the `Random` port, or a custom ID validated before sending against KC-517 (not empty, at most 1,500 bytes of UTF-8, no `/`, not `.` or `..`, not matching `__.*__`). A document may be created with no fields. Create MUST NOT overwrite an existing document: it is sent as FS-087 says, as one `update` write in a `commit` with `currentDocument.exists` false and no `updateMask` (KC-476, KC-477). When it is refused, FireCraft reads the document once; if it exists, the dialog shows `Conflict` with the code `firestore.document_exists`, keeps what the user entered and offers to open the existing document. The emulator answers such a create with 409 ALREADY_EXISTS and leaves the document unchanged (KC-541, KC-570); the read stays, because a real database's answer is not settled (FQ-7). | M2 | U, C |
| FS-081 | There MUST be a typed editor (UX-113) for every value type in KC-035: null; boolean; integer, from −2⁶³ to 2⁶³−1; double, NaN and both infinities included; timestamp, at microsecond precision from 0001-01-01T00:00:00Z to 9999-12-31T23:59:59.999999Z (KC-483), entered in any time zone and stored in UTC; string; bytes, as base64 or hex or loaded from a file; reference, a document path whose segments each pass FS-080's rules, in this database or, by an explicit choice, another database of the same project; geopoint, with latitude from −90 to 90 and longitude from −180 to 180 (KC-483); array, whose elements can be added at any position, removed and reordered; and map. A string or bytes value above the value size of the database's edition (KC-486, KC-518) is refused. A value outside its range is refused as `InvalidInput` with `firestore.value_out_of_range`, naming the range, and nothing is sent. Vectors follow FS-094. | M2 | U, UI |
| FS-082 | Integer and double MUST be distinct, explicit choices. Typing `42` into a double keeps a double; FireCraft never changes a value's numeric type as a side effect of editing. | M2 | U, UI |
| FS-083 | On a Standard database the editor MUST NOT allow an array directly inside an array (KC-035, KC-486); on an Enterprise database it allows one. On every edition it MUST NOT allow nesting deeper than 20 levels, each map or array adding one level, a top-level field's map or array being level 1 (KC-487). At the limit the actions that would add a level are disabled with the reason (UX-083). | M2 | U |
| FS-084 | The user MUST be able to add, remove and rename a field at any depth of maps, and add, remove and reorder the elements of an array (sent as FS-087 says). A rename removes the old field and sets the new one in a single update; renaming onto a name that exists in the same map is refused unless the user confirms replacing that field. Every field name KC-482 allows MUST be written in field paths with the quoting of KC-480, inside a quoted segment a backslash written as two backslashes and a backtick as a backslash and a backtick, never a backslash before any other character, which the emulator accepts but reads as naming neither field (KC-542); a property test round-trips arbitrary names through a path and back. Removing or renaming a field is `destructive` (`firestore.documents.update`, section 9), and the difference shown before saving (FS-086) is its single-item confirmation (SEC-052). | M2 | C, UI |
| FS-085 | Changing a field's type MUST be a separate action (UX-113) that shows the converted value first. Conversions are offered as follows. Exact: integer to double within ±2⁵³; double to integer when the double is whole and within the 64-bit range; any value but a map or array to string, written as FS-024 shows it; a map or array to string as Typed JSON; a string to another type when the text parses exactly with that type's editor (to a map or array, as Typed JSON); string to bytes as UTF-8, and bytes to string when they are valid UTF-8. Lossy, and applied only after the user confirms the loss: any value to null; integer to double beyond ±2⁵³; a double with a fraction to integer, truncated toward zero. Refused with the reason: a string that does not parse, bytes that are not UTF-8, NaN, an infinity or an out-of-range double to integer. No other conversion is offered. | M2 | U, UI |
| FS-086 | The user MUST be able to edit a whole document's fields as Typed JSON (JOB-040), validated as they type (UX-112); its path and times are shown and cannot be edited. A projected document is read whole first (FS-045). A change to a value FS-094 keeps read-only is refused as a validation error that says why. Saving shows the difference from the document as read (UX-114) and sends only the changed and removed fields (FS-087). | M2 | U, UI, C |
| FS-087 | Every edit MUST be sent as a `commit` holding one `update` write whose `updateMask` lists only the changed field paths, quoted as KC-480 and FS-084 say, leaving all other fields untouched (KC-030, KC-477, KC-571): a changed key inside a map is listed by its full path (`a.b`); a quoted path (`` `a.b` ``) names the one field whose name holds the dot (KC-572); any change inside an array lists the array field and sends the whole array; a removed field is listed in the mask and absent from the body. Its precondition is in the write's `currentDocument` (FS-088). Every single-document change is sent this way, as one write in a `commit` with its precondition in `currentDocument`, never as `documents.patch` or `documents.delete` with the precondition in the address: a create (FS-080) is an `update` write with `currentDocument.exists` false and no mask, a delete (FS-091) a `delete` write with `currentDocument.updateTime`, and the choices of FS-088's dialog are sent the same way. The reason is that the emulator reads a time written in a request's address as 0 and so refuses every update-time precondition sent there (KC-546), and one form then serves the emulator, a real database (KC-476) and the commits of several documents (JOB-261, FS-217, FS-218). The document's new update time is the `updateTime` of the write result (KC-571); after a save that succeeded no read follows, unless the write held a value the server computes (FS-205). A save ends as saved, or as failed with its category (ARC-050): `Conflict` and `NotFound` as FS-088 says, `InvalidInput` (FS-093), `Permission`, or `Quota` and `Network` after the retries that ARC-053 allows. | M2 | C |
| FS-088 | Every edit MUST by default carry the precondition `currentDocument.updateTime` set to the update time read, in its write of FS-087 (KC-476, SEC-057); the emulator refuses a stale one with 400 FAILED_PRECONDITION and changes nothing (KC-571). When the update is refused, FireCraft reads the document once (FS-140) and, if its update time differs from the one read or it no longer exists, shows both versions (UX-114) and offers: apply my changes to the new version, field by field, listing each field that both sides changed for the user to choose per field; overwrite with mine, sent with the new update time as its precondition; or discard mine. When the document was deleted meanwhile, the choices are to recreate it with my version, sent with `currentDocument.exists=false`, or to discard mine. An edit without a precondition is offered only from this dialog. A refusal after which the document is unchanged is shown as the error it is. | M2 | C, UI |
| FS-089 | A reference value MUST be followable: within the same database it opens its target (UX-020); in another database of the same project it opens that database; otherwise it shows the full name and does not switch connection. A missing target shows `NotFound`. | M2 | UI, C |
| FS-090 | **Duplicate** MUST create a copy of a document's fields, read again when the user duplicates it (FS-140), under a generated or custom ID in the same collection, created as FS-080 says and never overwriting. Until M3 its subcollections are not copied, and the dialog says so when the document has any (FS-005); from M3 duplicating with nested data runs as a transfer (JOB-080). | M2 | C, UI |
| FS-091 | **Delete** MUST first check for subcollections with one `listCollectionIds` request of page size 1 (FS-005, counted as FS-140 says), and send the delete as FS-087 says, one `delete` write in a `commit` with the precondition `currentDocument.updateTime` of the version read (FS-088). The single-item confirmation applies (UX-162, SEC-052) whether or not the document has subcollections; when it has, until M3 only the document itself can be deleted, and the confirmation says that its subcollections stay and are then reachable only by their path (FS-007). Deleting the subcollections too follows JOB-093 from M3. | M2 | C, UI |
| FS-092 | The user MUST be able to copy a document's path, its ID, the document as Typed JSON or as plain JSON (labeled lossy), and a single field value, through UX-105 and SEC-033. | M2 | UI |
| FS-093 | Before sending a write FireCraft MUST validate, with the limits of the database's edition (KC-040; Standard when it is not known, FS-004): document size computed as FS-028 says, against 1 MiB on Standard and 16 MiB on Enterprise (KC-036, KC-486); string and bytes values against 1,048,487 bytes on Standard and 16 MiB minus 89 bytes on Enterprise (KC-518); nesting (FS-083); field names and field paths of at most 1,500 bytes (KC-480, KC-482); document and collection IDs (KC-517); and, for one commit (JOB-261), the sum of the computed sizes of the documents it writes against 8 MiB on Standard, leaving a margin under the 10 MiB that a commit may change counted with its index entries, which a client cannot compute (KC-031, KC-516), and against 16 MiB on Enterprise, under its 18 MiB request size. A violation is refused as `InvalidInput` with `firestore.write_invalid`, naming the field path and the rule, and nothing is sent. Index entry limits (KC-519) are not checked; a write the server refuses for them is shown with its answer. | M2 | U |
| FS-094 | A value FireCraft does not edit MUST be preserved unchanged by every edit of other fields, by Duplicate and by undo: a vector (FS-025), and any other map value that holds a key matching `__.*__`, which Firestore reserves (KC-482). The form editor shows such a value read-only and says why, and the JSON editor refuses a change to it (FS-086). Editing a vector's value arrives in M8 (FS-196). | M2 | C, UI |
| FS-095 | Cells of scalar values MUST be editable in place in the table (UX-105) under the same rules as the inspector. | M2 | UI |
| FS-216 | The user MUST be able to delete the selected documents in one command, `firestore.documents.delete_selected`, which names each of them and sends one atomic commit (JOB-261), each delete with the precondition `currentDocument.updateTime` of the version read. It is confirmed once with the count (UX-162; on a Production connection by typing the project ID, SEC-052), and the confirmation says that subcollections of these documents, if they have any, are not deleted and stay reachable by their paths. FireCraft does not check each document for subcollections first. When the commit is refused, nothing is deleted, and FireCraft reads the documents again with one `batchGet` (FS-140) to name those that changed since they were read. Undo is one commit as JOB-132 says. Larger selections and deletion by query are jobs from M3 (JOB-251). | M2 | C, UI |
| FS-217 | Renaming a document from the document view MUST, when the document and its nested data fit in one atomic commit (KC-031), move them in one commit that requires the new path not to exist and every source to be unchanged since read; otherwise it runs as the move of FS-121. Before either, FireCraft MUST show the number of documents, reads and writes, and state that create times change and references elsewhere are not updated. | M3 | C, E, UI |
| FS-218 | From a column header or a selection, the user MUST be able to add a field with a typed value, rename a field, or remove a field, at a top-level or nested path, in the loaded or selected documents, as one command, `firestore.documents.update_many`, which names each document and its changes and sends one atomic commit (JOB-261), each write with the precondition of FS-088. A preview shows the changes (UX-114). Documents that lack the field (rename, remove), already have it (add, unless the user chose to overwrite) or already have the new name (rename) are skipped and counted, and the result states how many documents changed and how many were skipped (PRD-014). Adding a field is a `write`, confirmed by count on a Production connection above SEC-052's threshold; renaming or removing is `destructive`, and on a Production connection more than one document needs the project ID typed (SEC-052). The same command applies a paste of different values into several documents (UX-206). Undo is one commit as JOB-132 says. | M2 | C, UI |
| FS-219 | The user MUST be able to add a collection, at the root or under a document, by naming it and creating its first document (FS-080). The collection ID is validated against KC-517 before sending. The dialog says that a collection exists only while it holds a document. | M2 | C, UI |
| FS-220 | The Typed JSON editor MUST offer completion snippets for every Typed JSON marker (JOB-040) and show, without any request, an inline hint for each timestamp in the display time zone and for each reference's database and path. | M2 | UI |
| FS-221 | In the document editor the user MUST be able to save the document to a Typed JSON file that holds its envelope with the header of JOB-041, and load such a file into the editor. A file is refused above the document size limit of the database's edition or nested deeper than 64 (SEC-061); a path or times in the file are shown and ignored. A loaded file changes nothing remotely until the user saves, which follows FS-086. On the web the file is saved by download and opened with the browser's picker. | M2 | U, UI |
| FS-302 | After FireCraft creates, changes or deletes documents (`firestore.documents.create`, `.update`, `.duplicate`, `.delete`, `.delete_selected`, `.update_many`), it MUST offer **Undo** in the toast that reports the change, which is always shown (UX-163, UX-353), in the change's entry of the Activity view (JOB-121), and in the command palette as **Undo last change**, each running `activity.undo` on that entry (JOB-132 to JOB-134). Each such change follows the order of SEC-055, reading first what its undo needs (JOB-130). When capture is off (JOB-136), or the change is above the capture limit (JOB-130), the toast says that it cannot be undone and why, and offers no Undo. | M2 | UI, E |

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
tooltip says it is an estimate and why. On Standard edition the counts below are exact except where
a row marks them; Enterprise edition bills units of data processed, which no count of documents
can express (KC-506).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-140 | The meter MUST count, per connection, database, tab (PRD-050), path and source (PRD-052), the reads FireCraft caused: one for each document returned by get, batchGet, list or runQuery, projected documents and documents received before a cancellation included; one for each document skipped by an offset, taken from `skippedResults`: on a real database the sum of its values over the messages of the answer (KC-112), on an emulator connection the largest value in the answer, because the emulator repeats the whole offset on every message but the last (KC-533), and never more than the offset that was sent; one for a query that returned no document (KC-501); and one for each `listCollectionIds` request, whatever it returned (KC-502). A query with more than one range field, the document name always counting as one, is also billed one read for each 1,000 index entries it read (KC-500), which FireCraft cannot see, so its figure is marked `~` as at least the count shown. Reads made by a conflict check (FS-088), a subcollection check (FS-091), undo (SEC-055) and a peek (UX-312) are counted like any other. The counts are kept in `usage_history` (PRD-051). On an Enterprise database the meter shows the same counts as operations, marked `~`, and says that Google bills that edition in read and write units, which arrive with PRD-054 (KC-506). | M2 | U, C |
| FS-141 | The meter MUST count one write for each document created or updated and one delete for each document deleted, as confirmed by the response, a write that changed nothing and a delete of a document that did not exist included (KC-503); the writes of one commit (JOB-261) are counted when it succeeds. A write refused by a precondition or an error is counted separately as failed and not added to the totals, and its tooltip says that Google does not document whether such a write is billed. A write whose outcome is settled by reading (JOB-260) is counted by its settled outcome. | M2 | U, C |
| FS-142 | An aggregation MUST be counted as one request and shown as an estimate marked `~`: one read for each 1,000 documents a count returned, at least one, and one read for a sum or an average, because Google bills the index entries an aggregation reads (KC-193), which FireCraft cannot see. A get or batchGet entry for a missing document, and an entry returned only because of `showMissing` (FS-008), are counted as `~1` read each, because Google does not document whether they are billed (FQ-4). | M2 | U, UI |
| FS-143 | Plans and confirmations (JOB-006, JOB-102) MUST estimate operations with the same rules, so that a plan's estimate and the meter after the run can be compared. | M3 | U |
| FS-144 | Counts for an emulator connection MUST be shown in the same way, labeled "Emulator requests, not billed" (UX-005), and kept apart from the counts of real projects in the usage history (PRD-051). | M2 | UI |

## 9. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-160 | The commands below MUST be registered, each from the stage in its From column, with the effect, the rule by which an invocation's effect is computed, the execution and the undo shown (ARC-030, ARC-032, JOB-137); a requirement due in M2 needs only the commands whose From is M2. Every Firestore interface action MUST map, in the headless-parity table (ARC-034), to one of them or be marked interface-only with a reason given after the table. | M2 | U, R |
| FS-161 | The confirmation of a command that is not undoable, not undoable at its size (JOB-130), or not undoable because capture is off (JOB-136), MUST say so and say what cannot be restored. | M2 | UI |

| Command | Effect | Runs as | Undo | From |
| --- | --- | --- | --- | --- |
| `firestore.databases.list` | read; writes the database IDs to `known_names` | call | — | M2 |
| `firestore.collections.list` | read; writes the collection paths to `known_names` | call | — | M2 |
| `firestore.documents.list` | read | call | — | M2 |
| `firestore.documents.get` | read | call | — | M2 |
| `firestore.documents.query` | read; records the run in `query_history` (FS-055) | call | — | M2 |
| `firestore.documents.aggregate` | read; records the run in `query_history` (FS-055) | call | — | M2 |
| `firestore.documents.create` | write | call | Deletes the document if unchanged (JOB-133) | M2 |
| `firestore.documents.update` | destructive; computed `write` when its mask names no field absent from its body, that is, when it removes and renames no field (FS-084, FS-087) | call | Restores the previous values of the changed fields (JOB-133) | M2 |
| `firestore.documents.duplicate` | write | call | Deletes the copy if unchanged | M2 |
| `firestore.documents.delete` | destructive | call | Recreates the document with its ID and fields; create time is not restored | M2 |
| `firestore.documents.delete_selected` | destructive | call over at most 500 named documents in one commit (JOB-261, FS-216) | Recreates every document in one commit, each on condition that it does not exist (JOB-132) | M2 |
| `firestore.documents.update_many` | destructive; computed `write` when no document's change removes or renames a field and no value is pasted over an existing one (UX-206) | call over at most 500 named documents in one commit (JOB-261, FS-218, UX-206) | Restores the previous values of the changed fields in one commit, each on condition that its document is unchanged since (JOB-132) | M2 |
| `firestore.documents.delete_recursive` | destructive | job | As delete, for each captured document within the capture limit (JOB-130); otherwise not undoable | M3 |
| `firestore.documents.delete_many` | destructive | job | Recreates each deleted document within the capture limit. Scope: a selection or a query (JOB-251) | M3 |
| `firestore.documents.copy` | destructive; computed `write` when its conflict choice overwrites nothing (skip or fail) | job | Deletes the copies that are unchanged; overwritten documents are restored within the capture limit | M3 |
| `firestore.documents.move` | destructive | job | Recreates the sources and deletes unchanged copies, within the capture limit | M3 |
| `firestore.collections.copy` | destructive; computed as for `documents.copy` | job | As `documents.copy` | M3 |
| `firestore.collections.move` | destructive | job | As `documents.move`; also used for rename | M3 |
| `firestore.collections.delete` | destructive | job | As `delete_recursive` | M3 |
| `firestore.fields.bulk_update` | destructive; computed `write` when it only adds a field | job, over whole collections, collection groups and query results (FS-123) | Restores previous values of the changed fields within the capture limit | M3 |
| `firestore.documents.rename` | destructive | call (one atomic commit, FS-217); larger trees use `firestore.documents.move` | Renames back if the new documents are unchanged | M3 |
| `firestore.data.export` | read | job | — (writes only a local file) | M3 |
| `firestore.data.import` | destructive; computed `write` when its conflict choice is skip or fail, so that it neither overwrites nor merges | job | Deletes created documents and restores overwritten or merged ones within the capture limit | M3 |
| `firestore.data.transfer` | destructive; computed as for `data.import`, at the destination | job | As import, at the destination | M3 |
| `firestore.data.backup` | read | job | — | M3 |
| `firestore.data.restore` | destructive; computed as for `data.import` | job | As import | M3 |
| `firestore.queries.save` | local | call | Not logged; the saved query can be edited or deleted | M2 |
| `firestore.queries.delete` | local, confirm required | call | Not logged; not restorable | M2 |
| `firestore.history.clear` | local, confirm required | call | Not logged; not restorable | M2 |
| `firestore.queries.list` / `firestore.history.list` | local | call | — | M2 |
| `firestore.queries.export` / `firestore.queries.import` | local | call | Import: the imported queries can be deleted | M2 |
| `firestore.queries.run_many` | read; records the run in `query_history` | call | — (FS-211) | M2 |
| `firestore.documents.explain` | read; analyze runs the query | call | — (FS-245, FS-246) | M7 |
| `firestore.query_insights.export` | read | call | — (writes only a local file; FS-247) | M7 |
| `firestore.documents.watch` | read | call that streams until stopped | — (FS-250 to FS-252) | M7 |
| `firestore.documents.history` | read | call | — (FS-258) | M7 |
| `firestore.documents.restore` | destructive | call | Restores the version that was current before the restore (FS-260) | M7 |
| `firestore.documents.restore_bulk` | destructive | job | As `restore`, per document within the capture limit (FS-261) | M7 |
| `firestore.indexes.list` | read | call | — (FS-230) | M7 |
| `firestore.indexes.create` | write | job that follows the long-running operation | Deletes the index (FS-231, FS-232, FS-236) | M7 |
| `firestore.indexes.recreate` | destructive | job | Not undoable once the old index is deleted; the plan says so (FS-233) | M7 |
| `firestore.indexes.delete` | destructive | call | Recreates the index from the logged definition; it must build again (FS-233) | M7 |
| `firestore.indexes.compare` | read | call | — (FS-236) | M7 |
| `firestore.indexes.export` | read | call | — (writes only a local file; FS-237) | M7 |
| `firestore.field_indexes.update` | destructive; computed `write` when it turns no indexing off | call | Restores the previous field configuration (FS-234) | M7 |
| `firestore.ttl_policies.update` | destructive; computed `write` when it removes a policy | call | Removes or restores the policy; documents Google already deleted are not restored (FS-235) | M7 |
| `firestore.index_review.run` | read | call | — (FS-239, FS-240) | M7 |
| `firestore.index_review.mark_reviewed` | local | call | Not logged; a finding can be unmarked (FS-241) | M7 |
| `firestore.index_review.export` | local | call | — (writes only a local file; FS-242) | M7 |
| `firestore.databases.create` | write | job that follows the long-running operation | Not undoable: FireCraft does not delete databases; the confirmation says so (FS-265) | M7 |
| `firestore.databases.clone` | write | job that follows the long-running operation | Not undoable: FireCraft does not delete databases; the confirmation says so (FS-266) | M7 |
| `firestore.apis.enable` | write | call | Not undoable: FireCraft does not turn APIs off; the confirmation says so (FS-268) | M7 |
| `firestore.rules.list` | read | call | — (FS-270, FS-271) | M7 |
| `firestore.rules.get` | read | call | — (FS-270, FS-272) | M7 |
| `firestore.rules.check` | read | call | — (FS-273) | M7 |
| `firestore.pipelines.execute` | read | call | — (FS-275 to FS-284) | M8 |
| `firestore.pipelines.explain` | read | call | — (FS-285) | M8 |
| `firestore.schema.analyze` | read | call | — (FS-291) | M8 |
| `firestore.schema.validate` | read; computed `local` when only loaded documents are checked | call | — (FS-293) | M8 |
| `firestore.schema.save` / `firestore.schema.delete` | local | call | Not logged; a kept analysis or attached schema can be replaced or deleted (FS-291, FS-293) | M8 |

The Effect column gives the effect each command declares, which is the strongest any invocation
can have, and where an invocation can be weaker, the rule by which the engine computes its effect
from its parameters alone before any request is sent (ARC-032); the safety policy judges the
computed effect. A note after the effect, such as "writes to `known_names`", names what a read
command also keeps in the store. Each command runs one way: where a change of a few named
documents is a call in M2 and a larger change a job in M3, they are two commands. Undo of every
command of M2 is run by `activity.undo` (FS-302).

These actions are interface-only (ARC-034), because they change only what is shown, what the
clipboard holds or a file the user chose: switching views, sorting and filtering loaded rows
(FS-053), building and editing a query in the builder or as JSON, copying a value, path, document
or query to the clipboard (FS-092, UX-343), parsing a pasted query (FS-210), saving a query or a
document to a file and loading one into the editor (FS-214, FS-221), following a reference within
what is open (FS-089), and, from their stages, drawing and copying a chart, the map view,
generating code, type definitions or a JSON Schema from data already read, comparing documents
already read, parsing a pasted index link, and saving a chart or a generated file. A peek is
interface-only but for its read, which is `firestore.documents.get` (UX-312).

From M7, `firestore.documents.get`, `firestore.documents.list`, `firestore.documents.query` and
`firestore.documents.aggregate` take an optional `read_time` parameter (FS-257); a read at a past
time is still a `read`.

Create and update times are set by the server, so no undo restores them; JOB-137 requires this to
be stated in the delete confirmation.

## 10. Platform and emulator differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| FS-170 | Every Firestore feature due in M2 MUST work on desktop and on the web. The browser test runs the acceptance scenarios A1 to A9 and A11 against the emulator (KC-318), and on a real project the web build relies on Firestore's answer to the preflight of `POST`, the method of every write of M2 (FS-087), with the header `x-goog-user-project` (KC-497). The only differences are those the capability matrix (ARC-046) records: on the web files are saved by download and opened with the browser's picker; from M3, streamed export (web per the matrix) and jobs that run only while the tab is open (JOB-011); from M7, live updates (desktop listens, web polls; KC-032, FS-250). | M2 | W, E |
| FS-171 | The limits of each edition are held by FS-093, and MUST be applied as that row says. | M2 | U |
| FS-172 | On an emulator connection the status bar MUST state that Security Rules are not applied to this access (UX-005), because FireCraft uses the emulator's admin token there, as CON-032 says (KC-020). | M2 | C, UI |
| FS-173 | On an emulator connection, when listing databases fails, as it always does because the emulator does not serve that listing (KC-526), FireCraft MUST offer `(default)`, the databases added to the connection by hand (CON-104), and a database ID typed and checked as FS-004 says, and MUST warn that the emulator creates a database for any ID it is sent (KC-321), so that a mistyped ID opens an empty database. | M2 | C, UI |
| FS-174 | On an emulator connection the query builder MUST state beside **Run** that index requirements are not checked by the emulator (KC-523), and FS-051's section is not shown. | M2 | UI |
| FS-175 | That emulator-only operations which wipe or change the emulator's state (KC-021, KC-524) are not offered as commands is held by SEC-060, and MUST be met as that row says. | M2 | U |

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
Scenarios A1 to A9 and A11 are due in M2 and A10 in M3.

**A1 · Nested data with a missing parent.** Given `users/u1/sessions/s1` exists and `users/u1`
does not, when the user expands `users` and goes to path `users/u1`, then the view says there is
no document at this path, lists `sessions`, and opening it shows `s1`.
Proves FS-005, FS-006, FS-007.

**A2 · Paging and counting.** Given `orders` holds 120 documents and the page size is 50, when the
user opens it, then 50 are shown with "more may exist" and no count request was sent; when they
choose Load more, then 100 rows are shown; when they choose Previous, then the first 50 are shown
again and no request was sent; when they choose Count, then the count 120 is shown with its time,
and the meter shows 100 reads and `~1` read for the count, labeled as emulator requests.
Proves FS-009, FS-010, FS-044, FS-140, FS-142, FS-144.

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
the user then saves an edit, then the save is refused, FireCraft reads `o1` again, both versions
are shown, and choosing "apply my changes to the new version" keeps the harness's change and the
user's.
Proves FS-088.

**A7 · Delete and undo.** Given `orders/o2` with no subcollections, when the user deletes it and
chooses Undo in the toast, then `o2` exists again with the same ID and fields, and the activity
log shows both operations.
Proves FS-091, FS-160, FS-302.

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

**A11 · Several documents in one commit.** Given `orders/o3`, `orders/o4` and `orders/o5` loaded
and selected, when the harness changes `o4` and the user deletes the selection, then the deletion
is refused, all three documents still exist, and the message names `o4`; when the user selects
them again after a refresh and deletes them, then none exists, and Undo in the toast recreates all
three in one commit.
Proves FS-216, FS-302.

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| FQ-1 | Answered 2026-12-21: `runAggregationQuery` takes one to five aggregations, each a count, a sum or an average, and the register gives how sum and average treat non-numeric, mixed and missing values and which documents a combined aggregation covers (KC-193, KC-460, KC-461, KC-462, KC-463, KC-530); FS-047 uses them. The emulator runs them as the register describes, at most five, and refuses a sixth (KC-528, KC-534 to KC-537; [emulator experiments](../research/firestore-emulator-experiments.md)), so the contract tests of FS-010 and FS-047 run against it. | M2 |
| FQ-2 | Knowledge check needed (KC-475, KC-113, both still unsettled): the status and body of the answer to a query that needs a missing index, and the form of its link. That a Standard database answers with a link is settled (KC-474, KC-510). Settling it needs a real Standard database (OD-5), since the emulator checks no index (KC-523); until then FS-051 shows its section for every refusal that is not of a category it names, and derives the index from the query. | M2 |
| FQ-3 | Answered 2026-12-21: `showMissing` may not be combined with an order or with `recursive`, and does not restrict the field mask (KC-110); paging is KC-465, and `recursive`, which M2 does not use, is KC-464. The emulator answers as KC-110 says: a missing entry holds only `name`, an order is refused and a field mask accepted; it also accepts `recursive` beside `showMissing` and ignores it (KC-532). FS-008 uses them. | M2 |
| FQ-4 | Knowledge check needed (KC-504, still open): whether a write refused by a precondition, a `missing` entry of `batchGet`, a missing document returned with `showMissing`, and the writes of a failed transaction are billed. The billing of queries, empty results, offsets, aggregations, `listCollectionIds`, no-op writes and deletes of missing documents is settled (KC-112, KC-193, KC-500, KC-501, KC-502, KC-503, KC-506), and FS-140 to FS-142 use it. KC-504 needs a real project's billing (OD-5) and is to be settled by M8; until then FS-141 and FS-142 count these cases apart or as estimates. | M8 |
| FQ-5 | Answered for the emulator 2026-12-21: a vector is the map of `__type__` holding `__vector__` and `value` holding an array of doubles, which the emulator stores, returns unchanged and searches with `findNearest` as a vector (KC-531); FS-025 and FS-094 use it in M2. Knowledge check still needed for a real database (KC-035a, still unsettled), made when the owner's test project exists (OD-5, OA-6); editing vectors waits for it (FS-196). | M2 |
| FQ-6 | Answered 2026-12-21: the Firestore emulator does not serve the database listing (KC-526), so FS-173's fallback is the path on every emulator connection. It serves any database ID it is sent, one a real project refuses included, and applies the one set of rules it holds for the project to every database (KC-321); with two `firestore` entries in `firebase.json` the Firebase CLI loads no rules file and every database is open (KC-525). | M2 |
| FQ-7 | Answered for the emulator 2026-12-21: `exists` false on an existing document answers 409 ALREADY_EXISTS, a wrong `updateTime` 400 FAILED_PRECONDITION and `exists` true on a missing document 404 NOT_FOUND, on `patch` and `delete` and in `commit`, and as the codes 6, 9 and 5 per write of `batchWrite`, and the document is left unchanged (KC-541, KC-571); `createDocument` with an existing ID answers 409 ALREADY_EXISTS (KC-570). The emulator reads an update time written in a request's address as 0 (KC-546), which is why FS-087 sends every change in a `commit`. The request forms of `currentDocument` are settled (KC-476, KC-477, KC-479). Knowledge check still needed for a real database (KC-478, still unsettled), which needs the owner's test project (OD-5); until then FS-080 and FS-088 recognise a conflict by reading the document again. | M2 |
| FQ-8 | Knowledge check needed: the Firebase Rules API methods for listing, reading and checking Firestore rulesets and the release name of each database (KC-127), on `firebaserules.googleapis.com`, which needs its deep security review (SEC-020) before M7. Writing and releasing rules stays after 1.0. | M7 |
| FQ-9 | Answered 2026-12-21: how a document's storage size is calculated (KC-511), which FS-028 and FS-093 use. Whether a nested map adds 32 bytes of its own (KC-512) is open and needs a real database (OD-5), by M3; FS-028 counts a nested map without them and labels the size an estimate. | M2 |
| FQ-10 | Answered for the emulator 2026-12-21: inside a quoted field-path segment the emulator reads two backslashes as one and a backslash and a backtick as a backtick, and accepts a backslash before any other character but then names neither field (KC-542); a quoted path names one field whose name holds a dot (KC-572). The field-path syntax and its quoting are settled (KC-480, KC-482), and FS-084 escapes as KC-542 shows. Knowledge check still needed for a real database (KC-481, still unsettled), which needs the owner's test project (OD-5). | M2 |
| FQ-11 | Answered 2026-12-21: the ranges and JSON forms of timestamp, geopoint and the other values, and the value and nesting limits of each edition (KC-483, KC-486, KC-487, KC-518); FS-081, FS-083 and FS-093 use them. The Enterprise-only value types have no documented REST form (KC-488); FS-094 keeps them unchanged and read-only. | M2 |
| FQ-12 | Answered 2026-12-21: the values of `type` and `firestoreDataAccessMode` that make a database unusable through the Firestore API, and the defaults of each edition (KC-040, KC-470, KC-471, KC-473); FS-003 uses them. The answer a data request receives from such a database (KC-472) is not needed, because FS-003 judges from the properties. | M2 |
| FQ-13 | Answered 2026-12-21: no. Renaming a single document with nested data, even one that fits one atomic commit, stays in M3 with FS-217, and Duplicate copies no subcollections until M3 (FS-090). | M2 |
| FQ-14 | Answered for the emulator 2026-12-21: the emulator runs an inequality on one field with an order that begins with another, in that order (KC-543). The limit of 10 fields and the order the server applies are settled (KC-111), and FS-209 uses them. Knowledge check still needed for a real Standard database (KC-484, still unsettled), which needs the owner's test project (OD-5), since the emulator checks no index (KC-523); until then the builder sends the user's order as given and shows any refusal as FS-051 says. | M2 |
| FQ-15 | Answered 2026-12-21: every document skipped by an offset is billed as a read, and `runQuery` reports how many were skipped (KC-112); FS-044 and FS-140 use it. The emulator reports `skippedResults` with the whole offset on every message but the last (KC-533), so on an emulator connection FS-140 takes the largest value in an answer instead of the sum. | M2 |
| FQ-16 | Answered in part 2026-12-21: the console address of a database's data viewer and where an index link opens are settled (KC-508, KC-509, KC-510). Knowledge check needed (KC-113, still unsettled) for the forms that carry a collection, a document or a query, which must be recorded by hand in a signed-in browser. FS-210 accepts no console address in M2; FS-304 adds them in M7, once KC-113 is recorded. | M7 |
| FQ-17 | Knowledge check needed: KC-114 to KC-117, the index resource and its Enterprise properties, text search indexes, TTL behavior, and the `firestore.indexes.json` format. Shapes FS-230 to FS-242. | M7 |
| FQ-18 | Knowledge check needed: KC-118, the execution statistics that explain returns on Standard and Enterprise databases, and KC-119, where query insights can be read and from which host. Shapes FS-245 to FS-247. The emulator ignores `explainOptions` and returns no `explainMetrics` (KC-528), so explain and analyze need recorded answers or a real database. | M7 |
| FQ-19 | Knowledge check needed: KC-120, how past versions of a document are found and whether `get` accepts `readTime`, and KC-551, how far back the emulator accepts a `readTime`. That the emulator honours a `readTime` sent in a request body, in `batchGet`, `runQuery`, `runAggregationQuery` and `listCollectionIds`, is settled (KC-121, KC-567, KC-568, KC-569), and so is that it refuses one written in the address of `get` or `documents.list` (KC-546, KC-566). Shapes FS-258 and FS-262. | M7 |
| FQ-20 | Knowledge check needed: KC-122, the `Listen` stream over gRPC and the pure-Rust client that reaches it from desktop (ADR-0004). Shapes FS-250 to FS-252. | M7 |
| FQ-21 | Knowledge check needed: KC-125, creating and cloning databases and enabling the Firestore API through Service Usage. Shapes FS-265, FS-266 and FS-268. | M7 |
| FQ-22 | Knowledge check needed: KC-123, the pipeline stages, accumulators and expressions with their JSON form and stability, and KC-124, the `findNearest` parameters. Shapes FS-275 to FS-286. | M8 |
| FQ-23 | Knowledge check needed: KC-126, how a MongoDB-compatible database is reached and authenticated, and whether a pure-Rust driver can do it. Shapes FS-269. | M8 |
| FQ-24 | Knowledge check needed: KC-128, the terms and size of the bundled outline map data, and KC-129, pipeline support per SDK language and float32 vector elements. Shapes UX-220, FS-295, FS-296 and FS-196. | M8 |
| FQ-25 | Answered for the emulator 2026-12-21: a cursor or a condition on the document name carries a `referenceValue` with the document's full name, and a string is refused (KC-544); a cursor may hold no more values than the written order has fields (KC-564); `__name__` descending after a field, or ascending after a field descending, pages exactly (KC-562, KC-563); `__name__` descending with no order before it is refused, by `runQuery` and by `documents.list` (KC-544, KC-565). FS-044 and FS-305 use them. Knowledge check still needed for a real database (KC-485, still unsettled), and whether a real database serves a descending order on the document name alone, which the emulator refuses: the contract test of that form against a real database needs the owner's test project (OD-5). | M2 |
| FQ-26 | Answered for the emulator 2026-12-21: a range condition matches only values of its operand's type (KC-545), and the local filter applies the same rule (FS-053). Knowledge check still needed for a real database (KC-491, still unsettled), which needs the owner's test project (OD-5); until then the local filter says that the server's result may differ (FS-053). | M2 |
| FQ-27 | Answered for the emulator 2026-12-21: without `pageSize`, `documents.list` answers 30 documents and a `nextPageToken`, and `listCollectionIds` every ID and no token (KC-539, KC-540). Knowledge check still needed for a real database (KC-465, KC-466, both open in part), which needs the owner's test project (OD-5). FireCraft always sends its own `pageSize` and follows `nextPageToken` (FS-005, FS-009), so a server that returns fewer changes no result. | M2 |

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
