# 010 · Realtime Database

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

A Realtime Database is one JSON tree per instance, read and written over REST (KC-060) and billed
by the data downloaded. A careless click on a large node can download gigabytes and cost money.
This document defines how FireCraft lists instances, browses the tree without large accidental
reads, queries, edits, follows live changes, and moves data in and out. It builds on the shared
machinery of [Data jobs](011-data-jobs.md), the safety policy of
[spec 003, section 7](003-security-privacy.md#7-protecting-the-users-data-from-mistakes) and the
shared views of [spec 006](006-app-shell-design-system.md), and adds only what is specific to this
service.

## 2. Scope by milestone

| Milestone | In scope |
| --- | --- |
| M6 | Instance list and add by URL; lazy tree browsing with size guard; JSON and table views; queries; set, update, add, delete, rename, move and copy; conditional writes; live updates; export, import and transfer; read-only rules view; byte-based cost meter; emulator support |
| Later | Editing rules; reading as a user; server-value placeholders; priorities; profiling |

## 3. Instances and navigation

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-001 | For a real connection, the navigator MUST list the project's instances using the instance-listing API with the project number (KC-012). | M6 | C, UI |
| RT-002 | When listing fails with `Permission`, the error MUST name the permission `firebasedatabase.instances.list` (KC-012) and offer to add an instance by URL instead (ARC-050). | M6 | U, UI |
| RT-003 | The user MUST be able to add an instance by pasting its URL. FireCraft MUST accept only the two host forms of KC-060, ignore any path, query or fragment, and refuse any other host before a request is sent (SEC-020). It names the host, says that the instance may belong to another project, and asks for confirmation before the instance joins the connection's resource set (CON-042, SEC-027). | M6 | U, UI |
| RT-004 | Each instance MUST show its name and its region, derived from the host form: `firebaseio.com` is us-central1, and `{db}.{region}.firebasedatabase.app` names its region (KC-060). | M6 | U, UI |
| RT-005 | Instances added by URL MUST be stored with the connection and survive restarts, and MUST be removable without affecting the remote instance. | M6 | U, UI |
| RT-006 | Go to path (UX-026) MUST accept a database path with or without a leading slash or a trailing `.json`, and a full instance URL of a known instance, and open the node at that path. | M6 | U, UI |
| RT-007 | Every node view MUST show its path as an editable breadcrumb (UX-027). Path segments MUST be percent-encoded when building request URLs and shown decoded. | M6 | U, P, UI |
| RT-008 | Every request MUST carry the access token only in the `Authorization` header, never as `access_token=` in the URL (SEC-024, KC-060). | M6 | U, C |

## 4. Browsing the tree

The tree view (UX-110) never downloads a subtree the user did not ask for. Keys are listed with
`shallow`, children are paged by key ranges, and every read is watched by a size guard.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-010 | Expanding a node MUST list its child keys with a `shallow` read (KC-060) and MUST NOT read the children's values. | M6 | C, U |
| RT-011 | When a shallow listing passes the key cap (default 5,000 keys, configurable), FireCraft MUST stop reading, show the keys received, and switch the node to paged mode. | M6 | C, UI |
| RT-012 | In paged mode, children MUST be read by key order with a first-N limit and a start bound after the last key shown (KC-060), with a page size the user can set (default 100, range 10 to 1,000). "Load more" and the loaded count MUST be shown. | M6 | C, UI |
| RT-013 | Each node MUST show its value type by icon and text (UX-123): object, string, number, boolean. An object shows its child count when it is known and "not counted" otherwise. Leaf values are shown inline, truncated per UX-107. | M6 | UI |
| RT-014 | A number MUST be kept and shown as the exact JSON text received, and written back unchanged unless the user edits it. | M6 | U, P |
| RT-015 | **Size guard.** Every read MUST stream its response, count bytes, and stop when the bytes pass the guard for that kind of read (default 2 MiB for browsing). The user is told what was stopped and how many bytes were downloaded. | M6 | U, C, UI |
| RT-016 | FireCraft MUST NOT issue a read that the guard cannot stop, and MUST NOT plan a single read whose expected size reaches the read limit of KC-064. | M6 | U, R |
| RT-017 | **Load whole subtree** MUST be a separate, explicit action. Its confirmation states that the size is unknown until downloaded, that downloaded bytes are billed, and the cap that will apply (default 64 MiB, configurable up to 1 GiB). | M6 | UI, E |
| RT-018 | Values read MUST be held in memory only (SEC-091) and shown as inert text (SEC-030). URLs in values are never fetched (SEC-031). | M6 | U, R |
| RT-019 | Refresh MUST re-read only the nodes currently expanded or shown, each under the size guard. | M6 | C |
| RT-020 | The JSON view (UX-111) MUST be offered for a node whose full value is loaded or can be loaded under the JSON view cap (default 1 MiB). Above the cap it offers Load whole subtree (RT-017) or export (RT-070). | M6 | UI |
| RT-021 | For a node whose loaded children are objects of similar shape, the table view (UX-100) MUST offer one row per child with the key as the pinned identifier column and one column per child field. | M6 | UI |
| RT-022 | "Similar shape" MUST mean that at least 80% of the loaded children are objects and they share at least one field. Children that are not objects appear as rows with their value in a "value" column. | M6 | U |
| RT-023 | The table MUST state that it shows loaded children only, and sorting MUST follow UX-103. | M6 | UI |

## 5. Querying a node

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-030 | The query panel MUST order a node's children by key, by value, or by a child path the user types, using `orderBy` (KC-060). | M6 | C, UI |
| RT-031 | The query MUST support an equal-to bound (`equalTo`) or a range with a start bound, an end bound or both (`startAt`, `endAt`), typed as string, number or boolean. | M6 | C, UI |
| RT-032 | The query MUST support a first-N (`limitToFirst`) or last-N (`limitToLast`) limit. A limit is required unless the user explicitly removes it, and results are read under the size guard (RT-015). | M6 | C, UI |
| RT-033 | Results MUST be shown in server order in the tree and table views, with the query stated above them in plain words. | M6 | UI |
| RT-034 | When the server refuses a query because the ordering has no index, FireCraft MUST explain that an index on that path is needed in the security rules, name the node and child path, and show the rules (section 9). | M6 | U, C, UI |
| RT-035 | A query MUST be savable per connection and instance, and restorable from the command palette (UX-025). | M6 | UI |

## 6. Editing

Every write passes the safety policy (ARC-033), is logged (JOB-120), and is conditional by default
(SEC-057). A write that replaces a subtree is undoable only if its before-image was captured.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-040 | **Set** MUST replace the value at a path with a `PUT` (KC-060). | M6 | C |
| RT-041 | **Update** MUST change several children of one node in one `PATCH` (KC-060), leaving other children untouched. The editor lists the children that will be replaced. | M6 | C, UI |
| RT-042 | **Add child** MUST create a child with a server-generated key by `POST` (KC-060) and select the new child. | M6 | C, UI |
| RT-043 | **Delete** MUST remove a node with `DELETE` (KC-060). When the node has children, the confirmation states the known child count or "not counted", and deletion of children is chosen explicitly (JOB-093, SEC-058). | M6 | C, UI |
| RT-044 | The editors MUST make clear, wherever a value can be set to null, that null deletes the key. Choosing null asks for the same confirmation as Delete. | M6 | UI |
| RT-045 | Typed editors (UX-113) MUST exist for string, number, boolean and object. The object editor uses JSON editing (UX-112). Changing a value's type is a separate action. | M6 | UI |
| RT-046 | Keys MUST be validated before sending against KC-064: at most 768 bytes in UTF-8, and a resulting tree depth of at most 32. String values MUST be at most 10 MB, and a single write at most 256 MB. | M6 | U, P |
| RT-047 | **Rename key** MUST, when the subtree's value is loaded within the capture limit (JOB-130), write the new key and delete the old one in one `PATCH` on the parent. Otherwise it runs as a move (RT-048). | M6 | C, E |
| RT-048 | **Move** and **copy** of a subtree to another path, instance or connection MUST follow JOB-084 and run as a job when large (JOB-001). | M6 | C, E |
| RT-049 | **Conditional writes.** A set, update or delete MUST, by default, send `if-match` with the ETag obtained by reading the target with `X-Firebase-ETag: true` (KC-061). A mismatch is a `Conflict`: both versions are shown (UX-114) and the user chooses. | M6 | C, UI |
| RT-050 | When the ETag is not held and the target cannot be read under the capture limit, the editor MUST say the write cannot be conditional and require the user to choose an unconditional write explicitly. | M6 | UI, E |
| RT-051 | **Before-image.** Before a write that replaces or deletes a subtree, FireCraft MUST capture that subtree for undo when it is within the capture limit (JOB-130). The capture read is bounded by that limit and stops as soon as it is exceeded. | M6 | C, E |
| RT-052 | When the before-image cannot be captured, the confirmation MUST state, before the user confirms, that the write will not be undoable, and offer an export first (JOB-094). | M6 | UI, E |
| RT-053 | Pasting JSON into the object editor MUST read the clipboard only on the paste action (SEC-033). | M6 | R |

## 7. Live updates

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-060 | The user MUST be able to turn live mode on and off for the focused node. Live mode opens a server-sent event stream on that path (`Accept: text/event-stream`, KC-062) on desktop and web. | M6 | C, W |
| RT-061 | `put` and `patch` events MUST be applied to the loaded tree. Changed nodes are marked by symbol and highlight for at least five seconds (UX-123, UX-125), and the inspector keeps a list of the last 200 changes with time and path. | M6 | C, UI |
| RT-062 | Changes under collapsed or unloaded nodes MUST update counts and markers only, without loading values the user did not ask for. | M6 | U |
| RT-063 | When a live change touches a node open in an editor, the editor MUST show that the node changed and offer the diff (UX-114). It MUST NOT discard the user's edit. | M6 | UI |
| RT-064 | `keep-alive` events MUST reset a silence timer. After 60 s without any event, or on a network error, FireCraft MUST reconnect with exponential backoff and jitter (ARC-052) and show "reconnecting". After reconnecting, the view is resynchronized from the stream and marked as such. | M6 | U, C |
| RT-065 | On `auth_revoked`, FireCraft MUST refresh the token and reopen the stream once. If that fails, live mode stops with an `Auth` error. | M6 | U, C |
| RT-066 | On `cancel`, FireCraft MUST stop live mode for that path, without reconnecting, and show a `Permission` error with the reason. | M6 | U, C |
| RT-067 | Live mode MUST be limited to five streams per connection (configurable), and the data received on a stream is subject to a live cap (default 8 MiB before the first change is shown). Above the cap the stream is closed and the user told. Live mode at the root asks for confirmation. | M6 | U, UI |
| RT-068 | Each live stream MUST show its running count of bytes received, and live mode MUST stop when the tab is closed or the connection is switched. | M6 | UI |

## 8. Import, export and transfer

Plain JSON is lossless for this service's values (011, section 4). A JSON Lines file for this
service has the header of 011 with `"service": "rtdb"`, then one record per line:
`{"path": "/users/u1", "value": …}`.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-070 | The user MUST be able to export a subtree to JSON (one document) or JSON Lines (one record per child), streamed to the destination (JOB-063). | M6 | E, B |
| RT-071 | An export larger than one guarded read MUST proceed child by child, using shallow listings (RT-010) and paged ranges (RT-012), so that no read approaches the limit of KC-064. | M6 | C, E |
| RT-072 | The plan MUST state that an export made of several reads is not a consistent snapshot, and the estimate of bytes to download when it can be known. | M6 | UI |
| RT-073 | Import of JSON at a path MUST require an explicit choice of **replace** (the path's value becomes the file's value) or **merge** (each top-level key in the file replaces that child; other children stay). There is no default (SEC-058). | M6 | UI, C |
| RT-074 | A large import MUST be split into writes sized by encoded bytes, with a target of at most 4 MiB each, on the same principle as JOB-031. Each write is a full replacement of one subtree, so a repeat is safe (JOB-034). | M6 | U, C, P |
| RT-075 | A split replace MUST delete existing children that are absent from the file only after all pieces have succeeded, and the plan lists them. | M6 | C, E |
| RT-076 | Import MUST be resumable, with a checkpoint holding the path of the last completed write only (JOB-004, SEC-091), and MUST validate keys and sizes in the dry run (RT-046, JOB-074). | M6 | E |
| RT-077 | Transfer of a subtree between instances, projects and the emulator MUST follow JOB-080 to JOB-083, with the same replace or merge choice as import. | M6 | E |

## 9. Security rules

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-080 | The user MUST be able to view an instance's security rules, read from `/.settings/rules.json` (KC-063), in the JSON view, read-only, with copy and export. | M6 | C, UI |
| RT-081 | The rules view MUST display the rules text as received, without reformatting, and MUST state that editing rules is not yet available. | M6 | UI |

## 10. Cost accounting

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-090 | For Realtime Database, the session cost meter (PRD-016) MUST count bytes downloaded and bytes uploaded per connection, including reads stopped by a guard and data received by live streams. | M6 | U, UI |
| RT-091 | Every confirmation for Load whole subtree, export, live mode at the root, and any read with no limit MUST state that downloaded bytes are billed. | M6 | UI |
| RT-092 | The meter MUST label its byte counts as measured by FireCraft and approximate to the billed amount. | M6 | UI |

## 11. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-100 | The commands below MUST exist with these IDs and effects (ARC-030, ARC-032). Undo follows JOB-130 to JOB-137. | M6 | U, R |

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `rtdb.instances.list` | read | call | — |
| `rtdb.instances.add` / `rtdb.instances.remove` | local | call | — |
| `rtdb.nodes.list` (shallow keys or a page) | read | call | — |
| `rtdb.nodes.load` (whole subtree) | read | call | — |
| `rtdb.nodes.query` | read | call | — |
| `rtdb.nodes.set` | write; destructive when it replaces a node that has children | call | Restores the before-image if captured (RT-051); otherwise not undoable |
| `rtdb.nodes.update` | write; destructive when it removes a key or replaces a child that has children | call | Restores each replaced child; deletes children that did not exist before |
| `rtdb.nodes.add` | write | call | Deletes the created child if unchanged (JOB-133) |
| `rtdb.nodes.delete` | destructive | call | Recreates the subtree from the before-image if captured; otherwise not undoable |
| `rtdb.nodes.rename` | destructive | call, or job via move | Renames back if both keys are unchanged |
| `rtdb.nodes.copy` | write; destructive when the destination exists | job | Restores the destination's before-image if captured |
| `rtdb.nodes.move` | destructive | job | Not undoable above the capture limit; within it, restores source and destination |
| `rtdb.streams.start` / `rtdb.streams.stop` | read | call | — |
| `rtdb.data.export` | read | job | — |
| `rtdb.data.import` | write (merge of leaf values) or destructive (replace, or merge over children) | job | Within the capture limit, restores the target's before-image; otherwise not undoable |
| `rtdb.data.transfer` | write or destructive, as import | job | As import, at the destination |
| `rtdb.rules.get` | read | call | — |

Where two effects are listed, the command declares the stronger and the engine computes the
effect of each invocation (ARC-032).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-101 | Undo MUST read the current value at each restored path with its ETag, compare it with the logged after-state, and write with `if-match` only if they match (SEC-056, KC-061). Otherwise it reports a conflict (JOB-132). | M6 | C, E |

## 12. Platform and emulator differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-110 | Live updates MUST work on desktop and web (ARC-046, KC-062). | M6 | C, W |
| RT-111 | On the web, conditional writes MUST be offered only after KC-015 confirms that `ETag` is readable cross-origin. Until then, a web write that would be conditional on desktop is shown as unconditional and requires the explicit choice of RT-050. | M6 | W, UI |
| RT-112 | An emulator connection MUST select the database with the `ns` query parameter (KC-066), send `Authorization: Bearer owner` (KC-020), and MUST NOT call the instance-listing API. The user adds databases by name. | M6 | C, U |
| RT-113 | On an emulator connection, the cost meter MUST still count bytes and label them "not billed". | M6 | UI |
| RT-114 | On the web, emulator connections MUST be limited to loopback (capability matrix), and export follows the matrix row for export to files. | M6 | W |

## 13. Later

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-120 | The user SHOULD be able to edit and publish rules, with validation, a diff against the published rules (UX-114) and a confirmation per SEC-052. | Later | C, UI |
| RT-121 | Reading the tree as a given user SHOULD be offered only after KC-065 is verified. Until then it is out of scope and MUST NOT be built. | Later | R |
| RT-122 | Editors SHOULD offer server-value placeholders (such as a server timestamp) once their form is recorded in the knowledge register. | Later | C, UI |
| RT-123 | Node priorities SHOULD be shown and editable once their representation is recorded in the knowledge register. | Later | C, UI |
| RT-124 | FireCraft SHOULD offer a profiling view of database operations once a documented source for it is recorded in the knowledge register. | Later | R |

## 14. Acceptance scenarios

These journeys run end to end against the Realtime Database emulator (Verify code E).

1. **Browse a large node safely.** Given `/events` with 50,000 children, when the user expands it,
   then FireCraft lists keys by a shallow read, stops at the key cap, switches to paged mode with
   100 children per page, and the cost meter shows the bytes downloaded. *(RT-010, RT-011, RT-012,
   RT-015, RT-090)*
2. **Load a whole subtree on purpose.** Given `/config` of 3 MiB, when the user chooses Load whole
   subtree, then the confirmation states the billing risk and cap, and after confirming the JSON view
   warns that the value is over its cap. *(RT-017, RT-020, RT-091)*
3. **Query by child.** Given `/users` with an indexed `age`, when the user orders by `age` from 30
   with a first-10 limit, then ten users appear in server order; ordering by unindexed `city` yields
   the "index needed" explanation. *(RT-030, RT-031, RT-032, RT-034)*
4. **Conflicting edit.** Given the user opened `/users/u1/name`, when another client changes it and
   the user saves, then the write is refused by `if-match`, both versions are shown, and nothing is
   overwritten until the user chooses. *(RT-049, SEC-057)*
5. **Delete and undo.** Given `/carts/c9` within the capture limit, when the user deletes it with
   its children and then undoes, then `/carts/c9` is restored exactly; if it was recreated in
   between, undo reports a conflict instead. *(RT-043, RT-051, RT-101)*
6. **No undo above the limit.** Given `/logs` larger than 32 MiB, when the user sets it to `{}`,
   then the confirmation states that the write will not be undoable and offers an export first.
   *(RT-051, RT-052)*
7. **Live changes and a revoked token.** Given live mode on `/orders`, when another client adds
   `/orders/o5`, then it appears marked as changed and the byte count rises; when the stream sends
   `auth_revoked`, FireCraft refreshes and resumes; on `cancel`, live mode stops with an error.
   *(RT-060, RT-061, RT-065, RT-066, RT-068)*
8. **Resumable merge import.** Given a 40 MiB JSON file, when the user imports it at `/catalog` as
   merge and cancels midway, then on resume the remaining pieces are written, none twice, and
   children not in the file remain. *(RT-073, RT-074, RT-076)*
9. **Copy to the emulator.** Given a Production connection and a Local one for the same project,
   when the user copies `/settings` to the emulator, then the plan shows both environment tags and
   the copy is equal at the destination. *(RT-077, JOB-083)*

## 15. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| RQ-1 | Knowledge check needed: which characters are forbidden in keys, so RT-046 can validate them. | M6 |
| RQ-2 | Knowledge check needed: the status and body returned when a query needs an index, so RT-034 maps it by status (ARC-051). | M6 |
| RQ-3 | Knowledge check needed: whether `shallow` can be combined with `orderBy`, limits and bounds. If not, a page in RT-012 returns full child values and relies on the size guard. | M6 |
| RQ-4 | Knowledge check needed: the exact `orderBy` values for key and value order, and whether `startAt` is inclusive, for paging without duplicates. | M6 |
| RQ-5 | Knowledge check needed: how arrays are represented when read and written, and how the views should show them. | M6 |
| RQ-6 | Knowledge check needed: that writing null removes a key, for RT-044 and merge imports. | M6 |
| RQ-7 | Knowledge check needed: the status of a failed `if-match`, and whether `if-match` is honored on `PATCH` and `DELETE` as well as `PUT`. | M6 |
| RQ-8 | Knowledge check needed: whether an ETag can be obtained without downloading the node's value, which decides the cost of RT-049 on large nodes. | M6 |
| RQ-9 | Knowledge check needed: the response body of `POST` (the generated key) and of `PUT`/`PATCH`, and whether `print=silent` suppresses the echoed body to save downloaded bytes. | M6 |
| RQ-10 | Knowledge check needed: the data fields of `put` and `patch` events, whether the stream begins with the node's whole value, and whether streams accept query parameters. | M6 |
| RQ-11 | Knowledge check needed: the meaning and values of `writeSizeLimit`, and whether deleting a large subtree needs it. | M6 |
| RQ-12 | Knowledge check needed: whether billed download is measured before or after compression, so the meter (RT-092) can be stated more precisely. | M6 |
| RQ-13 | Knowledge check needed: whether the emulator serves `/.settings/rules.json`, and its default database name for `ns`. | M6 |
| RQ-14 | Knowledge check needed: whether the rules document may contain comments, which decides whether RT-080 parses it or shows text. | M6 |
| RQ-15 | Knowledge check needed: server-value placeholders and the representation of priorities (RT-122, RT-123). | Later |
| RQ-16 | The project number needed by KC-012 is recorded by the connection (CON-040); how it is obtained for a service account connection is CQ-5 in [Connections](005-connections.md). | M6 |
| RQ-17 | Should the default key cap, page size and live cap be per environment tag (lower on Production)? | M6 |
| RQ-18 | Knowledge check needed: whether a `gcloud` sign-in or a pasted user token is accepted by the Realtime Database REST API, which documents the scopes `userinfo.email` and `firebase.database` (KC-060, KC-095). If it is not, the connection MUST say so and name a credential that works. See CQ-6 in [Connections](005-connections.md). | M6 |
