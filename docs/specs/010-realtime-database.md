# 010 · Realtime Database

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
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
| M6 | Instance list and add by URL; lazy tree browsing with size guard; JSON and table views; queries; set, update, add, delete, rename, move and copy; conditional writes; live updates; export, import and transfer; read-only rules view; byte-based cost meter; emulator support; panel view; counting children; push-ID tools; key prefix search; multi-select; update-children job; read-only paths; CSV and YAML export |
| M8 | JSON Schema for a node; comparing nodes; code generation |
| M10 | Editing rules and rules history; reading and writing as another identity; server-value placeholders; priorities; creating instances and viewing their settings |
| Later | Profiling |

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
| RT-200 | The user MUST be able to give an instance a display name, hide it and reorder the instance list. These are local settings of the connection; the interface states that nothing changes on the server. | M6 | U, UI |
| RT-201 | The user MUST be able to create an instance with a name and a location from those the API offers (KC-164), after a confirmation that states the billing condition. It is a `write` command, not undoable, and the log entry says so. | M10 | C, UI |
| RT-202 | FireCraft SHOULD show an instance's database settings read-only, once their source is recorded (KC-168). | M10 | C, UI |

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
| RT-017 | **Load whole subtree** MUST be a separate, explicit action. Its confirmation states that the size is unknown until downloaded, that downloaded bytes are billed, and the cap that will apply (default 64 MiB, configurable up to just below the single-response limit of KC-064, 256 MB). | M6 | UI, E |
| RT-018 | Values read MUST be held in memory only (SEC-091) and shown as inert text (SEC-030). URLs in values are never fetched (SEC-031). | M6 | U, R |
| RT-019 | Refresh MUST re-read only the nodes currently expanded or shown, each under the size guard. | M6 | C |
| RT-020 | The JSON view (UX-111) MUST be offered for a node whose full value is loaded or can be loaded under the JSON view cap (default 1 MiB). Above the cap it offers Load whole subtree (RT-017) or export (RT-070). | M6 | UI |
| RT-021 | For a node whose loaded children are objects of similar shape, the table view (UX-100) MUST offer one row per child with the key as the pinned identifier column and one column per child field. | M6 | UI |
| RT-022 | "Similar shape" MUST mean that at least 80% of the loaded children are objects and they share at least one field. Children that are not objects appear as rows with their value in a "value" column. | M6 | U |
| RT-023 | The table MUST state that it shows loaded children only, and sorting MUST follow UX-103. | M6 | UI |
| RT-203 | A **panel view** MUST show one column per level: each column lists a node's child keys, paged as in RT-012, and selecting a key opens its children in the next column. | M6 | UI |
| RT-204 | The table view MUST show at most a configurable number of field columns (default 50) and say how many are hidden. For a column whose loaded values are numbers, the header MUST offer their sum and average, labeled as covering loaded rows only. | M6 | U, UI |
| RT-205 | The JSON view cap (RT-020) MUST be configurable up to 10 MiB. Above 1 MiB the view uses the reduced features of UX-111 and says so. | M6 | UI, B |
| RT-206 | **Count children** MUST be an explicit action that counts a node's children with a shallow read (KC-060) up to a count cap (default 1,000,000 keys) under a byte guard, and reports the bytes downloaded. The count is then shown in the tree, the details panel and delete confirmations. | M6 | C, UI |
| RT-207 | A collapsed child whose value is loaded SHOULD show a one-line preview of its fields. Previews MUST NOT cause reads. | M6 | UI |
| RT-208 | A key that has the form of a push ID (KC-162) MUST show the creation time it encodes on hover and in the details panel, labeled as derived from the key. | M6 | U, UI |
| RT-209 | The user MUST be able to generate one or more push IDs and decode a pasted push ID to its time, locally and without a request. | M6 | U, UI |
| RT-210 | The details panel MUST show the node's path, type, child count or "not counted", and the size of the loaded value in bytes as serialized JSON, labeled as measured on the loaded value. | M6 | UI |
| RT-211 | The user MUST be able to copy a node's key, path, loaded value as JSON, REST URL and Firebase console URL. A copied URL never contains a token, and the clipboard is written only on that action (SEC-033). | M6 | U, UI |
| RT-212 | Nodes MUST be selectable in the tree, panel and table views by checkbox, range, toggle and rectangle (UX-104), and copy, move, export, update (RT-234) and delete MUST apply to the selection as one job with one plan. | M6 | UI, E |
| RT-213 | **Key prefix search** MUST list the children whose key begins with the typed text, by key order with a start and end bound and a limit (KC-060), read under the size guard and labeled as a server search. | M6 | C, UI |

