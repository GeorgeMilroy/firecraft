# 014 · Scripting and automation

| | |
| --- | --- |
| Status | Outline |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

People who administer Firebase projects write small programs for work no form covers: a one-off
data fix, a statistic, a join between two collections, a migration step. Others drive their tools
from a shell or from an agent. This document defines how FireCraft runs user scripts, how scripts
plug into data jobs, how job settings are saved and rerun, what the command-line interface offers
beyond invoking commands, and the local automation interface.

One rule shapes everything here: **a script, a saved job, a CLI call and an automation client can
do only what a registered command can do, and only through the engine** (ARC-030, ARC-033). The
safety policy, the cost meter, the activity log and undo therefore apply to them exactly as they
apply to the interface.

## 2. Scope by milestone

| Milestone | Delivers |
| --- | --- |
| M9 · Scripting and automation | Script editor and interpreter, script API for the four services, dry run, breakpoints, results in the shared views, script library, transforms inside jobs, saved job definitions, CLI extras, the automation server |
| M10 and later | The script API grows with each new command: advanced Authentication, Storage and Realtime Database calls become available when their commands are registered (SCR-027) |

The script API and the CLI cover a service at the level of its registered commands. Nothing in this
document adds a remote operation that no command offers.

## 3. Terms

| Term | Meaning |
| --- | --- |
| Script | JavaScript or TypeScript source the user writes or opens, run by FireCraft's embedded interpreter |
| Run | One execution of a script, with its connection, its allowed connections, its write setting and its limits |
| Transform | A script function that a job calls once per item, to change or skip the item |
| Allowed connections | The connections, chosen before a run, that the script may switch to; the run's own connection is always included |
| Write budget | The largest number of items a run may change before it pauses and asks |
| Saved job | A named, reusable set of job parameters |
| Automation client | A program that talks to FireCraft's automation server, such as an agent or an editor |

## 4. Languages and interpreter

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-001 | The user MUST be able to write and run JavaScript scripts inside FireCraft, executed by an embedded interpreter written in Rust, with no Node.js, browser engine or webview (KC-135). The interpreter is optional to the rest of the app: no other feature depends on it (ADR-0010). | M9 | R, U |
| SCR-002 | The user MUST be able to run TypeScript scripts. FireCraft removes the type syntax before running and does no type checking (KC-136); line and column positions MUST be preserved, or mapped back, so that every error and console location points at the user's source. | M9 | U |
| SCR-003 | Top-level `await` MUST work. A script that defines an `async function run()` and does not call it MUST have `run` called and its result used, and a script wrapped in an async immediately invoked function MUST run unchanged, so that snippets written for other tools work. | M9 | U |
| SCR-004 | Syntax or built-ins the interpreter does not support SHOULD be reported before the run starts, with line, column and the name of the feature, rather than failing midway. | M9 | U |
| SCR-005 | The interpreter MUST run on desktop and web from the same code. If KC-135 shows it cannot build for WebAssembly, the capability matrix (ARC-046) MUST record scripts as desktop-only, and the web interface says so (PRD-003). | M9 | W, U |

## 5. Sandbox and limits

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-010 | A script MUST have no ambient access to the network, files, environment variables, processes or the local store. It reaches the outside world only through the script API of section 6, and through the user-approved means of section 11. | M9 | U, R |
| SCR-011 | A run MUST stop with a `TimeLimit` error when it reaches its time limit: by default 60 seconds of execution, settable per script up to 24 hours. Time spent paused (SCR-046) or waiting for the user to confirm is not counted. | M9 | U |
| SCR-012 | A run MUST stop with a `MemoryLimit` error when its interpreter heap exceeds its limit, 256 MiB by default and configurable, without affecting the rest of the app (KC-135). | M9 | U |
| SCR-013 | The user MUST be able to stop a run at any moment, including inside a loop that makes no calls. The interpreter stops within one second and in-flight requests are cancelled (ARC-037); writes already confirmed by the service stay logged. | M9 | U, E |
| SCR-014 | A query or listing in a script without an explicit limit MUST read at most 10,000 items by default. Reading more requires the run option "allow large reads", which applies the size confirmation of PRD-015. | M9 | U, E |
| SCR-015 | A run MUST NOT block the interface (ARC-040). On the web it yields through the `Spawner` port at least every 8 ms (ARC-042). | M9 | B, W |
| SCR-016 | No script API MUST return credentials, tokens or key material. A connection is visible to a script only as its name, project ID, database IDs, environment tag and read-only flag. | M9 | U, R |
| SCR-017 | Console output and results MUST be held in memory only and MUST NOT reach logs or diagnostics (SEC-040). The user may save them to a file deliberately. | M9 | U |

