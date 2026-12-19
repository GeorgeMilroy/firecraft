# 011 · Data jobs, activity log and undo

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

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
| JOB-010 | When a job finishes while the user is elsewhere in the app, they MUST be told by a toast and an announcement (UX-127). On desktop a system notification SHOULD be offered as a setting. | M3 | UI |
| JOB-011 | On the web, closing the tab while a job runs MUST prompt the user, and the Jobs panel MUST state that jobs run only while the tab is open. | M3 | W |
| JOB-012 | A job's writes MUST pass the safety policy for the job as a whole, with the true totals (SEC-052, SEC-053), and again on every transition to running: start, resume, restart, and retry of failed items. A job on a read-only connection is rejected before it is queued; making a connection read-only pauses its writing jobs at once; and changing a connection's environment tag requires its jobs to be confirmed again before they continue. A count confirmed in the plan is an upper bound: a job that would exceed it pauses and asks. | M3 | U, E |

## 3. Batching and throughput

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-030 | Writes that the user expects to succeed or fail together MUST use an atomic commit. Bulk writes, where each item stands alone, MAY use non-atomic batches, and the outcome of every item MUST be tracked individually. | M3 | C |
| JOB-031 | A batch MUST be sized by its encoded bytes against the documented request limit (KC-031), with a target of at most 4 MiB, and MUST never contain the same document twice. FireCraft MUST NOT assume a fixed maximum number of writes per batch. | M3 | U, C |
| JOB-032 | Throughput MUST adapt: start conservatively, raise concurrency while responses are healthy, and back off on rate-limit or overload responses (ARC-052). | M3 | U |
| JOB-033 | The user MUST be able to cap a job's rate (operations per second) before and while it runs. | M3 | UI |
| JOB-034 | A write in a resumable job MUST be safe to repeat, so that resuming cannot duplicate or corrupt data: it carries a precondition, or fully replaces the item, or has the same result however often it is applied (setting a field to a value, deleting). A change whose result depends on how often it is applied, such as adding to a number, always carries a precondition (JOB-092). | M3 | C, P |
| JOB-035 | A write whose outcome is unknown, because the request was sent and no answer arrived, MUST be resolved by reading the item and comparing it with the intended result before it is counted as succeeded, failed or conflicting. It MUST NOT be counted from the answer to a retry alone, which would report a write that succeeded as a conflict. | M3 | C, E |

## 4. File formats

FireCraft reads and writes four formats. Exactly one, **Typed JSON**, is lossless for every Firestore
value; the interface says so wherever a format is chosen.

| Format | Extension | Lossless | Meant for |
| --- | --- | --- | --- |
| Typed JSON Lines | `.jsonl`, `.jsonl.gz` | Yes | Backups, transfers through a file, round trips |
| Typed JSON | `.json` | Yes | Small sets edited by hand |
| Plain JSON / JSON Lines | `.json`, `.jsonl` | No | Feeding other tools |
| CSV | `.csv` | No | Spreadsheets |

### Typed JSON

Typed JSON represents Firestore values so that reading a file back yields exactly the values that
were written, even after the file has passed through an ordinary JSON tool.

| Firestore type | Typed JSON |
| --- | --- |
| null, boolean, string | The JSON value |
| integer within ±2⁵³ | A JSON number with no fraction or exponent: `42` |
| integer outside ±2⁵³ | `{"$int": "9223372036854775807"}` |
| double with a fractional part | A JSON number: `42.5` |
| double with an integral value | `{"$double": 42}` |
| NaN, +∞, −∞ | `{"$double": "NaN"}`, `{"$double": "Infinity"}`, `{"$double": "-Infinity"}` |
| timestamp | `{"$timestamp": "2026-12-19T10:15:30.123456Z"}` (UTC, up to microseconds) |
| geopoint | `{"$geopoint": {"latitude": 37.42, "longitude": -122.08}}` |
| reference inside the same database | `{"$reference": "users/abc"}` |
| reference to another database | `{"$reference": {"database": "projects/p/databases/d", "path": "users/abc"}}` |
| bytes | `{"$bytes": "<base64>"}` |
| vector | `{"$vector": [0.1, 0.2]}` |
| array | A JSON array |
| map | A JSON object |
| map that has a key beginning with `$` | `{"$map": { … }}` |

A document is an envelope:

```json
{"path": "orders/8HqT", "createTime": "2026-12-01T09:00:00.000000Z",
 "updateTime": "2026-12-18T16:20:11.512000Z", "data": {"status": "paid", "total": 42.5}}
```