## 5. Querying a node

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-030 | The query panel MUST order a node's children by key, by value, or by a child path the user types, using `orderBy` (KC-060). | M6 | C, UI |
| RT-031 | The query MUST support an equal-to bound (`equalTo`) or a range with a start bound, an end bound or both (`startAt`, `endAt`), typed as string, number or boolean. | M6 | C, UI |
| RT-032 | The query MUST support a first-N (`limitToFirst`) or last-N (`limitToLast`) limit. A limit is required unless the user explicitly removes it, and results are read under the size guard (RT-015). | M6 | C, UI |
| RT-033 | Results MUST be shown in server order in the tree and table views, with the query stated above them in plain words. | M6 | UI |
| RT-034 | When the server refuses a query because the ordering has no index, FireCraft MUST explain that an index on that path is needed in the security rules, name the node and child path, and show the rules (section 9). | M6 | U, C, UI |
| RT-035 | A query MUST be savable per connection and instance, and restorable from the command palette (UX-025). | M6 | UI |
| RT-214 | The query MUST offer start-after and end-before bounds, and a key tie-breaker where the API offers one (KC-162). Limits MUST accept 1 to 10,000. | M6 | C, UI |
| RT-215 | A saved query MAY contain named placeholders written `{{name}}`. Running it asks for each value with its type; the values are not saved. | M6 | U, UI |
| RT-216 | When a query needs an index (RT-034), FireCraft MUST offer to add the `.indexOn` entry at the right rules path through the rules editing flow of RT-120, with its diff and confirmation. | M10 | C, UI |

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
| RT-217 | Every edit MUST show the value before and after (UX-114) and write only when the user confirms; this review counts as the single-item confirmation of SEC-052. | M6 | UI |
| RT-218 | Before saving, FireCraft MUST warn when the new value has sequential integer keys and will be read back as an array, and when it contains an empty object or array, which is not stored (RQ-5, RQ-6). | M6 | U, UI |
| RT-219 | On a conflict (RT-049), the user MUST be able to choose **reapply** (apply their change to the current value and review again), **use theirs** (discard their change) or **replace** (write their value over the current one, after an explicit confirmation). | M6 | C, UI |
| RT-220 | Leaf values MUST be editable in place in the table view, with the typed editors, checks and conditional write of this section. | M6 | UI, C |
| RT-221 | **Add child** MUST also create a child under a key the user types, conditional on the key not existing (KC-061); when it exists, the user sees its value and may choose to replace it. | M6 | C, UI |
| RT-222 | Deleting a node whose child count is above a configurable threshold (default 1,000) or not counted MUST require typing the node's key, or the instance name for the root, on every connection, in addition to SEC-052. | M6 | UI, E |
| RT-223 | The read-only marks of SEC-110 and SEC-111 MUST apply to Realtime Database instances and to path prefixes within them: the engine rejects `write` and `destructive` Realtime Database commands whose targets fall under a mark before any request, and the tree shows the lock with the reason. | M6 | U, E, UI |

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
| RT-224 | Live mode MUST pause while its tab is hidden or its window is minimized and resume with a resynchronization, and MUST stop after a configurable period without user input (default 15 minutes). The toggle shows the state: on, paused, reconnecting or stopped, with the reason. | M6 | U, UI |
| RT-225 | FireCraft MAY offer a setting that turns live mode on for each new node tab, off by default; it never starts live mode at the root without the confirmation of RT-067. | M6 | UI |
| RT-226 | Besides the per-connection limit of RT-067, the number of live streams across all connections MUST be limited (default 10, configurable). | M6 | U |

## 8. Import, export and transfer