## 6. Script API

Names follow the Firebase Admin SDK's where FireCraft's behavior matches, so that existing snippets
run with few changes (KC-138). Where behavior differs, the name differs too. Every call that touches
a project maps onto a registered command:

| Script call (examples) | Command |
| --- | --- |
| `db.doc(p).get()`, `db.collection(c).get()`, `query.get()` | `firestore.documents.get`, `.list`, `.query` |
| `query.count().get()`, `aggregate(...)` | `firestore.documents.aggregate` |
| `ref.create()`, `ref.set()`, `ref.update()`, `ref.delete()` | `firestore.documents.create`, `.update`, `.delete` |
| `db.batch().commit()` | One atomic commit through the same write commands (JOB-030) |
| `db.recursiveDelete(ref)` | `firestore.documents.delete_recursive` (a job) |
| `auth.listUsers()`, `auth.updateUser()` | `auth.users.*` |
| `storage.bucket(b).file(n).download()` | `storage.objects.*` |
| `rtdb.ref(p).get()`, `.set()`, `.update()` | `rtdb.*` |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-020 | Every script call that reads or changes remote data MUST be carried out by invoking a registered command through the engine (ARC-030, ARC-033), so that the safety policy, the cost meter, the activity log and undo apply exactly as they do to the same action in the interface. | M9 | U, E |
| SCR-021 | The Firestore API MUST offer, on a ready `db` bound to the run's connection and database: collection, document and collection-group references; get, list and `getAll`; `listCollections`; queries with every operator, order, limit, cursor and projection the query builder supports (FS-040 to FS-047); count, sum and average aggregations; create, set (with merge), update and delete; atomic batches; `FieldValue` (server time, increment, array union, array remove, delete), `Timestamp`, `GeoPoint`, `FieldPath` and vector values; and `database(id)` for another database of the same connection. | M9 | U, C |
| SCR-022 | The Firestore API SHOULD offer `runTransaction`, carried out with `beginTransaction` and `commit` and retried on contention (KC-139). | M9 | C |
| SCR-023 | On an Enterprise database the Firestore API MUST offer pipeline queries (`db.pipeline()`) through the command that runs them in the interface (FS-194). | M9 | C |
| SCR-024 | The Authentication API MUST offer listing, getting a user by ID, email or phone number, creating, updating, disabling, deleting and setting custom claims, through the `auth.users.*` commands. It is available as `auth` and as `admin.auth()`. | M9 | U, C |
| SCR-025 | The Cloud Storage API MUST offer listing objects by prefix, reading and changing metadata, downloading an object's content into the script up to a limit (32 MiB by default), uploading content the script holds, copying, moving and deleting, through the `storage.objects.*` commands, and only for buckets in the connection's resource set (SEC-027). | M9 | U, C |
| SCR-026 | The Realtime Database API MUST offer `rtdb.ref(path)` with get (shallow and by range), set, update, push and remove, and the queries of the Realtime Database query panel, through the `rtdb.*` commands, and only for instances in the connection's resource set (SEC-027). | M9 | U, C |
| SCR-027 | A generic call MUST invoke any registered command by ID with JSON parameters under the rules of SCR-020, so that commands without a named API, including those added after M9, are reachable. It MUST NOT reach a command declared `interactive_only` (ARC-039): one that changes connections, credentials, settings, automation settings or the activity log; that changes a read-only mark, an environment tag, a resource set or masking rules; that hands out a credential for someone else to use (SEC-116); or that is local and requires a confirmation. | M9 | U |
| SCR-028 | Instead of bundled third-party packages, FireCraft MUST provide helper functions: identifiers (UUID versions 4 and 7, KSUID, NanoID, 20-character Firestore-style IDs, Realtime Database push IDs; KC-149), random numbers from the `Random` port, dates (parse with the formats of JOB-231, format by pattern, add, subtract, compare, convert between time zones), CSV (parse a string to records and records to a string, with the options of JOB-227), object helpers (get and set by path, pick, omit, group, chunk, unique, sort by key), base64 and hex, SHA-256, and decoding a JWT without verifying it. | M9 | U |
| SCR-029 | `require` and `import` of the Firebase Admin SDK's module names, and of the Firestore client library's, MUST resolve to FireCraft's API. Any other module name MUST fail before the run with a message that names the helper to use instead, where one exists. | M9 | U |
| SCR-030 | Setup code common in pasted snippets MUST be tolerated: app initialization, credential loading from a key file or the environment, and `dotenv` configuration become no-ops bound to the run's connection, and no file is read. If the code names a project ID that differs from the run's connection, the run MUST stop before any request, naming both projects. | M9 | U, E |
| SCR-031 | An error from a script call MUST carry the FireCraft error category (ARC-050) and the service's message, and the console MUST show the line of the script that made the call. | M9 | U, UI |
| SCR-032 | When a run ends, its summary MUST show the reads, writes, deletes and bytes it caused, counted by the meter's rules (FS-140 to FS-142), and, when a result is empty, the paths and queries that were read. | M9 | U, UI |

