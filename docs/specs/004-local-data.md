# 004 · Local data

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

"All data stored locally" is a headline promise. This document makes it precise: exactly what
FireCraft writes to the device, where, how it is encrypted, how long it is kept, and how the user
sees, moves and erases it. The cryptographic design is justified in
[ADR-0005](../decisions/0005-credential-and-data-protection.md), the record envelope and key
layout in [ADR-0013](../decisions/0013-record-envelope-key-generations-and-store-key-layout.md), and
the storage engine in
[ADR-0006](../decisions/0006-local-store.md).

## 2. What is stored, and what is not

| Record family | Contents | Holds remote data? | Kept | In a settings export |
| --- | --- | --- | --- | --- |
| Settings | Appearance, behavior, safety thresholds, privacy choices | No | Until changed | Yes |
| Connections | Name, project ID, hosts, environment tag, read-only flag, principal email, a reference to the credential | Identifiers only | Until removed | Yes, without credentials |
| Credentials | Service account private keys and refresh tokens, as described in section 4; the masking key (JOB-255), the automation token (SCR-124) and the API keys of model endpoints (AST-005). On the web only under a passphrase (SEC-078) | Secrets | Until the connection is removed | **Never** |
| Workspace session | Open windows with their tabs, splits, column layouts and selections | Paths and identifiers | Until closed or reset | Optional |
| Saved queries | Named query definitions, which may contain literal values | Possibly | Until deleted | Yes |
| Query history | Recent query definitions per connection and database (last 100) | Possibly | 30 days | No |
| Known names | Collection, bucket and instance names seen, used for completion | Identifiers only | 30 days after last seen | No |
| Activity log | What was changed, where, when, by which credential, with what outcome | Paths and summaries | 30 days or 500 MiB | On request |
| Undo snapshots | The state of items before FireCraft changed them | **Yes** | With their log entry; can be turned off | Only on explicit request |
| Jobs | Plans, progress, checkpoints (positions and identifiers), reports | Identifiers only | 30 days | No |
| Sync state | The sync target, and the time and hash of the last sync per section (LOC-058) | Identifiers only | Until sync is turned off | No |
| Bookmarks | Connection, path and display name of each bookmarked item (UX-327) | Identifiers only | Until deleted | Yes |
| Saved workspaces | Named sets of tabs, splits and connections (UX-330) | Paths and identifiers | Until deleted | Yes, unless marked local-only |
| Dashboards | Widget definitions, layout and refresh settings (DSH-001), which may contain literal query values and notes | Possibly | Until deleted | Yes |
| Assistant endpoints | Kind, host and model of each model endpoint (AST-002); the API key is kept with the credentials | Identifiers only | Until removed | Yes, without keys |
| Assistant conversations | Messages, context items and tool results (AST-090) | **Yes** | 30 days; can be turned off | **Never** |
| Assistant request log | Each payload sent to a model endpoint (AST-091) | **Yes** | As conversations | **Never** |
| Saved views and filters | Named states of a data view (UX-213), column layouts and previews per resource pattern (UX-101, UX-209) and named user filters (AU-204); a filter may contain literal values | Possibly | Until deleted | No |
| Script approvals | The HTTPS origins approved for a library script, with the script's content hash (SCR-092) | Identifiers only | Until the script changes or is deleted | **Never** |
| Dialog options | The options last used in job dialogs per scope, and the last folder used (JOB-202, RT-236) | Identifiers only | Until reset | No |
| Schema analyses | Field paths, types and counts found by a schema analysis, and schemas the user attached to a collection pattern (FS-291, FS-293) | Field names only; never values | Until deleted | No |
| Index review marks | Which index review findings the user marked as reviewed, per database (FS-241) | Identifiers only | Until deleted | No |
| Rules history | The last 50 Realtime Database rules texts read or published, per instance (RT-238) | **Yes** | Until deleted, or 50 per instance | No |
| Usage history | Daily counts of reads, writes, deletes and bytes per connection, database, service, collection or path, and source (PRD-051, PRD-052) | Identifiers only | 30 days | No |
| Script drafts | The content of open script editor tabs, per connection and database (SCR-063) | Possibly | Until the tab is closed | No |
| Script library | Named scripts with description and kind (SCR-064) | Possibly | Until deleted | Yes |
| Saved job definitions | Named job parameters and transforms, connections named by name and project ID (SCR-080) | Possibly | Until deleted | Yes, without credentials |
| Masking rules | Detectors, field paths and excluded collections per connection (JOB-254) | Identifiers only | Until deleted | Yes |
| Logs | Redacted diagnostic log ([ARC-080](002-architecture.md)) | No | 5 files of 2 MiB | No |