Plain JSON is lossless for this service's values (011, section 4). A JSON Lines file for this
service has the header of 011 with `"service": "rtdb"`, then one record per line:
`{"path": "/users/u1", "value": …}`.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-070 | The user MUST be able to export a subtree to JSON (one document) or JSON Lines (one record per child), streamed to the destination (JOB-063). | M6 | E, B |
| RT-071 | An export larger than one guarded read MUST proceed child by child, using shallow listings (RT-010) and paged ranges (RT-012), so that no read approaches the limit of KC-064. | M6 | C, E |
| RT-072 | The plan MUST state that an export made of several reads is not a consistent snapshot, and the estimate of bytes to download when it can be known. | M6 | UI |
| RT-073 | Import of JSON or JSON Lines at a path MUST require an explicit choice of **replace** (the path's value becomes the file's value), **merge** (each top-level key in the file replaces that child; other children stay) or **skip existing** (RT-231). There is no default (SEC-058). | M6 | UI, C |
| RT-074 | A large import MUST be split into writes sized by encoded bytes, with a target of at most 4 MiB each, on the same principle as JOB-031. Each write is a full replacement of one subtree, so a repeat is safe (JOB-034). | M6 | U, C, P |
| RT-075 | A split replace MUST delete existing children that are absent from the file only after all pieces have succeeded, and the plan lists them. | M6 | C, E |
| RT-076 | Import MUST be resumable, with a checkpoint holding the path of the last completed write only (JOB-004, SEC-091), and MUST validate keys and sizes in the dry run (RT-046, JOB-074). | M6 | E |
| RT-077 | Transfer of a subtree between instances, projects and the emulator MUST follow JOB-080 to JOB-083, with the same replace or merge choice as import, including a whole instance, copied from its root, as a preset named **Copy database**. | M6 | E |
| RT-227 | Export MUST be offered for a node, a selection of nodes, a query result and a whole instance from the root. | M6 | E |
| RT-228 | Export MUST also offer CSV, one row per child, with the delimiter (comma, semicolon, tab or pipe) and nested values as in JOB-045, and YAML once Data jobs defines it. | M6 | U, E |
| RT-229 | Export MUST offer to keep priorities, reading in the export format of KC-162, and import MUST restore them from such a file. | M10 | C, E |
| RT-230 | An export MUST follow JOB-219: it writes to a temporary name and takes its final name only on success, and a cancelled or failed export leaves either nothing or a file whose name marks it as partial, as the user chose in the plan. | M6 | U, E |
| RT-231 | Besides replace and merge (RT-073), import MUST offer **skip existing**, which writes only the top-level keys absent at the target and lists the skipped ones. | M6 | C, UI |
| RT-232 | Import MUST by default skip keys whose value in the file is null and list them, and MAY delete them at the target when the user ticks that option for the run (RQ-6). | M6 | U, C |
| RT-233 | Import MUST let the user choose to skip children that fail validation (RT-046), listing each with the reason, or to stop at the first one (JOB-046). | M6 | U, E |
| RT-234 | An **update children** job MUST apply a list of up to 100 operations to each selected child or each child matching a query: set a value at a relative path, delete it, or rename a key, and, once RT-122 exists, server time and increment. Each child is updated by one conditional `PATCH` (KC-061). | M6 | C, E |
| RT-235 | A job over the children of a node MAY start, or continue, after a key the user gives. | M6 | E |
| RT-236 | Import, export and job dialogs MUST remember their last options per instance, except the choices that SEC-058 forbids remembering. | M6 | U, UI |
| RT-237 | On an emulator connection, Realtime Database jobs MUST offer "do not run function triggers", which suspends background triggers through the emulator for the job and restores them afterwards (KC-166). On a real project the option is shown disabled with the reason, unless KC-166 finds a documented means. | M6 | C, UI |

## 9. Security rules

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-080 | The user MUST be able to view an instance's security rules, read from `/.settings/rules.json` (KC-063), in the JSON view, read-only, with copy and export. | M6 | C, UI |
| RT-081 | The rules view MUST display the rules text as received, without reformatting, and, until rules editing exists (RT-120), MUST state that editing rules is not yet available. | M6 | UI |
| RT-238 | FireCraft MUST keep, per instance, a local history of the last 50 rules texts it read or published, with time and source, which the user can view, compare (UX-114) and publish again through RT-120. | M10 | U, UI |
| RT-239 | **Check rules** MUST report syntax errors with line and column before publishing, and SHOULD validate on the server when KC-163 finds a means that does not publish; otherwise it states that the check covers syntax only. | M10 | U, C |
| RT-240 | Publishing rules MUST first re-read the published rules and, if they changed since the user loaded them, show both versions and publish only on the user's choice (SEC-057). | M10 | C, UI |
| RT-241 | On an emulator connection, FireCraft SHOULD show the rules with how often each expression was evaluated and with what result, from the emulator's coverage report (KC-165). | M10 | C, UI |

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
| `rtdb.instances.create` | write | call | Not undoable: FireCraft does not delete instances |
| `rtdb.instances.customize` | local | call | — |
| `rtdb.instances.settings_get` | read | call | — |
| `rtdb.nodes.count` | read | call | — |
| `rtdb.nodes.search_prefix` | read | call | — |
| `rtdb.nodes.update_children` | write; destructive when it deletes or renames | job | Restores each child's before-image if captured and unchanged; otherwise not undoable |
| `rtdb.nodes.compare` | read | call | — |
| `rtdb.rules.set` | destructive | call | Republishes the previous rules if the published rules are unchanged since |
| `rtdb.rules.check` | read | call | — |
| `rtdb.rules.history` | local | call | — |
| `rtdb.rules.coverage` | read | call | — (emulator only) |
| `rtdb.queries.list` / `rtdb.queries.save` | local | call | Not logged; a saved query can be edited or deleted (RT-035) |
| `rtdb.queries.delete` | local, confirm required | call | Not restorable |