## 7. Running scripts safely

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-040 | A run MUST be bound to its editor tab's connection and database. The user MAY add allowed connections before the run; a switch call (`useConnection(name, {database})`) succeeds only for an allowed connection, fails before any request otherwise, and each switch is printed in the console with the connection's environment tag. | M9 | U, UI |
| SCR-041 | A script editor tab MUST start with writes off. Write calls then fail before any request with a message that says how to turn writes on, which the user does per tab and connection, next to the environment tag. A read-only connection refuses writes whatever this setting (SEC-050). | M9 | U, UI |
| SCR-042 | Before the first write to a connection in a run, the engine MUST apply the safety policy to the run as a whole, with the run's write budget (default 100 items) as the count: one confirmation per run and connection, as SEC-052 requires for that count. A run that reaches its budget pauses and asks, and a destructive call that needs its own confirmation pauses the run until the user answers. | M9 | U, E |
| SCR-043 | Each run MUST create one activity log entry that names the script (library name or content hash), its connections and its time, with a child entry for each write command. Undo of the run undoes its children newest first, within the capture limit (JOB-130, JOB-135). | M9 | E |
| SCR-044 | A run MUST be startable in **dry-run** mode: every write call is collected instead of sent and returns a simulated result, reads still happen and are counted, and at the end the collected writes are listed with the before state where it was read. The console MUST state that later reads in the run do not see the collected writes. | M9 | U, E |
| SCR-045 | After a dry run the user SHOULD be able to send exactly the collected writes as a job, each conditional on its document being unchanged since the dry run read it (JOB-092), without running the script again. | M9 | C, E |
| SCR-046 | A `pause(label, value)` call MUST stop the run, show the label and value, and offer Resume and Cancel; `Mod+Enter` resumes. In the CLI a pause prompts on a terminal and, without a terminal, fails unless `--no-pause` was given. | M9 | UI, E |
| SCR-047 | The console MUST show `console.log`, `info`, `warn`, `error` and `table` output with levels and times, show values as expandable typed trees that recognize Firestore types, and offer filter, clear, copy and save to file. It keeps the last 10,000 lines by default and says when older lines were dropped. | M9 | UI |
| SCR-048 | The value a script returns MUST be shown in the table, tree and JSON views (FS-020). Documents, query results and arrays of documents are shown as documents with their paths, including collection-group results. | M9 | UI |
| SCR-049 | The user MUST be able to export a shown result with the formats of spec 011 (JOB-060), to chart it with the charts of results (M8), and to open returned documents as an editable result set whose edits go through the usual commands. | M9 | UI, E |
| SCR-050 | Top-level variables of a script MUST be kept between runs in the same editor tab until the user resets them, and the tab MUST show that state is kept. | M9 | U, UI |
| SCR-051 | Several editor tabs MUST be able to hold runs at once, one run per tab. A running script appears in the status bar's activity summary and can be stopped from there. | M9 | UI |

