# 011 · Data jobs, activity log and undo

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-21 |

## 1. Purpose

Moving and changing data in bulk is where an admin tool saves the most time and can do the most
damage. This document defines the machinery every service shares: how long-running work runs, the
file formats, import, export, transfer, bulk change, backup, and the activity log that makes
changes visible and reversible. Service specifications say which of these apply to their data and
add what is specific to them.

## 2. Jobs

A **job** is a command that may take long, reports progress, can be cancelled and can resume.

```text
queued → running ⇄ paused → completed
              │            → completed with errors
              ├→ cancelling → cancelled
              └→ failed
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-001 | Every operation expected to touch more than 500 items or to run longer than five seconds MUST run as a job, off the interface, while the user keeps working. | M3 | UI, E |
| JOB-002 | A job MUST report: state, items processed, succeeded, failed and skipped, the total when it can be known, bytes transferred, current rate and an estimate of time remaining. | M3 | U, UI |
| JOB-003 | A job MUST be pausable and cancellable. Cancelling stops new requests within one second (ARC-037) and leaves a truthful record of what was and was not done. | M3 | E |
| JOB-004 | A job MUST save a checkpoint at least every ten seconds and after every batch, holding positions and identifiers only (SEC-091). After a cancel, failure, crash or restart it can be resumed from the checkpoint without skipping pending writes. Writes made after the last checkpoint may be sent again, which JOB-034 makes safe. | M3 | E |
| JOB-005 | When a job finishes with failures, FireCraft MUST offer a failure report listing each failed item with its identifier and the error category and message, exportable as CSV and JSONL, and MUST offer to retry only the failed items. | M3 | E, UI |
| JOB-006 | Before a job starts, FireCraft MUST show a **plan**: source, destination, what will be created, overwritten, merged, skipped and deleted, with counts where they can be known without reading the data, and the estimated billable operations. | M3 | UI, E |
| JOB-007 | Every job that writes MUST offer a **dry run** that performs all reads and validation and reports exactly what a real run would do, without writing. | M3 | E |
| JOB-008 | A Jobs panel MUST list running, queued and recent jobs with their progress, plan, outcome and report, and allow pause, resume, cancel and retry. Job history is kept for 30 days by default. | M3 | UI |
| JOB-009 | At most two jobs MUST run at once by default, with the others queued. Jobs on the same connection MUST share that connection's request budget (ARC-044). | M3 | U |
| JOB-010 | When a job finishes while the user is elsewhere in the app, they MUST be told by a toast and an announcement (UX-127). On desktop a system notification SHOULD be offered as a setting. The outcome also appears in the notification center (UX-354). | M3 | UI |
| JOB-011 | On the web, closing the tab while a job runs MUST prompt the user, and the Jobs panel MUST state that jobs run only while the tab is open. | M3 | W |
| JOB-012 | A job's writes MUST pass the safety policy for the job as a whole, with the true totals (SEC-052, SEC-053), and again on every transition to running: start, resume, restart, and retry of failed items. A job on a read-only connection is rejected before it is queued; making a connection read-only pauses its writing jobs at once; and changing a connection's environment tag requires its jobs to be confirmed again before they continue. A count confirmed in the plan is an upper bound: a job that would exceed it pauses and asks. | M3 | U, E |
| JOB-200 | When the app starts, jobs that a quit, crash or restart interrupted MUST be listed with their progress and offered for resuming (JOB-004), and they MUST NOT resume without the user's choice. | M3 | E, UI |
| JOB-201 | Any job in the history MUST offer **Run again**, which opens a new plan with the same parameters, editable before it starts, and passes the safety policy anew (JOB-012). | M3 | UI, E |
| JOB-202 | Import, export, transfer, bulk change and backup dialogs MUST remember the options last used for the same scope (collection pattern, database and connection) and the last folder used, in the local store, holding no data from documents. The choices that SEC-058 requires for each operation (the conflict rule of JOB-073, recursive deletion and deletion of enabled users) MUST NOT be remembered and are asked anew each time. | M3 | U, UI |

## 3. Batching and throughput

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-030 | Writes that the user expects to succeed or fail together MUST use an atomic commit. Bulk writes, where each item stands alone, MAY use non-atomic batches, and the outcome of every item MUST be tracked individually. | M3 | C |
| JOB-031 | A batch MUST be sized by its encoded bytes against the documented request limit (KC-031), with a target of at most 4 MiB, and MUST never contain the same document twice. FireCraft MUST NOT assume a fixed maximum number of writes per batch. | M3 | U, C |
| JOB-032 | Throughput MUST adapt: start conservatively, raise concurrency while responses are healthy, and back off on rate-limit or overload responses (ARC-052). | M3 | U |
| JOB-033 | The user MUST be able to cap a job's rate (operations per second) before and while it runs. | M3 | UI |
| JOB-034 | A write in a resumable job MUST be safe to repeat, so that resuming cannot duplicate or corrupt data: it carries a precondition, or fully replaces the item, or has the same result however often it is applied (setting a field to a value, deleting). A change whose result depends on how often it is applied, such as adding to a number, always carries a precondition (JOB-092). | M3 | C, P |
| JOB-035 | A write whose outcome is unknown, because the request was sent and no answer arrived, MUST be resolved by reading the item and comparing it with the intended result before it is counted as succeeded, failed or conflicting. It MUST NOT be counted from the answer to a retry alone, which would report a write that succeeded as a conflict. | M3 | C, E |
| JOB-260 | From M2, before jobs exist, a write sent by a call (one document's write, or the one commit of JOB-261) whose outcome is unknown MUST be settled as JOB-035 says: each item it names is read and compared with the state the write intends (JOB-120); the write is reported as applied when every item is in that state, as "not applied when checked" when every item is in its state before (never as "did not happen", since a request the server has not yet applied may still land), and otherwise as a conflict with both versions. Without a before-image (JOB-130, JOB-136, SEC-079), an item is reported as applied when it is in the intended state and as unknown otherwise (JOB-120): a conflict with both versions needs a before-image. A write settled as applied gives the update time of a document only when the whole document is what the write intended to leave; otherwise somebody else changed it since, and the result gives no time and says, with `read_again`, that the document has to be read before its next edit, because an edit on that time would write over what the caller has not seen. The invocation, its activity entry and the meter (FS-141) take the settled outcome; when the read fails too, the outcome stays unknown and the entry says so (JOB-120). Such an entry can be looked up later, by the user, with `activity.look_up`: it reads the documents once and judges each as the undo does (JOB-132), by the hash the entry holds of the fields that the change wrote and by the earlier version, never by the parameters, which are cut. The entry then takes the outcome under the same rule, applied when every item is in the intended state and "not applied when checked" when every item is in its state before; the second is not written while an undo of the entry was made or may have been, one that was itself "not applied when checked" included, since it may have landed since (JOB-132), nor when a later entry of the log for the same project and database (an emulator and the real project are two, as JOB-140 tells them apart), made or perhaps made, wrote one of the same fields of the same document, or the whole of it, or does not say which, nor when a later entry cannot be read: each can leave the same state. The outcome then stays open, and the result says in `open` which of these it was (`undone`, `written_since`, `later_unreadable`). In every other case the entry stays as it is and the result says how each item stands: `as_left`, `as_before`, `changed`, or `not_told` for one that is not as intended and whose earlier version is not kept. An entry that was given "not applied when checked" keeps that outcome when a later look-up finds its items in neither state; what is said and offered then goes by what was just read, not by that outcome. When the outcome cannot be written into the log, or the entry was removed while the items were read, the result still says how each item stands and whether the change was made, and gives the true reason in `open`: `not_stored`, with the `code` of the error, or `entry_gone`; an entry that is gone is not written again. An entry without hashes tells nothing: nothing is read for it. The error of a change whose outcome is not known names its entry in the fact `entry`, so that what looks it up never has to guess which entry is its own. A contract test MUST use a stand-in that applies the first attempt of an edit carrying an `updateTime` precondition and drops its answer, and show that the retry's refusal is settled as applied, with no conflict dialog; and the same for a create with `exists: false` and for the commit of `firestore.documents.delete_selected`. An attempt is unanswered when it ended without a whole HTTP answer: abandoned under ARC-052, ended by a transport error after its request was admitted for sending (the cautious reading: also when it failed before a byte left), answered with a success whose body could not be read whole, answered with an HTTP status from 500 to 599, because Google's statuses let a deadline or an internal error answer a change that was applied (KC-622), or answered with a redirect that was not followed (SEC-023) or another status below 400 that is no success, because neither says that nothing was done. A command that was cancelled, or whose work was dropped, after such an attempt left is unknown in the same way, and is settled in the same way. | M2 | U, C, E |
| JOB-261 | Until jobs exist (M3), a call that changes several documents (FS-216, FS-218) MUST name each of them in the invocation and send them in one atomic `commit` (KC-031), so that it has one outcome: at most 500 documents and within the size limits of a commit (KC-031, KC-516), which FireCraft checks before sending as FS-093 does: the sum of the computed sizes of the documents the commit writes, a delete counting the size of the document as read, or, where it could not be read (JOB-130), the size of its write in the request, against 8 MiB on Standard and 16 MiB on Enterprise. Each write of the commit carries its precondition in its `currentDocument`, as FS-087 sends a change to one document. A commit that the server still refuses for its size fails with the category `InvalidInput` and Google's message, and nothing was written, since a commit is atomic (KC-031). The register documents no maximum number of writes in a commit (KC-031, KC-133), so 500 is FireCraft's own limit until KC-133 is settled. A call beyond the count is refused before anything is read or sent, and one beyond the size before anything is sent, each with `command.too_many_items`, whose facts name the limit and the number given and whose message says that larger changes arrive with jobs. Its undo is one atomic commit as JOB-132 says; reporting per item and partial undo arrive with jobs (JOB-135). | M2 | U, C |

## 4. File formats

FireCraft reads and writes six formats. Exactly one, **Typed JSON**, is lossless for every Firestore
value on its own; YAML and nested JSON are lossless only when they carry its markers. The interface
says so wherever a format is chosen. Files written by other tools are read through the import
profiles of the section "Files from other tools".

| Format | Extension | Lossless | Meant for |
| --- | --- | --- | --- |
| Typed JSON Lines | `.jsonl`, `.jsonl.gz` | Yes | Backups, transfers through a file, round trips |
| Typed JSON | `.json` | Yes | Small sets edited by hand |
| Plain JSON / JSON Lines | `.json`, `.jsonl` | No | Feeding other tools |
| CSV | `.csv` | No | Spreadsheets |
| YAML | `.yaml`, `.yml` | Only with Typed JSON markers | Other tools |
| Nested JSON (JOB-205) | `.json` | Only with Typed JSON markers | Trees edited by hand, other tools |

### Typed JSON

Typed JSON represents Firestore values so that reading a file back yields exactly the values that
were written, even after the file has passed through an ordinary JSON tool.

| Firestore type | Typed JSON |
| --- | --- |
| null, boolean, string | The JSON value |
| integer from −(2⁵³−1) to 2⁵³−1 | A JSON number with no fraction and no exponent: `42` |
| any other integer | `{"$int": "9223372036854775807"}` |
| finite double that is not a whole number | A JSON number with a fraction or an exponent: `42.5`, `1e-7` |
| double with a whole-number value, other than −0.0 | `{"$double": 42}` |
| −0.0 | `{"$double": "-0"}` |
| NaN, +∞, −∞ | `{"$double": "NaN"}`, `{"$double": "Infinity"}`, `{"$double": "-Infinity"}`; every NaN is written as `"NaN"` |
| timestamp | `{"$timestamp": "2026-12-19T10:15:30.123456Z"}` (UTC, up to microseconds) |
| geopoint | `{"$geopoint": {"latitude": 37.42, "longitude": -122.08}}` |
| reference inside the same database | `{"$reference": "users/abc"}` |
| reference to another database | `{"$reference": {"database": "projects/p/databases/d", "path": "users/abc"}}` |
| bytes | `{"$bytes": "<base64>"}` |
| vector | `{"$vector": [0.1, 0.2]}` |
| array | A JSON array |
| map | A JSON object |
| map that has a key beginning with `$` | `{"$map": { … }}` |

Inside `$geopoint` and `$vector`, where every number is a double, a number is written bare, whole
or not, except −0.0, NaN and the infinities, which are written `{"$double": …}` as anywhere else.
A timestamp is written with exactly six fraction digits and `Z`; a reader requires `Z`, takes from
none to nine fraction digits and drops what lies below the microsecond, as Firestore does
(KC-483). An object that holds a member whose name begins with `$` beside other members, or
whose one member has a `$` name this table does not list, is not Typed JSON and is refused, and
so is an object that names a member twice.

A document is an envelope:

```json
{"path": "orders/8HqT", "createTime": "2026-12-01T09:00:00.000000Z",
 "updateTime": "2026-12-18T16:20:11.512000Z", "data": {"status": "paid", "total": 42.5}}