The families added for stages M7 and later (rules history, schema analyses, index review marks,
assistant conversations and the assistant request log among them) each pass the deep security
review of LOC-001 when their stage is refined (REL-006), before anything is stored.

**Never stored:** query results, documents, user records, file contents, access tokens, or anything
the user did not change. These live in memory while a view is open and are gone when it closes
([SEC-091](003-security-privacy.md)).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-001 | FireCraft MUST persist only the record families in the table above. Adding a family, or adding remote data to one, is a specification change that requires a deep security review. A family whose feature is due in a later stage MUST NOT be created before that stage, and **Settings → Data** lists only the families the running build can write. | M1 | R, U |
| LOC-002 | **Settings → Data** MUST show every record family with its item count, the total size of its stored values (keys and values as written), and its retention, and offer to clear each one separately. The engines cannot report a size on disk per family. | M1 | UI |

## 3. Where it is stored

| Platform | Store | Logs |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\FireCraft\store\` | `%LOCALAPPDATA%\FireCraft\logs\` |
| macOS | `~/Library/Application Support/io.github.georgemilroy.firecraft/store/` | `~/Library/Logs/FireCraft/` |
| Linux (from M11) | `$XDG_DATA_HOME/firecraft/store/` (default `~/.local/share/firecraft/store/`) | `$XDG_STATE_HOME/firecraft/logs/` (default `~/.local/state/firecraft/logs/`) |
| Web | An IndexedDB database named `firecraft`, private to the origin that served the app | In memory only |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-005 | On desktop, FireCraft MUST write only inside the locations above, the system temporary directory for files it deletes before exit, and paths the user chose in a file dialog. | M1 | U, R |
| LOC-006 | On Windows the store MUST live under the local, non-roaming application data folder so that it is not copied to other machines by profile roaming. | M1 | U |
| LOC-007 | On macOS and Linux the store and log directories MUST be created with mode 0700 and their files with mode 0600, given in the call that creates them, so that none exists for a moment with a wider mode (KC-333); a directory or file found with a wider mode is corrected, and the log says so. On Windows they inherit the access list of the user's local application data directory, and FireCraft adds no entry to it; a test MUST check on the build machine that no entry of the store directory grants access to `Everyone`, `Users` or `Authenticated Users`. An administrator can widen that access list, so saved data is protected by LOC-010 and not by the access list; spec 003 names this among the risks that remain. The Windows part is looked at again when KC-346 is settled. | M1 | U |
| LOC-008 | On the web FireCraft MUST use only IndexedDB at its own origin. It MUST NOT use cookies, `localStorage` for anything but non-sensitive interface state needed before the store opens, or any storage shared across origins. | M1 | W, R |
| LOC-050 | On Linux the store MUST live under `$XDG_DATA_HOME/firecraft/store/` (default `~/.local/share/firecraft/store/`) and the logs under `$XDG_STATE_HOME/firecraft/logs/` (default `~/.local/state/firecraft/logs/`); LOC-005 and LOC-007 apply there. | M11 | U |

## 4. Encryption

Every value written to the store is encrypted with authenticated encryption under a key that
belongs to its record family. Where those keys come from differs by platform, and nothing above
the `KeyProtector` port sees the difference (ARC-023).

```text
desktop
  device-bound key (256-bit, random, held in the OS keychain)
     │  HKDF-SHA-256, one label per purpose (LOC-019)
     ├─ one record key per family and generation (AES-256-GCM)
     ├─ index key (HMAC-SHA-256, for keyed hashes of names)
     └─ meta key (AES-256-GCM, for the store's own records)

web
  keys generated inside WebCrypto: script can use them, never read them
     ├─ one record key per family and generation (AES-256-GCM)
     ├─ index key (HMAC-SHA-256)
     └─ meta key (AES-256-GCM)
  kept as key objects in IndexedDB; once a passphrase is set, kept only
  wrapped under a key derived from it (SEC-078)

record          = 0x01 ‖ nonce ‖ ciphertext ‖ tag            (LOC-011, ADR-0013)
associated data = len ‖ family id ‖ len ‖ store key ‖ len ‖ schema version
                  (each len a 32-bit unsigned big-endian integer)
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-010 | Every stored value MUST be encrypted with AES-256-GCM under the key of its record family. On desktop the family keys are derived from the device-bound key with HKDF-SHA-256 and a distinct, versioned label per family; on the web they are generated by WebCrypto as keys that script cannot read. Nothing is written in plaintext except the logs, which contain no secrets or remote data by construction (SEC-040). | M1 | U, R |
| LOC-011 | The associated data of each record MUST bind the ciphertext to its record family, its key in the store and its schema version, so that a record moved or swapped on disk fails authentication. The associated data MUST be the concatenation of the family identifier, the store key and the schema version, each preceded by its length as a 32-bit unsigned big-endian integer; the schema version is itself a 32-bit unsigned big-endian integer. A stored record is `0x01 ‖ nonce ‖ ciphertext ‖ tag`, where the first byte is the envelope version (ADR-0013), sealed with the AES-256-GCM of LOC-010 (ADR-0005). | M1 | U |
| LOC-012 | A nonce MUST never be reused under one key. Nonces are 96 random bits from the `Random` port. Each family's pointer record MUST hold a count of the records sealed under its generation's key. The count is raised in steps of 65,536 and written durably *before* the seals it covers are made, so that a crash can only make it too high. Before the count reaches 2^31 the family MUST be rewritten into a new generation under that generation's key, as in a migration (LOC-021). The analysis is written down in ADR-0005 and ADR-0013. | M1 | R, P |
| LOC-013 | Store keys and index entries, which are visible without decryption, MUST NOT reveal project IDs, resource paths, email addresses or data values. Lookups by such attributes use HMAC-SHA-256 under a dedicated index key, derived on desktop and generated on the web like the family keys. | M1 | U, R |
| LOC-014 | On the web, all encryption, decryption, signing and keyed hashing MUST be performed by WebCrypto with keys that script cannot read, so that application code never holds the bytes of a stored key (SEC-003). Two inputs cannot avoid passing through application code, and are discarded as soon as they have been used: the text of a service account key while it is imported, and the passphrase with the key derived from it while unlocking. | M1 | W, R |
| LOC-015 | A record that fails authentication MUST be reported to the user and set aside. It MUST NOT crash the app, and MUST NOT be silently replaced. | M1 | U |
| LOC-016 | If the device-bound key is missing or unusable (a reset keychain, a store copied to another machine), or a passphrase has been forgotten, FireCraft MUST say that the saved data cannot be read, and offer to start fresh. There is, by design, no way to recover saved credentials without the key or the passphrase. | M1 | E, UI |
| LOC-017 | On desktop the keychain item holding the device-bound key MUST stay on this device. On Windows the credential MUST be written with local-machine persistence, never the kind that roams with the user's profile (KC-092, KC-327, KC-328); on macOS the item MUST be in the file-based keychain of the user's login, which is never synchronized (KC-330, KC-331, KC-332; ADR-0014). A test reads back the stored item's persistence on Windows and, on macOS, that the item is found through the file-based keychain's interface. Test builds MUST use a keychain service name of their own, so that no test reads, changes or deletes the item of an installed FireCraft (SEC-002), and remove what they wrote. The desktop app and the CLI MUST both be able to use the item; until KC-093 is settled, the system may ask the user once when the CLI first reads it. | M1 | U, R |
| LOC-018 | Cryptographic primitives MUST come from established, maintained libraries or the platform. FireCraft MUST NOT implement a primitive itself. | M1 | R |
| LOC-019 | Key labels and store keys MUST follow one layout, recorded in ADR-0013 and changed only with a schema version. On desktop, keys are derived with HKDF from the device key, with the `info` values `firecraft/v1/family/<family id>/g<generation>`, `firecraft/v1/index` and `firecraft/v1/meta`; on the web each generation's key is generated as LOC-010 says. Store keys are `<family id>/g<generation>/<keyed hash of the natural key>`, or `<family id>/g<generation>/<ordered suffix>` for families read in order, where the suffix reveals nothing but order. A pointer record `<family id>/current` names the live generation. Generations start at 1. | M1 | U, P |
| LOC-059 | Before the web vault is written, the web key design of ADR-0005, with and without a passphrase, MUST be built as a small prototype against WebCrypto and IndexedDB in Chromium, Firefox and Safari, and its result kept as an evidence record (QA-038): that a non-extractable key kept in IndexedDB still works after a reload and cannot be exported (KC-084), that every request of a transaction is placed as KC-089 allows, that keys are wrapped and unwrapped as KC-091 states, and that a service account key is imported for signing only and signs a JWT that verifies (KC-337). This record is the proof of LQ-4. | M1 | R |

## 5. Schema and migration

M0 left nothing stored (settings lasted for the session only), so M1 has no migration from M0.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-020 | Every record family MUST carry a schema version, listed in one append-only registry file in the repository ([QA-022](012-quality-engineering.md)). Each line of `registries/store-schemas.txt` MUST be `<family id>/v<version>`: the family id is lower-case ASCII letters, digits and underscores, starting with a letter, and the version is a positive decimal integer without a leading zero, starting at 1. | M1 | U |
| LOC-021 | An app version MUST migrate a store written by any earlier released version. A family is migrated by writing its new generation beside the old one (LOC-019) and then switching its pointer record last, so that an interrupted migration leaves the old generation intact (ARC-024). Tests MUST migrate a saved fixture of every released store version. The first released schema of every family is version 1; M0 stored nothing, so there is no earlier store to migrate. Until a family has a second released version, the migration path MUST be proven with a test-only family that has versions 1 and 2 and a fixture written at version 1. | M1 | U, E |
| LOC-022 | Before migrating, FireCraft MUST keep a copy of the store until the migrated store has been opened successfully once. The copy MUST be written inside the store directory as `premigration/` (on the web, a second IndexedDB database named `firecraft-premigration`), MUST be erased by **Erase all data**, and if it cannot be written the migration MUST NOT start and the app MUST say why. | M1 | E |
| LOC-023 | An app that finds a store written by a *newer* version MUST refuse to open it, explain why, and leave it untouched. | M1 | U, UI |

## 6. Durability and limits

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-030 | Writes MUST be atomic. A batch of writes commits together or not at all (ARC-024), and a crash or power loss at any point leaves the store in the state before or after the batch, never in between. The IndexedDB adapter MUST open write transactions with durability `strict`, and MUST NOT wait for anything but an IndexedDB request inside a transaction (KC-089, KC-335, KC-336); the desktop engine commits with its immediate durability (KC-334). Because no test can observe a flush to the storage medium, its evidence record (QA-038) cites the guarantees each engine documents for these settings. | M1 | U, R |
| LOC-031 | The store MUST have at most one writing instance at a time ([ARC-045](002-architecture.md)). | M1 | E, W |
| LOC-032 | Retention MUST be enforced at start-up and at least daily while running: expired query history, known names, jobs, log entries, undo snapshots, usage history, assistant conversations and the assistant's request log are deleted. | M2 | U |
| LOC-033 | When the store approaches its size limit (default 1 GiB on desktop; the browser's quota on the web), FireCraft MUST delete the oldest undo snapshots first, then the oldest activity entries, and tell the user what was removed. It MUST NOT delete connections, credentials, settings or saved queries to make room. | M2 | U, UI |
| LOC-034 | The request for persistent storage on the web is held by SEC-077, and MUST be made as that row says. | M1 | W, UI |

## 7. The user's control

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-040 | The user MUST be able to export settings, connections (without credentials) and saved queries to one JSON file, and import such a file on another device or platform, choosing what to bring in. | M1 | E |
| LOC-041 | After importing connections, each one MUST be shown as needing its credential, with the action to add it. | M1 | UI |
| LOC-042 | The user MUST be able to clear each record family separately and to **erase all data** ([SEC-092](003-security-privacy.md)). | M1 | E |
| LOC-043 | Uninstalling on desktop SHOULD offer to remove the store and the keychain item. The user guide MUST say where both are, for manual removal. | M13 | M |
| LOC-044 | Every default in this document (retention periods, sizes, whether undo snapshots are kept) MUST be changeable in Settings. | M2 | UI |
| LOC-045 | The settings file of LOC-040 MUST be JSON with the header fields `"firecraft": "settings"` and `"formatVersion": 1`, and the optional sections `settings` (custom shortcuts included), `connections`, `savedQueries`, `savedJobs`, `bookmarks`, `workspaces`, `dashboards`, `scripts`, `maskingRules` and `assistantEndpoints` (without keys). The shape of each section MUST be fixed by a JSON Schema kept at `docs/formats/settings-v1.schema.json` and generated from the code; a test fails when they differ. A file holds only the sections of features the build has. Connection and saved-query identifiers are UUID version 4 strings. Until UX-340 is delivered a reader MUST refuse a file that has a `manifest` member. A reader MUST refuse a newer version with a clear message and read every older one. On import the user chooses the sections; for a connection or saved query whose ID already exists the user chooses skip, replace or add as a copy, with no default; imported settings replace the current values. | M1 | U, E |
| LOC-046 | The commands below MUST be registered (ARC-030). | M1 | U |
| LOC-051 | Settings MUST offer to reset all settings, or one section, to their defaults in one confirmed action that leaves connections, credentials, saved queries and other saved data untouched. | M1 | UI |

| Command | Effect | Confirm | Notes |
| --- | --- | --- | --- |
| `settings.get` / `settings.set` / `settings.reset` | local | none | One setting or all |
| `settings.export` / `settings.import` | local | none | LOC-040, LOC-045; import shows what it will change first |
| `data.summary` | local | none | Record families with counts, sizes and retention (LOC-002) |
| `data.clear` | local | required | One record family (LOC-042) |
| `data.erase_all` | local | required | SEC-092; also the "start fresh" of LOC-016 |
| `usage.history.get` | local | none | PRD-051, PRD-052 |
| `usage.history.clear` | local | required | PRD-051 |
| `settings.sync_configure` | local | none | LOC-052, LOC-056; due in M11 |
| `settings.sync_preview` | read | none | LOC-054; due in M11 |
| `settings.sync_push` | write when creating the target, destructive when replacing it | none | LOC-052, LOC-054; passes the safety policy; due in M11 |
| `settings.sync_pull` | read | none | LOC-054, SEC-115; what it would change locally is shown first; due in M11 |

## 8. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| LQ-1 | Does the Windows keychain backend's size limit matter for a 32-byte key (KC-083)? Closed: no. The limit is 2,560 bytes (KC-083) and the item holds 32 bytes. | M1 |
| LQ-2 | Which library stores the keychain item with local persistence on Windows and outside cloud synchronization on macOS, and what happens to the item when an unsigned macOS build is updated (KC-092, KC-093)? Closed, except the experiment: on Windows `keyring` writes with Enterprise persistence unless local persistence is asked for through `keyring-core` (KC-092, KC-327, KC-328); on macOS it writes to the file-based keychain, which iCloud Keychain does not synchronize (KC-330, KC-331). Still open, as KC-093: whether an item stays usable without a prompt after an ad-hoc signed build is replaced, whether "Always Allow" sticks, and whether the CLI reads the app's item without a prompt, settled by the experiment on a Mac that KC-093 describes. | M1 |
| LQ-3 | Should the desktop log be encrypted as well? Closed: no. The log holds no secret by the redaction rules of spec 003 (SEC-040), and a log the user can read with any editor is worth more to them. | M1 |
| LQ-4 | The web key design, with and without a passphrase (ADR-0005), must be built as a small prototype against WebCrypto and IndexedDB before the web vault is written (KC-084, KC-089, KC-091). Open; it is an exit criterion of M1, proven by the evidence record of LOC-059. | M1 |

## 9. Settings sync

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-052 | The user MUST be able to choose a settings sync target in one of their own connections: an object in a bucket of its resource set, or a document in a Firestore collection. Every write to the target MUST be a command that passes the safety policy, so a read-only connection or resource cannot be a target. | M11 | C, E |
| LOC-053 | Sync MUST use the file format of LOC-045 and carry settings, connections without credentials, saved queries and, where they exist, saved workspaces that are not marked local-only, bookmarks, dashboards, library scripts, saved job definitions and masking rules, chosen per section. It MUST NOT carry credentials, tokens, the masking key, the activity log, undo snapshots, query history, job data, or the assistant's keys, conversations and request log. | M11 | U, R |
| LOC-054 | The user MUST be able to push, pull and preview a sync. A preview MUST list every item that would be added, changed or removed on each side before anything is written. | M11 | UI, E |
| LOC-055 | When both sides changed since the last sync, FireCraft MUST apply the strategy the user chose: ask per item (the default), keep local, keep remote, or keep the most recent change. Connections and saved queries are compared per item, settings per setting. | M11 | U |
| LOC-056 | Sync MUST run only when the user asks or on a schedule the user sets: at start, after local changes, or at an interval or a cron-style time. A scheduled sync that needs a confirmation (SEC-115) waits for the user. | M11 | U, UI |
| LOC-057 | The user SHOULD be able to encrypt the sync file under a sync passphrase (Argon2id as in SEC-004, then AES-256-GCM), so that people who can read the bucket or database cannot read the synced settings. | M11 | U, R |
| LOC-058 | The record-family table of section 2 MUST gain a **Sync state** family: the target, and the time and hash of the last sync per section. It holds identifiers only, is kept until sync is turned off, and is not in a settings export. | M11 | U, R |