## 8. Editor, files and library

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-060 | The script editor MUST offer syntax highlighting for JavaScript and TypeScript, line numbers, bracket matching, undo and redo, find and replace, a line-wrap toggle, `Mod+Enter` to run, and completion of script API names and parameters from the same definitions that describe the API, and of field names from loaded documents. | M9 | UI |
| SCR-061 | A **Format** action MUST reformat JavaScript and TypeScript in one common style, offline (KC-137). | M9 | U |
| SCR-062 | The user MUST be able to open, save and save as `.js`, `.mjs` and `.ts` files, with a marker for unsaved changes. On the web this uses the browser's file picker or a download, as the capability matrix records. | M9 | UI, W |
| SCR-063 | The content of every editor tab MUST be kept in the local store, encrypted (spec 004), per connection and database, and restored when the app starts, until the user closes the tab. | M9 | U |
| SCR-064 | The user MUST be able to save scripts in a **script library** under a name, with a description and a kind (standalone, or a transform for a named job type), and to list, search, open, duplicate, rename, delete, export and import them. The library is part of the settings export (LOC-045) and of settings sync to the user's own project once that exists (M11). | M9 | UI, U |
| SCR-065 | FireCraft SHOULD ship example scripts: filtering by timestamp, statistics over a collection, renaming a field with batched writes, copying documents between databases or into an emulator, joining two collections, counting users, and pausing to check a count before deleting. | M9 | R |
| SCR-066 | A reference of the script API, generated from the definitions that drive completion, MUST be readable in the app without a network connection. | M9 | UI |

## 9. Scripts inside jobs

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-070 | The user MUST be able to attach a per-item transform to these jobs: Firestore export, import, transfer and bulk change (as a computed value or a whole-document change), Authentication user import and export, and Realtime Database import, export and child update. The transform receives the item (path, ID, data and metadata) and returns the changed item, or a skip marker. | M9 | U, E |
| SCR-071 | A transform MUST NOT write. Write calls inside it are rejected; it may read through the script API, within the job's request budget and counted by the meter, and use the helpers. The job writes only what transforms return, under the job's plan and the safety policy. | M9 | U |
| SCR-072 | Before a job runs, the user MUST be able to test its transform on a sample, 10 items by default, with writes disabled, seeing the before and after of each item, console output and errors. | M9 | UI, E |
| SCR-073 | The plan MUST ask what happens when a transform fails or exceeds its per-item time limit (2 seconds by default): skip the item and report it (JOB-005), or stop the job. | M9 | UI, E |
| SCR-074 | Masking (JOB-257) MUST run before a transform in export and transfer, so that a transform never receives the unmasked value of a masked field. | M10 | U |
| SCR-075 | The plan MUST show the transform's name and a hash of its code. A job resumes only with the same code; if the code changed, resuming needs the user to confirm the new hash. | M9 | U, UI |
| SCR-076 | A dry run of a job with a transform (JOB-007) MUST run the transform on every item. | M9 | E |

## 10. Saved job definitions

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-080 | The user MUST be able to save the parameters of any job as a named definition: kind, sources, destination, options, transform (by content) and scope, which is one connection, one database, a collection pattern with wildcards, or any connection. | M9 | U, UI |
| SCR-081 | Saved definitions MUST be listed in the Jobs panel, the navigator for their scope, and the command palette, and the user MUST be able to run, edit, duplicate and delete them. | M9 | UI |
| SCR-082 | Running a saved definition MUST show its plan again (JOB-006) and pass the safety policy anew (JOB-012). In the CLI it needs the flags of SEC-059. | M9 | E |
| SCR-083 | A definition MAY declare typed parameters and wildcard path segments that are asked for at each run, with the typed editors of FS-057. | M9 | UI, U |
| SCR-084 | A definition MUST be exportable and importable as a file that contains no credentials and names connections only by name and project ID; on import the user maps each to a local connection, and the file is validated before use (SEC-065). | M9 | U |
| SCR-085 | A saved definition MUST be runnable by name from the CLI and the automation interface. | M9 | E |
| SCR-086 | A saved definition MUST be able to carry a schedule: an interval, or a daily or weekly time. A scheduled job runs only while the app is open, shows when it will next run, and passes the safety policy at every run; a run that needs a confirmation waits for the user and is never confirmed by the schedule. The interface MUST also show the CLI command that runs the definition, so that the operating system's own scheduler can start it (SCR-085). | M9 | U, E |