Where two effects are listed, the command declares the stronger and the engine computes the
effect of each invocation (ARC-032). From M10, every `rtdb.nodes.*` command takes an optional
identity parameter `as` (admin, unauthenticated or a chosen user, RT-242 and RT-243), which the
safety policy and the activity log record. Read-only marks on instances and paths are set with
`connections.read_only_marks.set` ([spec 005](005-connections.md)). Generating code (RT-247) is
interface-only (ARC-030) and has no command.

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

## 13. Advanced, and after 1.0

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-120 | The user MUST be able to edit and publish rules, with validation, a diff against the published rules (UX-114) and a confirmation per SEC-052. | M10 | C, UI |
| RT-121 | Reading and writing as a chosen user, given a user ID and custom claims, MUST be offered by the means KC-065 verifies, or with the user's ID token only if it can be sent outside the URL; a token in the `auth` query parameter (KC-167) MUST NOT be used (SEC-024, RT-008). If neither means holds, the capability goes to the owner under PRD-023. The identity is shown on the tab and recorded in each log entry (RT-243). | M10 | C, UI |
| RT-122 | Editors MUST offer server-value placeholders, a server timestamp and an increment, in the form of KC-162. | M10 | C, UI |
| RT-123 | Node priorities MUST be shown in the tree and details panel, editable, usable as a query order (`$priority`) and kept by export and import (RT-229), in the representation of KC-162. | M10 | C, UI |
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
| RQ-15 | Knowledge check needed: server-value placeholders, the representation of priorities, the start-after and end-before bounds, and the push-ID format (KC-162). Query bounds and push IDs are needed by M6 (RT-208, RT-214); server values and priorities by M10 (RT-122, RT-123, RT-229). | M6 |
| RQ-16 | The project number needed by KC-012 is recorded by the connection (CON-040). It is read from the Firebase Management `projects.get` answer (KC-293), as CQ-5 in [Connections](005-connections.md) records. | M6 |
| RQ-17 | Should the default key cap, page size and live cap be per environment tag (lower on Production)? | M6 |
| RQ-18 | Knowledge check needed: whether a `gcloud` sign-in or a pasted user token is accepted by the Realtime Database REST API, which documents the scopes `userinfo.email` and `firebase.database` (KC-060, KC-095). If it is not, the connection MUST say so and name a credential that works. See CQ-6 in [Connections](005-connections.md). | M6 |
| RQ-19 | Knowledge check needed: how the emulator suspends background function triggers, and whether any documented means exists on a real project (KC-166), for RT-237. | M6 |
| RQ-20 | Knowledge check needed: rules validation without publishing, a server-side rules history and an ETag on the rules resource (KC-163); instance creation and its locations (KC-164); the emulator's coverage report (KC-165); requests as an unauthenticated client or a chosen user (KC-065, KC-167); and the source of instance settings (KC-168). | M10 |

## 16. Acting as another identity

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-242 | A node tab MUST be able to switch its identity to **unauthenticated**, sending its requests with no credential, so that the rules decide as for a signed-out client (KC-167). The identity is shown on the tab and in every log entry. | M10 | C, UI |
| RT-243 | Writes made as unauthenticated or as a chosen user (RT-121) MUST pass the safety policy and record the identity in the log. **Save as admin** MUST write a value prepared under another identity with the connection's own credential, after a confirmation that names both identities. | M10 | C, E |
| RT-244 | The user MUST be able to read one path as admin, unauthenticated and a chosen user side by side, with a read that the rules deny marked as denied. | M10 | C, UI |

## 17. Analysis

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| RT-245 | The user MUST be able to view a JSON Schema inferred from a node's loaded children, validate loaded values against a schema the user supplies, and have the editors check values against it. | M8 | U, UI |
| RT-246 | The user MUST be able to compare a node with a node at another path, instance or connection side by side (UX-114), each read under the size guard. | M8 | C, UI |
| RT-247 | The user MUST be able to generate code that reads the current path and query once or listens to it, for the Web SDK, the Node.js Admin SDK, Python, Go, Java and curl, with no credential in the code. | M8 | U |