```

A Typed JSON file (`.json`) is one JSON object that holds the members of the header below and
`documents`, an array of envelopes. A file of one document, such as the document editor saves
(FS-221), is such a file with one envelope. A Typed JSON Lines file begins with one header line,
then one envelope per line:

```json
{"firecraft": "export", "formatVersion": 1, "service": "firestore", "exportedAt": "2026-12-19T10:15:30.000000Z", "readTime": "2026-12-19T10:15:00.000000Z", "scope": {"collections": ["orders"], "subcollections": true}}
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-040 | For every Firestore value `v`, decoding the Typed JSON encoding of `v` MUST yield a value equal to `v`, including after the JSON text has been re-serialized by a parser that treats all numbers as IEEE doubles. Equal means the same type and the same value, where every NaN equals every NaN and −0.0 differs from +0.0. A reader takes a bare JSON number with a fraction or an exponent as a double and any other bare number as an integer; `$double` holds a JSON number or one of the strings `"NaN"`, `"Infinity"`, `"-Infinity"` and `"-0"`, and every NaN is read as the one NaN FireCraft writes. | M2 | U, P |
| JOB-041 | Typed JSON MUST be versioned by `formatVersion`, which every file carries in its header: the header line of a Typed JSON Lines file, and the members of a Typed JSON file, a file of one document included. A header MUST hold `firecraft` (`"export"`), `formatVersion` (1) and `service` (`"firestore"`), and MAY hold `exportedAt`, `readTime` and `scope`. Typed JSON copied to the clipboard (FS-092) carries no header and is read as the current version. The header's times are written as timestamps are. A reader ignores a header member it does not know, so that a member a later stage adds within the same version (JOB-043) does not make a file unreadable. A reader MUST refuse a newer version with a clear message, as `Unsupported` with `typed_json.version_newer`, and MUST read every older version. A text it cannot read is refused as `InvalidInput`, with the place in the JSON and the rule broken, and never with a name or a value from it (SEC-091): `typed_json.not_json` when it is not JSON, `typed_json.repeated_name` when an object names a member twice, `typed_json.too_large` and `typed_json.too_deep` above the limits its caller sets (SEC-061) and, whatever its caller sets, above 134 levels of JSON, which is what a value of 64 levels needs when it is written, or a value nested deeper than 64 levels, and `typed_json.invalid` when it is JSON that is not Typed JSON. A reader of a file skips one byte-order mark (U+FEFF) at its start, which some tools write, and FireCraft writes none; in a Typed JSON Lines file it skips an empty line. | M2 | U |
| JOB-042 | References MUST be stored relative to their database when they point inside it, so that data moved to another project points to the moved documents. References to another database keep that database's full name. | M3 | U, P |
| JOB-043 | The header MUST NOT contain credentials. Whether it records the source project ID is the user's choice at export, off by default. | M3 | U |
| JOB-044 | Plain JSON MUST map values to the nearest JSON form: timestamps to RFC 3339 strings in UTC with six digits of fraction (`2026-12-19T10:15:30.123456Z`); references to their path relative to the database, or to the full name of another database's document; bytes to standard base64 with padding (RFC 4648, section 4); geopoints to `{"latitude": …, "longitude": …}`; NaN and the infinities to the strings `"NaN"`, `"Infinity"` and `"-Infinity"`; −0.0 to the number `-0`; integers outside −(2⁵³−1) to 2⁵³−1 to decimal strings; vectors to arrays of numbers; every other value as Typed JSON writes it, without a marker. Wherever it is offered, it is labeled as not preserving types. | M2 | U, UI |
| JOB-262 | The **canonical form** of a Typed JSON value, which the activity log hashes (JOB-120), MUST be the text that the JSON Canonicalization Scheme of RFC 8785 makes of its Typed JSON encoding: members sorted by their names' UTF-16 code units, no white space, and numbers in the shortest form that reads back exactly. The canonical form of a document is that of its envelope without `createTime` and `updateTime`. Two values have the same canonical form exactly when they are equal in the sense of JOB-040. The canonical form has its own writer forms, whatever an ordinary Typed JSON file allows: a timestamp with exactly six fraction digits and `Z` (`2026-12-19T10:15:30.120000Z`), and bytes in standard base64 with padding (RFC 4648, section 4); a change of either is a new `formatVersion` (JOB-041). Whether Firestore keeps −0.0 apart from +0.0 on a round trip is not yet recorded (KC-597: the emulator answers a stored −0.0 as `0.0`, KC-610, so the question is settled on a real database, by M7). Until it is, the canonical form writes −0.0 and +0.0 as JOB-040 does, and the hash that JOB-120 records, and that JOB-132 and JOB-260 compare with the item read, is taken of the canonical form with every −0.0 written as +0.0, so that a difference found only there is treated as equal when the entry is classified. This is hash rule 1, which an activity entry names in its member `hashRule` (JOB-120). A rule adopted once KC-597 is settled takes the next number and applies only to entries recorded under it; an entry is always compared under the rule it names. An entry that names a rule this build does not know is not classified: its undo is refused with `activity.undo_rule_unknown`, and the entry says that a newer FireCraft wrote it. | M2 | U, P |
| JOB-045 | CSV export MUST offer: delimiter, a byte-order mark for spreadsheet compatibility, nested values either as JSON text in one cell or flattened to dotted columns up to a chosen depth, timestamp format, inclusion of the document path and of create and update times, and formula neutralization (SEC-062, on by default). | M3 | U |
| JOB-046 | Reading any format MUST be streamed and bounded in memory (ARC-066, SEC-061), report the line and column of a malformed record, and continue or stop according to the user's choice. | M3 | U, P |
| JOB-047 | Gzip-compressed input and output MUST be supported for JSON Lines, detected by content and not only by file name. | M3 | U |
| JOB-203 | FireCraft MUST read and write YAML (KC-145): a sequence of records, a map keyed by ID or by path, and a stream of several YAML documents. Values are written as in plain JSON, or with the Typed JSON markers when the user chooses the lossless form. | M3 | U, P |
| JOB-204 | JSON export MUST offer these shapes: an array of records, a map keyed by document ID, a map keyed by document path, and JSON Lines with one record per line. In each shape the user chooses whether the path, the ID and the metadata appear in the record. | M3 | U |
| JOB-205 | FireCraft MUST read and write a **nested JSON** shape in which documents are keyed by ID and each document's subcollections sit under the reserved key `$collections`, keyed by collection ID, to any depth. | M3 | U, P |
| JOB-206 | Plain JSON, YAML and CSV export MUST let the user choose: the field name that holds the document ID, or none; the format of timestamps (RFC 3339 in UTC, RFC 3339 with the offset of a chosen time zone, `YYYY-MM-DD HH:MM:SS` in a chosen time zone, Unix seconds, Unix milliseconds); of references (path relative to the database, or full resource name); of geopoints (an object, two fields, or one `latitude,longitude` text); of integers outside ±2⁵³ (exact decimal text, or a number labeled as losing precision); and of bytes (base64 or hex). | M3 | U |
| JOB-207 | CSV export MUST additionally offer: arrays flattened to numbered columns (`tags.0`, `tags.1`) alongside dotted map columns; a document ID column and a path column, each separately; a read time column; the column set (all fields, or chosen fields) and order (as found, alphabetical, the table's order, or an order the user arranges); and text encoding (UTF-8 with or without byte-order mark, UTF-16LE with byte-order mark; KC-146). A header row is written even when there are no rows. | M3 | U |
| JOB-208 | A **spreadsheet** choice for CSV MUST set in one step: UTF-8 with byte-order mark, timestamps as `YYYY-MM-DD HH:MM:SS` in the user's time zone, maps and arrays flattened, the delimiter that the user's locale uses for lists, and formula neutralization (SEC-062). The individual options stay visible and changeable. | M3 | U, UI |
| JOB-209 | Export MUST write document IDs and field names exactly as stored, including leading zeros, surrounding spaces and line breaks (quoted in CSV, always strings in JSON), MUST keep documents that have no fields and geopoints at 0,0, and MUST let the user choose how CSV writes an absent field and a null (default: an empty cell and `null`). | M3 | U, P |

The same formats carry Realtime Database values (plain JSON is lossless there), Authentication
users and Storage object metadata; the service specifications define those record shapes.

## 5. Export

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-060 | The user MUST be able to export: the current query result, selected items, a whole collection or path, several collections, or everything in a database or bucket listing, as the service allows. | M3 | E |
| JOB-061 | Export of Firestore data MUST read every page at one `readTime` so that the file is a consistent snapshot. If the export would outlast the available read-time window (KC-037), FireCraft says so in the plan and either uses point-in-time recovery when the database has it or proceeds without a snapshot only with the user's consent. | M3 | C, E |
| JOB-062 | Export MUST offer the choice of fields, whether to include nested data (subcollections, to a chosen depth), and the format options of section 4. | M3 | UI, E |
| JOB-063 | Export MUST write as it reads, without holding the data set in memory, to a destination the user chooses (ARC-066 and the capability matrix for the web). | M3 | B |
| JOB-064 | "Export what I see" (loaded rows, visible columns, current sort) and "export everything that matches" MUST be distinct, clearly named choices. | M3 | UI |
| JOB-217 | Exported records MUST be ordered by document path, unless the export's scope is a query with an order of its own, which is then kept. | M3 | U, C |
| JOB-218 | Export, transfer and backup MUST accept a maximum number of documents per collection, applied at every depth, and the plan MUST state it. | M3 | U, E |
| JOB-219 | Export MUST write to a temporary name beside the destination and give the file its final name only when the export completes. On cancel or failure the user chooses to delete the partial file or keep it under a name ending in `.partial`; a partial file is never left under the final name. | M3 | E |
| JOB-220 | The suggested file name of an export MUST be formed from the scope, the database ID and the UTC time, and MUST be valid on every desktop platform (SEC-064). | M3 | U |
| JOB-221 | The user MUST be able to export the result of an aggregation (count, sum, average) as JSON or CSV, recording the query, the database and the read time with the values. | M3 | U, E |

## 6. Import

```text
choose file(s) → detect format → map fields and types → choose IDs and conflict rule
              → dry run (validate everything, show the plan) → run → report
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-070 | Import MUST accept Typed JSON, plain JSON in the shapes of JOB-222, JSON Lines, YAML (JOB-203) and CSV, from files and from pasted text, detecting the format and the import profile (JOB-210) and letting the user correct the detection. | M3 | E |
| JOB-071 | For formats that do not carry types, the user MUST be able to set the target type of each field, with a suggestion inferred from a sample that is shown, never applied silently. | M3 | UI, U |
| JOB-072 | The user MUST choose where item identifiers come from: a field or column, the path recorded in the file, or generated. | M3 | UI |
| JOB-073 | The user MUST choose what happens when an item already exists: skip, overwrite, merge fields (JOB-226), update existing only (JOB-226), or stop. There is no default; the choice is required (SEC-058). | M3 | UI, C |
| JOB-074 | Every record MUST be validated against the service's documented limits (ARC-054) during the dry run, so that a real run does not fail on data that could have been checked. | M3 | U, E |
| JOB-075 | Import MUST be resumable (JOB-004) and MUST produce a failure report (JOB-005). | M3 | E |
| JOB-076 | A Typed JSON Lines file with paths MUST be restorable to its original locations or under a different parent path chosen by the user. | M3 | E |
| JOB-222 | Import MUST accept, and detect, these JSON shapes: a root array of records, a root object keyed by document ID, a root object keyed by document path, a single record, JSON Lines, the nested shape of JOB-205, and YAML in the shapes of JOB-203. | M3 | U |
| JOB-223 | Reading MUST accept a single record up to the destination database's document size limit plus 1 MiB (KC-036), whatever the line length, and refuse a larger one as a located error (JOB-046). | M3 | U |
| JOB-224 | Besides the sources of JOB-072, document IDs MUST be takeable from the keys of a root object, from a nested field named by a dotted path, and from a path column read either relative to the import's target or from the database root; for a path the user may take only the last segment. The user chooses whether the field used for the ID is also kept in the document. | M3 | U, UI |
| JOB-225 | The dry run MUST find records that resolve to the same document and list them; the user chooses that the last one wins, the first one wins, or all of them fail. | M3 | U, E |
| JOB-226 | Besides the choices of JOB-073, the user MUST be able to choose **update existing only**, which skips or fails records whose document does not exist, and for **merge** MUST choose between replacing each top-level field named in the record and merging maps key by key at every depth. The plan states the choice in words. | M3 | UI, C |
| JOB-227 | CSV import MUST offer: delimiter (comma, semicolon, tab, pipe, another character, or detected), quote character, and encoding (UTF-8 with or without byte-order mark, UTF-16 with byte-order mark, ISO-8859-1, Windows-1252; KC-146), detected where possible and correctable. A header row is required. | M3 | U |
| JOB-228 | CSV column names MUST be read as field paths: dotted names create nested maps, numeric segments create arrays (`tags.0`), and a segment in backticks keeps its dots as part of the name. A column whose type is map or array MAY hold JSON text instead. | M3 | U, P |
| JOB-229 | The mapping step MUST let the user skip any column or field, rename its target field, and convert all target names at once to a naming style (camelCase, snake_case, kebab-case, PascalCase, SCREAMING_SNAKE_CASE, lower case, upper case), showing the resulting names before applying them. | M3 | UI, U |
| JOB-230 | The type suggestion of JOB-071 MUST be made from a sample of the first 2,000 records by default, configurable. A column MUST accept an ordered list of types tried in turn (for example integer, then double, then string) and a "keep as text" choice that disables conversion. | M3 | U, UI |
| JOB-231 | Conversion from text MUST support: boolean (`true`/`false`, `yes`/`no`, `1`/`0`, any case, lists editable); 64-bit integer; double, including `NaN` and both infinities; timestamp (RFC 3339 and ISO 8601 to the microsecond, date only, `YYYY-MM-DD HH:MM:SS` in a chosen time zone, Unix seconds, Unix milliseconds, RFC 2822, or a pattern the user gives); null (tokens editable); reference (relative path or full resource name); geopoint (two columns, an object, or `latitude,longitude` text); bytes (base64 or hex); array and map (numbered or dotted columns, or JSON text). | M3 | U, P |
| JOB-232 | For each column or field the user MUST choose what happens to a value that does not convert (omit the field, write null, keep it as a string, skip the record, fail the record, or stop the job) and to an empty value (omit the field, empty string, or null). The defaults are shown, and every record affected is counted in the dry run. | M3 | U, UI |
| JOB-233 | Import MUST offer two placeholders, off by default, whose tokens the user sets: one that deletes the field and one that sets it to the server's time. A delete placeholder is accepted only with update or merge, and the dry run counts each placeholder used. | M3 | U, C |
| JOB-234 | Before the dry run, the import dialog MUST show a preview of the first records (20 by default) as documents with their resolved paths and typed values, updated as the mapping changes. | M3 | UI |
| JOB-235 | Pasted text MUST be accepted up to 64 MiB, with a message suggesting a file above that; files have no size limit beyond the record limit of JOB-223. | M3 | U |

## 7. Transfer

A transfer reads from one place and writes to another without a file in between: between projects,
between databases of a project, between a real project and an emulator, or between two paths.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-080 | The user MUST be able to transfer selected items, a query result, collections or whole paths from any connection to any other, including to and from emulators. | M3 | E |
| JOB-081 | A transfer MUST stream from source to destination with bounded memory and MUST apply the same identifier, conflict and nested-data choices as import. | M3 | B, E |
| JOB-082 | The plan (JOB-006) for a transfer MUST show source and destination connections with their environment tags side by side, and the direction. A transfer *into* a Production connection is subject to SEC-052 whatever its source. | M3 | UI, E |
| JOB-083 | "Copy to the emulator" MUST be offered as a one-step preset wherever a Local connection for the same project exists. | M3 | UI |
| JOB-084 | **Move** MUST be implemented as copy, verify, then delete the source, and MUST NOT delete a source item whose copy was not confirmed. | M3 | C, E |
| JOB-085 | Transfer MUST offer masking of personal data on the way, as JOB-257 specifies. | M10 | E |
| JOB-236 | One export, transfer or deletion job MUST be able to hold several source paths, each optionally narrowed by its own query (conditions, order and limit), and the plan lists each source with its estimate. | M3 | UI, E |
| JOB-237 | A transfer MUST offer to **clean the target first**: delete the documents of each target collection, with nested data if the user chooses, before writing. This makes the transfer `destructive`, is stated in the plan with counts, and is preceded by the export offer of JOB-094. | M3 | E, UI |
| JOB-238 | The user MUST be able to give each source of a transfer its own destination path, including under a document, and to apply a prefix rule to all sources at once. A mapping whose destination lies inside its own source on the same database is refused. | M3 | U, E |
| JOB-239 | A transfer MUST rewrite reference values that point inside the source database so that they point inside the destination database (default on), and MUST offer to rewrite references to paths that the transfer remaps (JOB-238) to the new paths. Both choices are stated in the plan. | M3 | U, C |
| JOB-240 | A move MUST let the user choose to delete sources after all copies are verified (default) or each source as soon as its copy is verified. A source deleted by a move MUST carry a precondition that it is unchanged since it was read; a changed source is kept and reported. | M3 | C, E |
| JOB-241 | Moving or renaming a whole collection MUST require typing the collection ID, on any connection, in addition to SEC-052. If the destination already holds documents, the plan MUST say how many and require the conflict choice of JOB-073; a move never overwrites by default. | M3 | UI, E |
| JOB-242 | When moving a document with its nested data fits in one atomic commit (JOB-031, KC-133), the move MUST be done as one commit, so that it either happens entirely or not at all; the plan shows the read and write counts first. | M3 | C |
| JOB-243 | Dragging a collection or document onto another location, database, connection or tab MUST open a transfer plan with that source and destination, and dropping a supported file onto the app MUST open the import dialog. Neither starts work without the plan. | M3 | UI |

## 8. Bulk change and deletion

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-090 | The user MUST be able to apply one change to many items, chosen by selection or by query: set a field, remove a field, rename a field, convert a field's type, add to a number. | M3 | E |
| JOB-091 | The preview MUST show the number of items affected and, for a sample of at least 20, the before and after of each (UX-114). Items a conversion cannot handle are listed before the run, not discovered during it. | M3 | UI, E |
| JOB-092 | Bulk changes MUST use field-level updates that leave other fields untouched. Each update is conditional on its item being unchanged since it was read: by default for every change, and always, with no option to turn it off, for changes whose result depends on how often they are applied (adding to a number, array operations). | M3 | C |
| JOB-093 | Deleting an item that has nested data MUST state what nested data exists and ask whether to delete it too. Recursive deletion is never the default (SEC-058). | M3 | UI, C |
| JOB-094 | Before a deletion of more than a configurable number of items (default 100), FireCraft MUST offer to export what will be deleted first. | M3 | UI |
| JOB-244 | A bulk set MUST offer three modes: set the field on every item, only on items where it is absent, or only on items where it is present. | M3 | C |
| JOB-245 | The value of a bulk set MUST come from one of: a typed static value; another field of the same item, at any depth; another field converted (JOB-248); a generated value (JOB-247); a server-side transform (JOB-246); or, once scripting exists (M9), a script (SCR-070). | M3 | U, C |
| JOB-246 | Bulk change MUST offer the server-side transforms of KC-132: increment by an integer or a double, maximum, minimum, add to an array without duplicates, remove from an array, and set to the server's time. | M3 | C |
| JOB-247 | Generated values MUST include: the item's create time, the item's update time, a UUID version 4 or 7, a KSUID, a NanoID, a 20-character Firestore-style ID, and a random integer or double in a range (KC-149), generated per item from the `Random` port. | M3 | U |
| JOB-248 | Conversions MUST include: to integer, double, string and boolean; to timestamp from the text forms of JOB-231 and from Unix seconds or milliseconds; to reference from a path; to geopoint from a map, two fields or `latitude,longitude` text; to a geohash of chosen precision from a geopoint (KC-149); and case changes (lower, upper, capitalized, camel, kebab, Pascal, snake, screaming snake, swapped). | M3 | U, P |
| JOB-249 | The user MUST choose what happens when a conversion fails for an item: write null, leave the item unchanged, delete the field, fail the item (reported), or stop the job. | M3 | U, E |
| JOB-250 | A bulk set SHOULD be able to take its value from an embedding of another field computed by the model endpoint the user configured for the assistant, under that feature's rules on what leaves the device. | M12 | C, UI |
| JOB-251 | The user MUST be able to delete the documents chosen by a selection or by a query with `firestore.documents.delete_many`, a job, choosing whether their subcollections are deleted too (JOB-093). Before M3 the selected documents are deleted by the call `firestore.documents.delete_selected` ([spec 007](007-firestore.md), FS-216). | M3 | C, E |
| JOB-252 | One bulk change job MUST be able to hold an ordered list of changes that are applied to each item in a single conditional update. | M3 | C |

## 9. Backups

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-100 | The user MUST be able to save a backup of a whole Firestore database or chosen collections, with nested data, to one compressed Typed JSON Lines file. | M3 | E |
| JOB-101 | A backup MUST be restorable into any connection with the import choices of section 6, and a restore into an empty emulator followed by a second backup MUST produce the same records. | M3 | E, P |
| JOB-102 | The plan for a backup MUST state the estimated number of documents and billable reads before it starts. | M3 | UI |
| JOB-103 | FireCraft MUST state plainly that its backups are client-side copies made by reading documents, and point to the platform's managed export and point-in-time recovery for disaster recovery. | M3 | UI |
| JOB-253 | A destructive job SHOULD offer "export first" as a step of the job itself, so that the export of JOB-094 runs and completes before the first write, and the job stops if the export fails. | M3 | E |

## 10. Activity log

The activity log is the local record of every change FireCraft made on the user's behalf. It is how
a user answers "what did I just do?" and how undo works.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-120 | Every invocation whose computed effect is `write` or `destructive` MUST create an entry in the family `activity` (section 2 of spec 004), at the step SEC-055 gives, holding: the time, taken when the batch that writes the entry is written, after the reads that undo needs (SEC-055); the connection's ID, name and environment tag, its project ID and, once known, its project number (CON-040), of an emulator connection the address of the service's emulator, in the member `emulator`, and the database ID (JOB-140); the principal as SEC-009 shows it, "Unknown" where it is not known (CON-021, CON-029); the instance that began it, in the member `instance`: on desktop and in the CLI the 32 lower-case hexadecimal digits of a random 128-bit ID that the process draws from the `Random` port when its run starts, and on the web the epoch the tab holds (ARC-045), in decimal; the command ID and the computed effect (ARC-032); its parameters with every field marked secret (ARC-095) left out, cut at 4 KiB, where a parameter that holds a value to be written into a document (a field value, a document body, a pasted value) is kept only while `undo.capture` is on, and otherwise replaced by its field paths and counts; and its targets, at most 1,000 paths and beyond that their count. For an undoable invocation the entry also names the sequence numbers of its snapshots in the family `undo_snapshots` (JOB-130), and records for each item the SHA-256 of the canonical form (JOB-262) of the state the invocation intends to leave, or that it intends the item to be absent; for a masked update (FS-087) the hash covers only the fields of the mask, as the map of those fields the invocation intends, a field it removes being absent from it: the map holds, for each path of the mask, the value at that path, nested as the path's segments are (a path `a.b` gives `{"a": {"b": …}}`), and an array field whole, as it is sent (FS-087). An overwrite (FS-088) is recorded in the same way, with a mask that is not sent: the paths of the fields that differ between the before-image and what is written, each as deep as both have maps. Where those paths would take more than 256 KiB, none is recorded and the hash covers the whole document, because a field above them would also name what the overwrite did not change; JOB-133 says how such an entry is undone. Such an entry also records, in the member `hashRule`, the number of the rule of JOB-262 under which its hashes were taken, a whole number. Without a before-image, an item found in neither state is reported as unknown, never as succeeded. The entry is completed with the outcome (succeeded; failed, with the error's category and code; cancelled; or unknown, JOB-260) and the counts of items changed, failed and skipped. An entry left incomplete by a crash is shown as "outcome unknown". | M2 | U, E |
| JOB-121 | The Activity view MUST list entries newest first, filterable by connection, service, outcome and time, searchable by target path, and each entry MUST open to its full detail. The detail says of each document what the change left of it only where the entry proves it: what the earlier version and the parameters make possible is shown when it has the hash the entry recorded (JOB-120), so that a field is shown as renamed only in a document that lost the one name and gained the other; otherwise it says that the log does not tell. Where the connection has another name or tag than when the change was made, both are shown. A search waits for a pause in typing before the log is read. Changes made close together lead to one reading, which later ones do not put off, and an open entry is read again when the log changes; a late answer never replaces a newer one. The Activity view is a place of the shell opened from the top bar, the menu and the command palette, not a tab (UX-306). | M2 | U, UI |
| JOB-122 | The log MUST be stored only locally and encrypted ([spec 004](004-local-data.md)), and MUST be exportable by the user (`activity.export`) to a file they choose, without before-images and without the values of JOB-120's parameters unless they ask for them; the interface asks before it, with both left out, and says what is left out. The export is one JSON Lines file: a header line `{"firecraft": "activity", "formatVersion": 1}`, then one entry per line with the members JOB-120 lists; a before-image, when asked for, is written inside its entry as Typed JSON (JOB-041). It is never part of a settings export. | M2 | U, UI |
| JOB-123 | Log retention MUST default to 30 days (`retention.activity_days`) or 500 MiB of entries with their undo snapshots (`retention.activity_mib`), whichever is reached first, with the ranges of LOC-032, and the log MUST be clearable at any time (`activity.clear`, which deletes every entry with its snapshots). | M2 | U, UI |

## 11. Undo

Undo restores what an operation changed, using state captured before the change.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-130 | For an invocation within the capture limit, `undo.capture_items` items (default 500, from 1 to 10,000) and `undo.capture_mib` MiB of before-images as Typed JSON (default 32, from 1 to 1,024), FireCraft MUST record the state of each item it will change before changing it (SEC-055), so that the invocation can be undone. The before-image of an edit is the version the user loaded, with no further read, when the whole document was loaded and the edit carries its update time as its precondition (FS-088); otherwise FireCraft reads the item first. The before-image of a create sent with `exists: false` is that the item did not exist, with no read. What is recorded, per item, is its path and its whole before-image as Typed JSON with its update time, or that it did not exist, and nothing else; each item is one record of the family `undo_snapshots`, encrypted like every record (LOC-010), written in the same batch as its entry (SEC-055), and removed with its entry (LOC-032), earlier only by LOC-033, by turning capture off (JOB-136), by clearing the family or by removing its connection (CON-136), each of which marks the entry as JOB-139 says. An invocation sent as one commit (JOB-261) whose before-images, sent back as the writes of its undo, would exceed the size limit of JOB-261 is treated as above the capture limit. Above the limit, or when a capture read fails, the invocation MUST first ask, on every connection, for a confirmation that says that it will not be undoable and why, before any change is sent; in the CLI this is a count confirmation and the text `not_undoable` (SEC-059). A capture read that fails is a reason to ask only where it would fail again: the read of the documents is refused for want of a permission, or a document that was asked for arrived, by its full name, and FireCraft cannot read it. A failure of the sign-in, the quota, the network or the server, an answer that is not JSON, is cut off or does not answer what was asked, or an API that is not enabled, ends the invocation with that error, with nothing asked and nothing sent. An edit or an undo whose capture read fails ends with the error of that read, because it cannot be computed without the document. Once export exists (M3) that confirmation also offers an export first (JOB-094). | M2 | E |
| JOB-131 | Every log entry MUST state whether it can be undone and, if not, why: not captured, expired, deleted (its snapshots were deleted by the user: by clearing them, by turning capture off or by removing the connection), already undone, not reversible for that service, not available below the root of the origin (SEC-079), or written under a hash rule this build does not know (JOB-262). | M2 | UI |
| JOB-132 | Undo MUST restore each item only if it is still in the state the logged operation left it in, checked by a precondition on the server (`currentDocument` for Firestore, KC-476, whose refusals are those of KC-478 and KC-541) or, where the service offers none, by the re-read check of SEC-056. Items that have changed since are reported as conflicts with both versions shown, and are left alone unless the user decides otherwise per item. For an entry whose outcome is unknown, each item is first read and classified: equal to its before-image, or, for an entry that names its fields, with those fields as in it (the write was not applied when checked or was put back since, so there is nothing to undo), equal to the intended state, which is when its canonical form has the SHA-256 the entry recorded (JOB-120, JOB-262) (undo proceeds), or anything else (a conflict). An item is compared with its before-image under the hash rule its entry names (JOB-262); under rule 1 every −0.0 is taken as +0.0. The undo of an entry that changed several documents in one commit (JOB-261) is itself one atomic commit with a precondition for each document: when any of them changed since, it changes nothing, fails with `activity.undo_conflict` and names those documents, and the user may then choose, for each one after seeing both versions, to restore it anyway, which sends the undo again as one commit. Since that commit is atomic, nothing is written while one of those documents is undecided, and the dialog says so. Restore anyway is a new invocation of `activity.undo` that names, for each of those items, its path and the update time of the version the user was shown, or that it was shown as absent; that version is the item's precondition (`updateTime`, or `exists` false), so that no undo is sent without one. An item that is in another version by then, when it is read or when the commit is applied, is a conflict again: nothing is changed, the new versions are shown, and the user is asked again about each item whose version is not the one decided on. The decisions on versions that are still there stay and are sent with the next answer, and the dialog says how many there are. A decision that does not say which version was shown is refused as invalid. Restore anyway restores no more than JOB-133 says: an item in which a value above a changed field is no longer a map is refused with that reason, whatever the user decides, because restoring the field would replace a value the logged operation did not write. Each conflict shows, whether the undo finds it when it reads, when its commit is refused or when its outcome is settled, the before-image that would be restored beside the version there is now, with that reason if there is one and with how the call's decision stands to that version: `none`, `stale` for a decision on another version, or `current`. It also shows how that version stands to the logged operation: `as_left` when it is again, or still, as the operation left it, so that the same undo can be asked for once more without a decision, `as_before` when there is nothing of the operation left to undo, or `changed`. For an entry that names the fields it changed (JOB-120), nothing is left to undo when those fields are as in the before-image, whatever else in the document changed; an undo that finds a document so when it reads neither writes it nor asks about it. A map that the change made for such a field, and that is empty by now, stays. The undo of a creation, of a deletion and of an entry that names no fields compares the whole document. FireCraft does not repeat the undo by itself. The effect of restore anyway is `destructive`, and it passes the safety policy again (SEC-052). An entry settled as "not applied when checked" (JOB-260) is classified again at undo as an entry whose outcome is unknown, because its write may have landed since. An entry begun by another instance (JOB-120) whose outcome is not yet written is not settled for undo until 160 seconds after the time the entry records (JOB-120): under ARC-052 the first attempt of its request starts no later than 30 seconds after the time the entry records, no attempt, the retry after an `Auth` renewal (CON-052) included, starts later than 60 seconds after the first, and each is abandoned at most 60 seconds after it starts, connecting included, so nothing of the request runs later than 150 seconds after the time the entry records; the other 10 seconds are a margin; a tab or program that lost the store cancels its requests (ARC-045), and the undo says why it waits. Whether Google can still apply a write after its client has abandoned the request, and for how long, is not yet recorded (KC-596, settle in M2); the 160 seconds stand until it is, and what keeps an undo from writing over a later change is the undo's preconditions, not the wait. Every undo of a Firestore change MUST be sent as a `commit`, where each precondition is part of the body (KC-476): the emulator refuses an update-time precondition written in the address (KC-546). | M2 | U, C, E |
| JOB-133 | Undo of a deletion MUST recreate the item with its previous identifier and content. Undo of a creation MUST delete the item only if it is unchanged. Undo of an edit MUST restore the previous values of the changed fields only; those of an overwrite are the fields that differed (JOB-120), and a field that others added since stays. An entry of an edit or an overwrite that does not name its fields, as that of an overwrite of too many to record (JOB-120), is undone only while the document is exactly as it was left; otherwise it is refused with the reason `fields_not_recorded`, whatever the user decides. Restore anyway (JOB-132) of a deletion or a creation acts on the whole document that the user was shown. | M2 | C |
| JOB-134 | An undo MUST itself be a logged, undoable operation, which gives redo. | M2 | E |
| JOB-135 | Undo of a multi-item operation MUST report per item and MAY partly succeed; the entry then shows which items were restored. | M3 | E |
| JOB-136 | The user MUST be able to turn off the capture of before-images with the setting `undo.capture` (on by default). Undo is then unavailable and the interface says so wherever Undo would appear; the entries are still written (SEC-055) and say "not captured" (JOB-131). Turning it off asks whether to delete every snapshot already kept, at once, or to keep them until their entries expire (LOC-032); entries whose snapshots were deleted say so, marked in the batch that deletes them (JOB-139). Neither answer is chosen for the user, nothing is asked where no snapshot is kept, and the snapshots are deleted only once the setting is saved. An import of settings that turns it off keeps the snapshots and says so. While this version does not use the activity log as it is stored, the question says that no document can be changed (SEC-055); and where the snapshots cannot be cleared (LOC-023, LOC-042), neither the question nor the import says that they can. In the CLI, `settings.set` of `undo.capture` to off asks nothing and keeps the snapshots until their entries expire; its result says so and names `activity.clear`, which deletes entries with their snapshots (JOB-123). | M2 | UI, E |
| JOB-137 | Service specifications MUST list, for each of their write commands, whether it is undoable and what undo restores. Anything not restorable (for example a deleted user's password or a deleted file's content) is stated in the confirmation for that action. | M2 | R |
| JOB-138 | The commands below MUST be registered with the effects shown (ARC-030), each from the stage its "From" cell gives. A command that changes remote data declares its strongest effect, and the engine computes each invocation's effect by the rule shown (ARC-032). A test MUST show that undoing a one-document edit on a Production connection asks the single-item confirmation (SEC-052). | M2 | U, E |
| JOB-139 | An undo snapshot MUST hold, inside its sealed value, the sequence number of its activity entry, the connection's ID, the database ID and the item's path, and undo MUST refuse, with `activity.undo_snapshot_mismatch` and nothing sent, a snapshot whose values differ from those the entry names. Every deletion of snapshots (retention, LOC-032; LOC-033; turning capture off, JOB-136; clearing the family with `data.clear`; removing the connection, CON-136) MUST mark the entries that named them, in the same batch, as "expired" when retention or LOC-033 removed them and as "deleted" otherwise (JOB-131). A test MUST undo an old entry after every snapshot was removed by LOC-033, by `data.clear` of `undo_snapshots` and by JOB-136, each time followed by a new capture, and show that the undo is refused and no request is sent. | M2 | U, E |
| JOB-140 | An activity entry MUST record the connection's ID, its project ID and, once known, its project number (CON-040), of an emulator connection the emulator's address, and the database ID (JOB-120). `activity.undo` MUST run only on the connection with that ID, and MUST refuse, before anything is read or sent, with `activity.undo_target_changed`, when that connection no longer exists, its project ID differs from the entry's, both the connection and the entry know a project number and the two differ, exactly one of the entry and the connection is an emulator's, the entry names an emulator's address and the connection leads to another, or the connection no longer lists the entry's database (CON-040, CON-104). `activity.look_up` MUST refuse in the same cases, so that no outcome is recorded from the documents of another place. An entry written before the address was recorded names none: it is not compared, and the undo is then held by the version of each document alone (JOB-132). When the principal differs from the entry's, the undo's confirmation names both. A test MUST show that undo is refused with `activity.undo_target_changed` after an import replaced the connection's project under the same ID, and that it is refused with nothing read or sent after the connection was removed and added again from an old export with its old ID, whose removal deleted the snapshots (CON-136). | M2 | U, E |

| Command | Effect | Runs as | From | Notes |
| --- | --- | --- | --- | --- |
| `activity.list` / `activity.get` | local | call | M2 | JOB-121. A page reads the log from the newest entry back, and no further than it must. How many entries there are and how many cannot be read (LOC-015) is therefore exact only once `read_to_end` is true: before that the total is the most there can be, and the number of those that cannot be read the least |
| `activity.look_up` | read | call | M2 | Reads the documents of an entry whose outcome is open once, at most the 500 of JOB-261, says how each stands to the change and completes the entry where they all tell the same (JOB-260). Sends nothing else. Above the threshold it asks as a large read does (PRD-015) |
| `activity.export` | local | call | M2 | JOB-122. `interactive_only` (ARC-039) |
| `activity.clear` | local, confirm required | call | M2 | Deletes entries and their snapshots (JOB-123). `interactive_only`; the CLI's confirmation is `activity` (SEC-124) |
| `activity.undo` | destructive; for an invocation, `destructive` whenever it deletes an item, removes a field or puts back a value over an existing one, and `write` only when it recreates fields or items that are absent | call | M2 | Undoes one entry of a call, at most the 500 documents of JOB-261, as one request or one commit (JOB-130 to JOB-134). Not `interactive_only`: it passes the safety policy like any change |
| `activity.undo_bulk` | destructive; computed as for `activity.undo` | job | M3 | Undoes an entry of a job, reporting per item (JOB-135) |
| `jobs.list` / `jobs.get` / `jobs.report` | local | call | M3 | JOB-005, JOB-008 |
| `jobs.pause` / `jobs.resume` / `jobs.cancel` | local | call | M3 | Resuming passes the safety policy again (JOB-012) |
| `jobs.retry_failed` | destructive; for an invocation, the computed effect of the original job | job | M3 | Passes the safety policy again (JOB-012) |
| `jobs.rerun` | destructive; for an invocation, the computed effect of the original job | job | M3 | Opens a new plan with the same parameters and passes the safety policy again (JOB-201) |
| `data.files.inspect` | local | call | M3 | Detects the format, import profile and encoding of a file the user chose, and returns a sample (JOB-210, JOB-227, JOB-234) |
| `masking.rules.list` / `masking.rules.save` | local | call | M10 | JOB-254 |
| `masking.rules.delete` | local, confirm required | call | M10 | JOB-254 |

## 12. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| JQ-1 | What ramp-up should bulk writes into a new collection follow (KC-043)? | M3 |
| JQ-2 | Should large backups be split into several files for the web when no streaming file API is available? | M3 |
| JQ-3 | Knowledge check needed (KC-130): confirm the type markers of other tools' export files with sample files from their public documentation, including how each writes null, empty arrays and nested markers. Shapes JOB-210 to JOB-213. | M3 |
| JQ-4 | Knowledge check needed (KC-131): whether Firestore reserves field names of the form `__name__`, which keeps marker detection unambiguous (JOB-210). | M3 |
| JQ-5 | Knowledge check needed (KC-132): which field transforms a REST write accepts, for JOB-246. | M3 |
| JQ-6 | Knowledge check needed (KC-133): whether a commit is limited to a number of writes as well as by size, for JOB-242. | M3 |
| JQ-7 | Knowledge check needed (KC-145): which maintained pure-Rust YAML library reads multi-document streams with bounded memory, for JOB-203. | M3 |
| JQ-8 | Knowledge check needed (KC-146): which text encodings the encoding library reads and writes, and how it treats the ISO-8859-1 label, for JOB-207 and JOB-227. | M3 |
| JQ-9 | Knowledge check needed (KC-149): the exact formats of the generated identifiers and of geohashes, for JOB-247 and JOB-248. | M3 |
| JQ-10 | Knowledge check needed (KC-147): the canonical and relaxed forms of MongoDB Extended JSON, for JOB-214. | M8 |
| JQ-11 | Knowledge check needed (KC-144): whether a pure-Rust runtime can run a user-supplied name-recognition model on desktop and web, for JOB-259. | M10 |

## 13. Files from other tools

Other tools write their own type markers. FireCraft reads them through **import profiles**. The
markers below are taken from those tools' public documentation (KC-130); Firestore reserves field
names of the form `__name__` (KC-131), which keeps detection unambiguous for real Firestore data.

| Profile | Markers |
| --- | --- |
| Double-underscore markers, `__lon__` | `{"__time__": iso}`, `{"__lat__": n, "__lon__": n}`, `{"__ref__": path}`, `{"__bytes__": base64}`, `{"__double__": "NaN" or "Infinity" or "-Infinity"}`; nested subcollections under `__collections__`; `__path__` in JSON Lines records; CSV columns `__id__` and `__path__`, and `field.__lat__` with `field.__lon__` for geopoints |
| Double-underscore markers, `__lng__`, typed headers | `{"__time__": iso}`, `{"__lat__": n, "__lng__": n}`, `{"__ref__": path}`, `{"__bytes__": base64}`, `{"__double__": n}`, `{"__int64__": text}`; `__path__` for full paths; CSV header suffixes `.__time__`, `.__ref__`, `.__lat__` and `.__lng__`, `.__int__`, `.__double__`; cell placeholders `__DELETE__` and `__SERVER_TIMESTAMP__` |
| REST typed values | Values in the Firestore REST `Value` form (`{"stringValue": …}`, `{"integerValue": "…"}`, KC-035), with `createTime` and `updateTime` beside the fields; CSV with a first column named `Document ID` and an optional `Document Path` column |
| Extended JSON | MongoDB Extended JSON, canonical and relaxed (KC-147), for MongoDB-compatible databases |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-210 | Import MUST detect the profile of a file from its content, show the detected profile with the evidence (for example "`__time__` found in 312 records"), and let the user choose another profile or none. | M3 | U, UI |
| JOB-211 | The "double-underscore markers, `__lon__`" profile MUST map each of its markers, its nested `__collections__` key, its `__path__` field and its CSV columns to the Firestore values and paths they stand for. | M3 | U, P |
| JOB-212 | The "double-underscore markers, `__lng__`, typed headers" profile MUST map each of its markers and CSV header suffixes to Firestore values, and its placeholders to JOB-233's delete-field and server-time actions, which stay off until the user turns them on. | M3 | U, P |
| JOB-213 | The "REST typed values" profile MUST map every REST value form to its Firestore value, and MUST offer to ignore or keep the recorded create and update times as fields. | M3 | U, P |
| JOB-214 | The "Extended JSON" profile SHOULD read and write MongoDB Extended JSON for MongoDB-compatible databases, in both its canonical and relaxed forms. | M8 | U |
| JOB-215 | A marker that the chosen profile does not define MUST be imported as an ordinary map and counted as a warning in the dry run, naming the marker and the first records where it occurs. | M3 | U |
| JOB-216 | Export MAY write with the markers of a profile, labeled with what each profile cannot represent losslessly, so that files can go back to the tools that use those markers. | M3 | U |

## 14. Masking of personal data

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-254 | The user MUST be able to define masking rules per connection: detectors for email addresses, phone numbers, IP addresses, payment card numbers (with a Luhn check) and field names matching patterns, plus chosen field paths and excluded collections. | M10 | U |
| JOB-255 | Masking MUST offer these methods: a mask that keeps length and character classes, a fixed placeholder, a fake value of the same kind that is the same for the same input, and a keyed hash. The repeatable methods use a key held in the vault, so the same input gives the same output across runs. | M10 | U, P |
| JOB-256 | A tab MUST offer a **masked view** switch that masks every view, copy and export from that tab. While it is on, the tab is read-only and says so. | M10 | UI |
| JOB-257 | Export and transfer of any service MUST offer to apply masking rules on the way, before any transform (SCR-074), and the plan lists the fields masked. | M10 | E |
| JOB-258 | FireCraft MUST refuse any write that would send a value produced by masking back to a project, and say why. | M10 | U |
| JOB-259 | Masking MAY use a name-recognition model that the user supplies as a local file (KC-144). FireCraft never downloads a model. | M10 | U, R |