## 11. Network and file access from scripts

These are the user-approved means that SCR-010 allows. Network access follows owner decision
OD-12: data leaves the device only for destinations the user chose, shown before anything is sent.
File access is settled in the form below: the user grants each file, or on desktop one folder, during
or before the run, and the grant ends with the run.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-090 | A script MUST be able to read a file only through a call that shows the system's (or browser's) file picker to the user during the run, from files the user attached to the run before it started, or, on desktop, inside a folder granted to the run (SCR-093). The script receives the content and a display name, never a path it can use to reach files outside what was granted. | M9 | U, UI |
| SCR-091 | A script MAY write a file only through a call that shows a save dialog, inside a folder granted to the run (SCR-093), or, in the CLI, to a path given with `--output`. Each file written is listed in the console. | M9 | U, UI |
| SCR-092 | Outbound HTTP from a script MUST be offered, and only as follows: off by default; the user approves HTTPS origins for one library script, each shown in full; the approval is tied to the script's content hash and asked again when the script changes; requests to any other origin, to any host on the egress allow list (SEC-020), or carrying FireCraft credentials fail before a connection is opened; responses are bounded (20 MiB by default); and every request is listed in the console. It is allowed only after the change to the egress allow list (SEC-020) has passed its deep security review (OD-12). | M9 | U, R |
| SCR-093 | On desktop the user MAY grant a run one folder through the system folder picker. Inside it the script may list, read and write files by relative path; a path that leaves the folder, by `..`, an absolute path or a link, is refused. The grant ends with the run and is listed in the console. Folder grants are not offered on the web. | M9 | U, UI |

## 12. Command line

Every command is already available from the CLI (PRD-020, ARC-035), and the CLI enforces the
safety policy with explicit flags (SEC-059). This section adds what makes the CLI pleasant to use.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-100 | The CLI MUST offer a short form of every command derived from its ID (`firecraft firestore documents get orders/o1`), with the main resource as a positional argument and the other parameters as flags generated from the command's schema, and help text from its title and summary. Invoking by ID with JSON parameters (ARC-035) remains available. | M9 | E |
| SCR-101 | The CLI MUST offer output as `text` (aligned columns), `json`, `jsonl` (one item per line, streamed as items arrive) and `csv`. The default is `text` on a terminal and `json` otherwise. Errors are written to standard error, as JSON when the output is not `text`. | M9 | E |
| SCR-102 | The CLI MUST use stable, documented exit codes: 0 success; 1 failure not listed below; 2 usage error; 3 authentication or permission failure; 4 not found; 5 conflict or failed precondition; 6 refused by the safety policy or a required confirmation flag missing; 7 completed with failed or skipped items; 130 interrupted by the user, with the job's checkpoint saved. | M9 | E |
| SCR-103 | The CLI MUST read defaults from environment variables: `FIRECRAFT_CONNECTION`, `FIRECRAFT_DATABASE`, `FIRECRAFT_RTDB_INSTANCE`, `FIRECRAFT_BUCKET`, `FIRECRAFT_OUTPUT` and `FIRECRAFT_LOG`, and honor `NO_COLOR`. Flags override them. None of them carries a credential. | M9 | E |
| SCR-104 | `firecraft completion <shell>` MUST print a completion script for bash, zsh, fish and PowerShell (KC-142) that completes commands, flags and the names of saved connections. | M9 | E |
| SCR-105 | List and query commands MUST return 50 items by default, set with `--limit`; `--all` returns everything. On a terminal a read above the PRD-015 threshold asks to continue; without a terminal it needs `--yes-large-read`. | M9 | E |
| SCR-106 | A job started from the CLI MUST run in the foreground and report progress on standard error (as JSON events with `--progress json`, silent with `--quiet`). `Ctrl+C` cancels within one second and saves the checkpoint, and `firecraft jobs resume <id>` continues it. Every writing job accepts `--dry-run` (JOB-007). | M9 | E |
| SCR-107 | On desktop the Help menu MUST offer to install the CLI on the user's `PATH`, without administrator rights where the platform allows (KC-143), showing exactly what it changes, and to remove it again. | M9 | M, E |
| SCR-108 | The CLI MUST offer `firecraft open <link or path>` to open the app at a resource, and `firecraft config get`, `set` and `list` for settings. | M9 | E |
| SCR-109 | While the desktop app is running, the CLI MUST hand its commands to the app over a local channel that only the same operating-system user can open (KC-201), instead of failing (ARC-045). The CLI is the user's own tool, not an automation client: its confirmations are the flags of SEC-059, the switches of SCR-122 do not apply to it, and the app shows each handed-over command in its activity summary. The channel is separate from the automation server and exists whether that server is on or off. If it cannot be opened, the command fails at once with a message that the app is running and holds the store. | M9 | E |
| SCR-110 | `firecraft script run <file>` MUST run a script with options for connection, allowed connections, writes on, write budget, dry run, time limit and named arguments that the script reads as `args`. Console output goes to standard error and the result to standard output in the chosen format. | M9 | E |