A Typed JSON Lines file begins with one header line, then one envelope per line:

```json
{"firecraft": "export", "formatVersion": 1, "service": "firestore", "exportedAt": "2026-12-19T10:15:30Z", "readTime": "2026-12-19T10:15:00Z", "scope": {"collections": ["orders"], "subcollections": true}}
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-040 | For every Firestore value `v`, decoding the Typed JSON encoding of `v` MUST yield a value equal to `v`, including after the JSON text has been re-serialized by a parser that treats all numbers as IEEE doubles. | M2 | P |
| JOB-041 | Typed JSON MUST be versioned by `formatVersion`. A reader MUST refuse a newer version with a clear message and MUST read every older version. | M2 | U |
| JOB-042 | References MUST be stored relative to their database when they point inside it, so that data moved to another project points to the moved documents. References to another database keep that database's full name. | M3 | U, P |
| JOB-043 | The header MUST NOT contain credentials. Whether it records the source project ID is the user's choice at export, off by default. | M3 | U |
| JOB-044 | Plain JSON MUST map values to the nearest JSON form (timestamps to RFC 3339 strings, references to path strings, bytes to base64, geopoints to objects). Wherever it is offered, it is labeled as not preserving types. | M2 | U, UI |
| JOB-045 | CSV export MUST offer: delimiter, a byte-order mark for spreadsheet compatibility, nested values either as JSON text in one cell or flattened to dotted columns up to a chosen depth, timestamp format, inclusion of the document path and of create and update times, and formula neutralization (SEC-062, on by default). | M3 | U |
| JOB-046 | Reading any format MUST be streamed and bounded in memory (ARC-066, SEC-061), report the line and column of a malformed record, and continue or stop according to the user's choice. | M3 | U, P |
| JOB-047 | Gzip-compressed input and output MUST be supported for JSON Lines, detected by content and not only by file name. | M3 | U |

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

## 6. Import

```text
choose file(s) → detect format → map fields and types → choose IDs and conflict rule
              → dry run (validate everything, show the plan) → run → report
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-070 | Import MUST accept Typed JSON, plain JSON, JSON Lines and CSV, from files and from pasted text, detecting the format and letting the user correct the detection. | M3 | E |
| JOB-071 | For formats that do not carry types, the user MUST be able to set the target type of each field, with a suggestion inferred from a sample that is shown, never applied silently. | M3 | UI, U |
| JOB-072 | The user MUST choose where item identifiers come from: a field or column, the path recorded in the file, or generated. | M3 | UI |
| JOB-073 | The user MUST choose what happens when an item already exists: skip, overwrite, merge fields, or stop. There is no default; the choice is required (SEC-058). | M3 | UI, C |
| JOB-074 | Every record MUST be validated against the service's documented limits (ARC-054) during the dry run, so that a real run does not fail on data that could have been checked. | M3 | U, E |
| JOB-075 | Import MUST be resumable (JOB-004) and MUST produce a failure report (JOB-005). | M3 | E |
| JOB-076 | A Typed JSON Lines file with paths MUST be restorable to its original locations or under a different parent path chosen by the user. | M3 | E |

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
| JOB-085 | Transfers SHOULD support replacing chosen fields with masked or generated values on the way, for copying production data to lower environments without personal data. | Later | E |

## 8. Bulk change and deletion

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-090 | The user MUST be able to apply one change to many items, chosen by selection or by query: set a field, remove a field, rename a field, convert a field's type, add to a number. | M3 | E |
| JOB-091 | The preview MUST show the number of items affected and, for a sample of at least 20, the before and after of each (UX-114). Items a conversion cannot handle are listed before the run, not discovered during it. | M3 | UI, E |
| JOB-092 | Bulk changes MUST use field-level updates that leave other fields untouched. Each update is conditional on its item being unchanged since it was read: by default for every change, and always, with no option to turn it off, for changes whose result depends on how often they are applied (adding to a number, array operations). | M3 | C |
| JOB-093 | Deleting an item that has nested data MUST state what nested data exists and ask whether to delete it too. Recursive deletion is never the default (SEC-058). | M3 | UI, C |
| JOB-094 | Before a deletion of more than a configurable number of items (default 100), FireCraft MUST offer to export what will be deleted first. | M3 | UI |