## 13. Local automation interface

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-120 | FireCraft MUST offer an automation server that speaks the Model Context Protocol (KC-140): over standard input and output when started with `firecraft mcp serve`, and over an HTTP listener inside the desktop app. Both are off until the user turns them on. | M9 | E |
| SCR-121 | The server MUST expose registered commands as tools, named from their IDs, with input schemas from their parameter schemas and descriptions from their summaries. It MUST NOT expose a command declared `interactive_only` (ARC-039), which covers every command that SCR-027 keeps from scripts. | M9 | U |
| SCR-122 | Read tools and write tools MUST be switchable separately, with write tools off by default. The user chooses which connections the server may use (none until chosen); write tools on a Production connection need a separate, per-connection opt-in. | M9 | U, UI |
| SCR-123 | Every tool call MUST pass through the engine and the safety policy. A confirmation that SEC-052 or SEC-053 requires is shown to the user in the app and MUST NOT be satisfiable by any parameter the client sends; where no app is open to ask, the call is refused with exit category 6 and the reason. | M9 | U, E |
| SCR-124 | The HTTP listener MUST bind only to loopback addresses on a port the user can set, MUST require a bearer token of at least 256 random bits drawn from the `Random` port and kept in the vault, and MUST reject a request whose `Host` is not a loopback name or whose `Origin` is present and not allowed (KC-148). The token MUST be shown once, when it is generated or regenerated, with an explicit copy action, and never again (SEC-001); the user can regenerate it at any time. | M9 | U, R |
| SCR-125 | Activity log entries caused by automation MUST name the transport and the client name it reports. The status bar MUST show that the server is on and how many clients are connected, and the user MUST be able to stop it at once. | M9 | UI, E |
| SCR-126 | The server MUST offer resources for connections (name, environment tag, read-only flag), saved queries, saved job definitions and library scripts, and MAY offer prompts for common tasks. | M9 | U |
| SCR-127 | Tool results MUST be paged with cursors, with a default cap of 100 items and 1 MiB per result. The settings that turn the server on MUST state that data returned to a client leaves FireCraft's control. | M9 | U, UI |
| SCR-128 | The settings MUST show ready-to-copy configuration for common clients: the standard-input command and the HTTP address with a token placeholder. | M9 | UI |
| SCR-129 | The HTTP listener SHOULD also accept the protocol's older HTTP transport for clients that have not moved to the current one (KC-140). | M9 | E |
| SCR-130 | The HTTP listener MAY offer HTTPS with a certificate generated on the device. | M9 | U |
| SCR-131 | Jobs started through the automation server MUST appear in the Jobs panel with their origin, and the job commands (`jobs.get`, `jobs.pause`, `jobs.cancel`) MUST be available as tools. | M9 | E |
| SCR-132 | The automation server MUST NOT announce itself on the local network. | M9 | U, R |

## 14. Platform differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SCR-140 | Scripts, transforms and saved jobs MUST work on desktop and web alike (SCR-005). The CLI and the automation server are desktop-only, and file access follows the capability matrix. | M9 | W, E |
| SCR-141 | The capability matrix (ARC-046) MUST gain rows for: scripts (both, subject to KC-135), the automation server over standard input and output (desktop), the automation HTTP listener (desktop; a browser page cannot listen), CLI installation (desktop), script file access (picker on both) and a folder granted to a script run (desktop only; SCR-093). | M9 | U |

## 15. Commands

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `scripts.run` | The effect of the requests it issues; declared `destructive`, and also `external` when the script has approved origins (SCR-092) | job | Per child entry, newest first, within the capture limit (SCR-043) |
| `scripts.test_transform` | read | call | — |
| `scripts.apply_dry_run` | The effect of the collected writes | job | As the writes it sends, within the capture limit (SCR-045) |
| `scripts.format` | local | call | — |
| `scripts.library.list` / `scripts.library.get` | local | call | — |
| `scripts.library.save` | local | call | Not logged; the script can be edited or deleted |
| `scripts.library.delete` | local, confirm required | call | Not restorable |
| `scripts.library.export` / `scripts.library.import` | local | call | Import: the imported scripts can be deleted |
| `scripts.drafts.clear` | local, confirm required | call | Not restorable |
| `jobs.definitions.list` / `jobs.definitions.get` | local | call | — |
| `jobs.definitions.save` | local | call | Not logged; the definition can be edited or deleted |
| `jobs.definitions.delete` | local, confirm required | call | Not restorable |
| `jobs.definitions.export` / `jobs.definitions.import` | local | call | Import: the imported definitions can be deleted |
| `jobs.definitions.run` | The effect of the definition's job | job | As that job |
| `automation.server.start` / `automation.server.stop` / `automation.server.status` | local | call | — |
| `automation.settings.update` | local | call | — (never exposed as a tool, SCR-121) |
| `automation.token.regenerate` | local, confirm required | call | Not restorable; clients need the new token |
| `app.cli.install` / `app.cli.uninstall` | local | call | Each reverses the other (desktop only) |

`firecraft completion` and `firecraft mcp serve` are entry points of the CLI binary, not registered
commands: the first prints text and the second hosts the server that exposes commands.

## 16. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| SCQ-1 | Knowledge check needed (KC-135): which pure-Rust JavaScript interpreter is suitable (language coverage, an interrupt hook for SCR-013, a heap limit for SCR-012, maintenance, license), and whether it builds for WebAssembly at an acceptable size. Decides SCR-001 and SCR-005; ADR-0010 is Proposed until this is answered. | M9 |
| SCQ-2 | Knowledge check needed (KC-136): how TypeScript types are removed in Rust (a parser and transformer crate, or a minimal stripper), whether positions are preserved, and the cost in binary size. Decides SCR-002. | M9 |
| SCQ-3 | Knowledge check needed (KC-137): which Rust formatter for JavaScript and TypeScript can be embedded and built for WebAssembly. Decides SCR-061. | M9 |
| SCQ-4 | Knowledge check needed (KC-138): which Admin SDK names scripts in the field rely on, in the namespaced and the modular styles, so that SCR-021 to SCR-029 cover them. | M9 |
| SCQ-5 | Knowledge check needed (KC-139): how transactions behave over REST (lock and retry semantics, time limits), for SCR-022. | M9 |
| SCQ-6 | Outbound HTTP from scripts (SCR-092) rests on OD-12. Still open: the deep security review of the egress allow-list change (SEC-020), which must pass before SCR-092 is implemented. | M9 |
| SCQ-7 | Design question for the stage review: how a folder grant (SCR-093) refuses links that leave the folder on Windows and macOS, so that the check cannot be raced. | M9 |
| SCQ-8 | Knowledge check needed (KC-140, KC-141): the current Model Context Protocol revision and transports, and whether a maintained Rust implementation with an allowed license exists. | M9 |