## 9. Backups

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-100 | The user MUST be able to save a backup of a whole Firestore database or chosen collections, with nested data, to one compressed Typed JSON Lines file. | M3 | E |
| JOB-101 | A backup MUST be restorable into any connection with the import choices of section 6, and a restore into an empty emulator followed by a second backup MUST produce the same records. | M3 | E, P |
| JOB-102 | The plan for a backup MUST state the estimated number of documents and billable reads before it starts. | M3 | UI |
| JOB-103 | FireCraft MUST state plainly that its backups are client-side copies made by reading documents, and point to the platform's managed export and point-in-time recovery for disaster recovery. | M3 | UI |

## 10. Activity log

The activity log is the local record of every change FireCraft made on the user's behalf. It is how
a user answers "what did I just do?" and how undo works.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-120 | Every command with effect `write` or `destructive` MUST create a log entry before its first request, holding: time, connection name, project and environment tag, principal, command and a summary of its parameters, and the targets. For an undoable operation the entry also records, for each item, the state the operation intends to leave, or a hash of it, beside the before-image. The entry is completed with the outcome and counts. An entry left incomplete by a crash is shown as "outcome unknown". | M2 | U, E |
| JOB-121 | The Activity view MUST list entries newest first, filterable by connection, service, outcome and time, searchable by target path, and each entry MUST open to its full detail. | M2 | UI |
| JOB-122 | The log MUST be stored only locally and encrypted ([spec 004](004-local-data.md)), and MUST be exportable by the user, without before-images unless they ask for them. | M2 | U |
| JOB-123 | Log retention MUST default to 30 days or 500 MiB, whichever is reached first, be configurable, and be clearable at any time. | M2 | U, UI |

## 11. Undo

Undo restores what an operation changed, using state captured before the change.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| JOB-130 | For operations within the capture limit (default: 500 items and 32 MiB per operation), FireCraft MUST record the state of each item before changing it, so that the operation can be undone. Above the limit the user is told, before confirming, that the operation will not be undoable, and, once export exists (M3), is offered an export first (JOB-094). | M2 | E |
| JOB-131 | Every log entry MUST state whether it can be undone and, if not, why: not captured, expired, already undone, or not reversible for that service. | M2 | UI |
| JOB-132 | Undo MUST restore each item only if it is still in the state the logged operation left it in, checked by a precondition on the server or, where the service offers none, by the re-read check of SEC-056. Items that have changed since are reported as conflicts with both versions shown, and are left alone unless the user decides otherwise per item. For an entry whose outcome is unknown, each item is first read and classified: equal to its before-image (the write did not happen, so there is nothing to undo), equal to the intended state (undo proceeds), or anything else (a conflict). | M2 | C, E |
| JOB-133 | Undo of a deletion MUST recreate the item with its previous identifier and content. Undo of a creation MUST delete the item only if it is unchanged. Undo of an edit MUST restore the previous values of the changed fields only. | M2 | C |
| JOB-134 | An undo MUST itself be a logged, undoable operation, which gives redo. | M2 | E |
| JOB-135 | Undo of a multi-item operation MUST report per item and MAY partly succeed; the entry then shows which items were restored. | M3 | E |
| JOB-136 | The user MUST be able to turn off the capture of before-images. Undo is then unavailable and the interface says so wherever Undo would appear. | M2 | UI |
| JOB-137 | Service specifications MUST list, for each of their write commands, whether it is undoable and what undo restores. Anything not restorable (for example a deleted user's password or a deleted file's content) is stated in the confirmation for that action. | M2 | R |
| JOB-138 | The commands below MUST be registered with the effects shown (ARC-030). The job commands are due in M3, with the job engine. | M2 | U |

| Command | Effect | Runs as | Notes |
| --- | --- | --- | --- |
| `activity.list` / `activity.get` | local | call | JOB-121 |
| `activity.export` | local | call | JOB-122 |
| `activity.clear` | local, confirm required | call | Deletes entries and their snapshots (JOB-123) |
| `activity.undo` | The effect of the requests it issues (ARC-032) | call or job | JOB-130 to JOB-136 |
| `jobs.list` / `jobs.get` / `jobs.report` | local | call | JOB-005, JOB-008 |
| `jobs.pause` / `jobs.resume` / `jobs.cancel` | local | call | Resuming passes the safety policy again (JOB-012) |
| `jobs.retry_failed` | The effect of the original job | job | Passes the safety policy again (JOB-012) |

## 12. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| JQ-1 | What ramp-up should bulk writes into a new collection follow (KC-043)? | M3 |
| JQ-2 | Should large backups be split into several files for the web when no streaming file API is available? | M3 |
