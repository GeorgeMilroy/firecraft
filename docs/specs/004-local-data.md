# 004 · Local data

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-20 |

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
| Credentials | Service account private keys, as described in section 4. For Google sign-in: the OAuth clients the user supplied (name, client ID and secret) and, for each signed-in account, the refresh token, the client it was issued to, the account's `sub` and e-mail address, and the scopes granted (CON-133, CON-135). The masking key (JOB-255), the automation token (SCR-124) and the API keys of model endpoints (AST-005). On the web only under a passphrase (SEC-078) | Secrets | A key until its last connection is removed; a Google sign-in until the account is signed out (CON-132); a client until the user removes it | **Never** |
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

The families that M1 stores have these identifiers (LOC-020) and natural keys, from which their
store keys are formed (LOC-063). None of them is read in order. A family of a later stage is named
here, with its identifier and its natural key or the statement that it is read in order, when its
stage is refined.

| Record family | Identifier | Natural key |
| --- | --- | --- |
| Settings | `settings` | None: the family holds one record, whose natural key is empty (zero bytes) |
| Connections | `connections` | The connection's ID, a UUID version 4 (LOC-045), as its 36-character lower-case hyphenated text, in UTF-8 |
| Credentials | `credentials` | The credential's ID, a UUID version 4 that FireCraft gives a credential when it saves it and that each connection using it holds as its reference, as its 36-character lower-case hyphenated text, in UTF-8 |

**Never stored:** query results, documents, user records, file contents, access tokens, or anything
the user did not change. These live in memory while a view is open and are gone when it closes
([SEC-091](003-security-privacy.md)).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-001 | FireCraft MUST persist only the record families in the table above. Adding a family, or adding remote data to one, is a specification change that requires a deep security review. A family whose feature is due in a later stage MUST NOT be created before that stage, and **Settings → Data** lists only the families the running build can write. | M1 | R, U |
| LOC-002 | **Settings → Data** MUST show every record family with its item count, the total size of its stored values (keys and values as written), and its retention, and offer to clear each one separately. The engines cannot report a size on disk per family. Clearing Credentials deletes Google sign-ins without revoking them at Google: the confirmation says so and names the page of the Google Account where the user removes the access (KC-387). | M1 | UI |

## 3. Where it is stored

| Platform | Store | Logs |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\FireCraft\store\` | `%LOCALAPPDATA%\FireCraft\logs\` |
| macOS | `~/Library/Application Support/io.github.georgemilroy.firecraft/store/` | `~/Library/Logs/FireCraft/` |
| Linux (from M11) | `$XDG_DATA_HOME/firecraft/store/` (default `~/.local/share/firecraft/store/`) | `$XDG_STATE_HOME/firecraft/logs/` (default `~/.local/state/firecraft/logs/`) |
| Web | An IndexedDB database named `firecraft`, private to the origin that served the app | In memory only |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-005 | On desktop, FireCraft MUST write only inside the locations above, the system temporary directory for files it deletes before exit, paths the user chose in a file dialog and, while a file is being saved to such a path, one temporary file in the same folder, which is renamed over the chosen path when the file is complete and removed when saving stops before that. What Windows and macOS themselves write about the app outside these locations is not yet known (KC-357). | M1 | U, R |
| LOC-006 | On Windows the store MUST live under the local, non-roaming application data folder so that it is not copied to other machines by profile roaming. | M1 | U |
| LOC-007 | On macOS and Linux the store and log directories MUST be created with mode 0700 and their files with mode 0600, given in the call that creates them, so that none exists for a moment with a wider mode (KC-333); a directory or file found with a wider mode is corrected, and the log says so; one whose mode cannot be corrected, because another account owns it, is refused with an error that says so. On Windows they inherit the access list of the user's local application data directory, and FireCraft adds no entry to it; a test MUST check on the build machine that no entry of the store directory grants access to `Everyone`, `Users` or `Authenticated Users`. An administrator can widen that access list, so saved data is protected by LOC-010 and not by the access list; spec 003 names this among the risks that remain. Whether the directory should instead get an access list of its own is the owner's decision (OD-16). The Windows part is looked at again when KC-346 is settled. | M1 | U |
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
     └─ one meta key per meta generation (AES-256-GCM, for the store's own records)

web
  keys generated inside WebCrypto: script can use them, never read them
     ├─ one record key per family and generation (AES-256-GCM)
     ├─ index key (HMAC-SHA-256)
     └─ one meta key per meta generation (AES-256-GCM)
  kept as key objects in IndexedDB; once a passphrase is set, kept only
  wrapped under a key derived from it (SEC-078)

record          = 0x01 ‖ nonce ‖ ciphertext ‖ tag            (LOC-060, ADR-0013)
associated data = len ‖ 0x01 ‖ len ‖ family id ‖ len ‖ store key ‖ len ‖ schema version
                  (each len a 32-bit unsigned big-endian integer; LOC-011)
store key       = <family id>/g<generation>/<64 hex digits: keyed hash>     (LOC-063)
                | <family id>/g<generation>/<16 hex digits: sequence number>
own records     = _meta/g<m>/format, _meta/g<m>/count, _meta/g<m>/epoch (web),
                  _meta/g<m>/current/<family id>, _meta/g<m>/next/<family id>
                  (sealed under the key of meta generation m; LOC-064, LOC-061)
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-010 | Every stored value MUST be encrypted with AES-256-GCM under the key of its record family. On desktop the family keys are derived from the device-bound key with HKDF-SHA-256 and a distinct, versioned label per family and generation (LOC-019); on the web they are generated by WebCrypto as keys that script cannot read. Nothing is written in plaintext except the logs, which contain no secrets or remote data by construction (SEC-040). | M1 | U, R |
| LOC-011 | The associated data of each record MUST bind the ciphertext to its envelope version, its record family, its key in the store and its schema version, so that a record moved or swapped on disk fails authentication. The associated data MUST be four parts in this order, each preceded by its length in bytes as a 32-bit unsigned big-endian integer: the envelope version (one byte), the family identifier (UTF-8), the store key (UTF-8, LOC-063) and the schema version (a 32-bit unsigned big-endian integer). The schema version is the one that the pointer record of the record's generation names (LOC-064); the store's own records use the family identifier `_meta` and schema version 1. Authentication binds a record to its place; it does not detect a record replaced by an older version of itself, a deleted record or an older pointer record (ADR-0013); spec 003 names this among the risks that remain. | M1 | U, P |
| LOC-060 | A stored record MUST be `0x01 ‖ nonce ‖ ciphertext ‖ tag`: the envelope version 1 (one byte), a 96-bit nonce (LOC-012), the AES-256-GCM ciphertext of LOC-010, which is as long as the plaintext, and its 128-bit tag (ADR-0005, ADR-0013). A record whose first byte is another value MUST NOT be read as version 1 (LOC-023). | M1 | U, P |
| LOC-012 | A nonce MUST never be reused under one key. Nonces are 96 random bits from the `Random` port. The store MUST count the seals made under each key: a family generation's count is kept in the pointer record that names it (`_meta/g<m>/current/<family id>` for the live generation, `_meta/g<m>/next/<family id>` for a generation being written) and a meta generation's in `_meta/g<m>/count` (LOC-064). A count is reserved in steps of 4,096, by as many steps as the seals at hand need, and MUST be committed no later than the batch that stores the first seal it covers, so that a crash can only leave it too high. The seal of a `count`, `current` or `next` record is covered by the value that record carries, and a seal whose batch did not commit is never stored, though the process that made it still counts it. When the store is opened, every seal reserved before counts as made, and a count is never lowered. Before a family generation's count reaches 2^31 the family MUST be rewritten into a new generation under that generation's key, as in a migration (LOC-021); the meta key is replaced as LOC-061 says. An interrupted migration or rewrite is started again under the same generation number: the records already written under it are deleted, and its count continues from the value reserved in `next`. The analysis is written down in ADR-0005 and ADR-0013. | M1 | U, P, R |
| LOC-061 | The meta key MUST be replaced like a family's key: before the count of meta generation *m* (LOC-012) reaches 2^31, the store MUST, in one batch, write every one of its own records (LOC-064) again under meta generation *m*+1, with a count of 4,096 that covers these seals, and delete every key under `_meta/g<m>/`. An interrupted replacement therefore leaves generation *m* intact and nothing of *m*+1. A replacement MUST be refused while a pointer record cannot be read, because it would delete that record (LOC-015). The instance that holds the store replaces the meta key while a takeover, which costs two seals, still fits below 2^31; an instance that finds no room for a takeover takes the store over by the replacement itself, in a batch that writes the next epoch under the new meta key and requires the old count record to be unchanged (ARC-045). | M1 | U, P |
| LOC-013 | Store keys and index entries, which are visible without decryption, MUST NOT reveal project IDs, resource paths, email addresses or data values. Lookups by such attributes use HMAC-SHA-256 under a dedicated index key, derived on desktop and generated on the web like the family keys, over the family identifier framed by its length followed by the natural key (LOC-063), so that the same natural key in two families gives unrelated store keys. What stays visible without a key, by design, is which families hold records, how many records each holds, the size of each record and the order of the records of a family read in order. | M1 | U, R |
| LOC-014 | On the web, all encryption, decryption, signing and keyed hashing MUST be performed by WebCrypto with keys that script cannot read, so that application code never holds the bytes of a stored key (SEC-003). Two inputs cannot avoid passing through application code, and are discarded as soon as they have been used: the text of a service account key while it is imported, and, from SEC-078, the passphrase with the key derived from it while unlocking. | M1 | W, R |
| LOC-015 | A record that fails authentication MUST be reported to the user and set aside: it stays in the store untouched, is not used as data, is listed with its family under **Settings → Data** as unreadable, and is deleted only by the user's own action there. It MUST NOT crash the app, and MUST NOT be silently replaced or deleted, by a rewrite or a migration either (LOC-021). | M1 | U |
| LOC-016 | When the store exists and the device-bound key cannot be read (the keychain denied access, is locked, has no such item, failed, or did not answer within the adapter's time limit), or the key that is read does not open the store's own records (a store copied from another machine, LOC-023), FireCraft MUST say that the saved data cannot be read, name the cause as the keychain reports it (not found, no answer in time, or the failure the system gave, such as denied or locked, as far as the keychain library tells them apart), offer to retry, and change nothing. It MUST offer **Erase all data** (SEC-092, with the typed confirmation of SEC-124) only as a separate, explicit action, never as the answer to the failure. There is, by design, no way to recover saved credentials without the key. A forgotten passphrase is handled in the same way from SEC-078; no passphrase exists in M1. | M1 | U, E, UI |
| LOC-062 | A new device-bound key MUST be created only when the keychain reports that the item does not exist *and* no store exists, which means that the store's file (on the web, its database) does not exist or holds no record at all. FireCraft MUST NOT write the item when it already exists. The new item MUST be written and read back before the store's first batch is committed. When the item exists and no store exists, the existing key is used. On the web, a family key, the index key or the meta key that is missing while records exist MUST NOT be replaced by a new key. Any other failure to read a key is handled as LOC-016 says. The experiment on a Mac of KC-093 includes denying the prompt and then starting again. | M1 | U, M |
| LOC-017 | On desktop the keychain item holding the device-bound key MUST stay on this device. On Windows the credential MUST be written with local-machine persistence, never the kind that roams with the user's profile (KC-092, KC-327, KC-328); on macOS the item MUST be in the file-based keychain of the user's login, which is never synchronized (KC-330, KC-331, KC-332; ADR-0014). A test reads back the stored item's persistence on Windows and, on macOS, that the item is found through the file-based keychain's interface. The keychain service name MUST be a compile-time constant in release builds (SEC-002). Test builds MUST use a service name of the form `io.github.georgemilroy.firecraft.test.<random>`. The prefix is selected by a cargo feature that only tests turn on, never by an environment variable or a command-line flag. A test may choose only the part after the prefix, of lower-case letters and digits, which is how two processes of one test share an item; so no value given to a test build can name the item of an installed FireCraft, and no test reads, changes or deletes it. Tests remove what they wrote. For the same reason the desktop app's `--self-test` mode (PRD-002), which is run against a release build, opens no store and reads no keychain item, and the CLI opens the store only for a command that needs it. A test reads only an item that the same process wrote, which is how it runs on a macOS runner without a prompt (KC-358). The desktop app and the CLI MUST both be able to use the item; until KC-093 is settled, the system may ask the user once when the CLI first reads it. | M1 | E, R, U, C |
| LOC-018 | Cryptographic primitives MUST come from established, maintained libraries or the platform. FireCraft MUST NOT implement a primitive itself. | M1 | R, U |
| LOC-019 | Keys MUST be derived by one layout, recorded in ADR-0013 and changed only with the envelope version or the store format version (LOC-064). On desktop every key is derived with HKDF-SHA-256 (RFC 5869) with no salt, which RFC 5869 defines as 32 zero bytes, the 32-byte device-bound key as input keying material and 32 bytes of output. The `info` values are the ASCII bytes of `firecraft/v1/family/<family id>/g<generation>` for the key of one generation of a family, `firecraft/v1/index` for the index key and `firecraft/v1/meta/g<m>` for the key of meta generation *m* (LOC-061), with every generation written in decimal without leading zeros and starting at 1. On the web each of these keys is generated inside WebCrypto as LOC-010 says, the key of a generation when that generation is first written, and kept as LOC-067 says; the rest of the layout is the same on both. | M1 | U, P |
| LOC-067 | On the web the keys MUST be kept as WebCrypto keys that script cannot read, in an object store named `keys` of the same database as the records, under the names `family/<family id>/g<generation>`, `index` and `meta/g<m>`. The key of a generation MUST be stored durably before the first batch that holds a record sealed under it, and MUST be deleted only after that generation's records are gone. At start, once the store's own records have been opened, a key whose family generation neither `current` nor `next` names, and a meta key of a generation other than the live one, is deleted; a key that is missing while records sealed under it exist is never replaced (LOC-062). | M1 | U, W |
| LOC-063 | Store keys MUST be UTF-8, and every record, the store's own included, is kept in one table of the `KvStore` port, named `records`. A record of a family looked up by its natural key MUST have the key `<family id>/g<generation>/<h>`, where `<h>` is the 64 lower-case hexadecimal digits of HMAC-SHA-256 under the index key of the family identifier's length in bytes as a 32-bit unsigned big-endian integer, the family identifier and the bytes of the record's natural key, in that order. A record of a family read in order MUST have the key `<family id>/g<generation>/<s>`, where `<s>` is 16 lower-case hexadecimal digits, most significant first, of a 64-bit sequence number of that family and generation that starts at 1, each new record taking one more than the highest present; it is never a time, and a migration or rewrite keeps each record's number. The generation is written in decimal without leading zeros, and generations start at 1. Each family's natural key, or that it is read in order, is named in the table of section 2. On the web a key is kept in IndexedDB as a string with one code unit, 0 to 255, for each of its bytes, so that IndexedDB orders the keys as their bytes; a store key, being ASCII, is kept as the very string. | M1 | U, P, W |
| LOC-064 | The store's own records MUST be sealed under the key of the live meta generation *m*, with the associated data of LOC-011 built from the family identifier `_meta`, which LOC-020's grammar cannot produce, their own store key and schema version 1, and MUST all lie under the prefix `_meta/g<m>/`, so that the meta generation is read from the store keys and needs no pointer; their layout changes only with the store format version. They are: `_meta/g<m>/format`, the store format version as a 32-bit unsigned big-endian integer, 1 for the layout of ADR-0013; `_meta/g<m>/count`, the reserved seal count of meta generation *m* (64-bit unsigned big-endian); on the web only, `_meta/g<m>/epoch` (ARC-045); `_meta/g<m>/current/<family id>`, the family's live generation (32-bit), that generation's schema version (32-bit) and its reserved seal count (64-bit), all unsigned big-endian and in this order, from which a reader learns the schema version of LOC-011; and `_meta/g<m>/next/<family id>`, the same three values for a generation that a migration or rewrite is writing, written before the first seal under that generation's key. At open the store lists the keys that begin with `_meta/g`, which MUST all carry one generation number. The first batch of a new store MUST write `_meta/g1/format` with 1 and `_meta/g1/count` with 4,096, which covers that batch's own seals, and MUST apply only while no `_meta/g1/format` exists, so that a store another instance created in the meantime is opened and not overwritten; and a family's first `current` record names generation 1, the family's registered schema version (LOC-020) and a count of 4,096, or the multiple of 4,096 that its first batch needs, and is committed before, or in the same batch as, the first record sealed under that generation's key. | M1 | U |
| LOC-065 | The conformance suite of ADR-0006 MUST include a fixed test vector kept in the repository: a device-bound key, a family identifier, a generation, a natural key, a schema version, a plaintext, and a nonce for each sealed record, with the family key, the index key and the key of meta generation 1 derived from them (LOC-019), and the store key (LOC-063), associated data (LOC-011) and record bytes (LOC-060) they give, for one record and for that family's `current` record under meta generation 1, `_meta/g1/current/<family id>` (LOC-064). The desktop adapters MUST reproduce every value from the device-bound key. The web adapters, which derive nothing, MUST reproduce the store keys, associated data and record bytes from the vector's derived keys, imported for the test, with the nonce supplied through the fake `Random` port (ARC-020). | M1 | U, W |
| LOC-059 | Before the web vault is written, the web key design of ADR-0005, with and without a passphrase, MUST be built as a small prototype against WebCrypto and IndexedDB in Chromium, Firefox and Safari, and its result kept as an evidence record (QA-038): that a non-extractable key kept in IndexedDB still works after a reload and cannot be exported (KC-084), that every request of a transaction is placed as KC-089 allows, that keys are wrapped and unwrapped as KC-091 states, and that a service account key is imported for signing only and signs a JWT that verifies (KC-337). This record is the proof of LQ-4. | M1 | R, W |

## 5. Schema and migration

M0 left nothing stored (settings lasted for the session only), so M1 has no migration from M0.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-020 | Every record family MUST carry a schema version, listed in one append-only registry file in the repository ([QA-022](012-quality-engineering.md)). Each line of `registries/store-schemas.txt` MUST be `<family id>/v<version>`: the family id is lower-case ASCII letters, digits and underscores, starting with a letter, and the version is a positive decimal integer without a leading zero, starting at 1. | M1 | U |
| LOC-068 | The plaintext of a family's record MUST be the UTF-8 JSON text (RFC 8259) of that record at the schema version its pointer record names (LOC-064), with byte strings written as base64url without padding. The order of members and white space carry no meaning. A reader MUST treat a plaintext that is not valid for that schema version, unknown members included, as LOC-015 treats a record that fails authentication. Adding, removing or changing a member is a new schema version (LOC-021). | M1 | U, P |
| LOC-021 | An app version MUST migrate a store written by any earlier released version. A family is migrated, or rewritten (LOC-012), by writing a new generation, numbered one more than the live one, beside the old one: first its record `_meta/g<m>/next/<family id>` (LOC-064), then every record of the family under the new generation's key with the new schema version (for a rewrite, the same one); then one batch writes `_meta/g<m>/current/<family id>` with the new generation, its schema version and the count from `next`, and deletes `next`. An interrupted migration therefore leaves the old generation live and intact (ARC-024). While a family is migrated or rewritten, writes to it wait until the switching batch is committed. When a record of the family fails authentication (LOC-015), the migration or rewrite MUST stop and leave the old generation live; it continues once the user has deleted the unreadable records, and a family whose migration stopped is not used until then, with the reason shown. Tests MUST migrate a saved fixture of every released store version. The first released schema of every family is version 1; M0 stored nothing, so there is no earlier store to migrate. Until a family has a second released version, the migration path MUST be proven with a test-only family that has versions 1 and 2 and a fixture written at version 1. A `next` record names exactly the generation after `current`: any other pair refuses the family as inconsistent (LOC-023). A write to a family whose rewrite was interrupted first finishes the rewrite. | M1 | U, P, E |
| LOC-022 | Before migrating, FireCraft MUST keep a copy of the store until the migrated store has been opened successfully once. The copy MUST be written inside the store directory as `premigration/` (on the web, a second IndexedDB database named `firecraft-premigration`), MUST be erased by **Erase all data**, and if it cannot be written the migration MUST NOT start and the app MUST say why. On desktop the copy is written as `premigration.partial/` and becomes `premigration/` by one rename once it is complete; a partial copy is never taken for a whole one and is removed at the next attempt. The copy is removed only when no family has a `next` record, none is refused and none needs a migration, whether the build knows the family or not; on the web only the instance that still holds the store removes it. A copy found when a migration is about to start is kept when some family has a `next` record or this run of the app made it; otherwise it is left from a migration that finished, and it is removed before the new copy is written, so that the copy always holds the state just before the oldest migration that is not yet settled. When it cannot be removed, the migration does not start. | M1 | U, E, W |
| LOC-066 | Once the batch that switches `current` (LOC-021) is committed, the records of the old generation MUST be deleted, and at start every record of a generation that neither `current` nor `next` of its family names MUST be deleted. Both apply only to a family whose pointer records the build could open and does not refuse (LOC-023), so that no record is deleted on the strength of a pointer record that could not be read. The records of a family that has no `current` record are refused, not deleted. | M1 | U |
| LOC-023 | An app MUST refuse to open a store, explain why and leave it untouched when its `_meta/g<m>/format` (LOC-064) names a store format version higher than the build knows, when the store holds records but no key that begins with `_meta/g` or no readable `format` record, or when it holds keys of two meta generations, which an atomic batch can never leave (LOC-061). It MUST refuse one record family, leave it untouched and say why when that family's `current` or `next` names a schema version higher than the build knows, or one of its records has an envelope version the build does not know (LOC-060); the other families are used as usual. A build MUST follow `current` to any generation number: a generation is a counter, not a version. A family whose identifier the build does not know is refused in the same way and is never cleared, rewritten or deleted. A pointer that can be read but is inconsistent (LOC-021) refuses its family with a reason of its own. When the meta key must be replaced (LOC-061) and a pointer cannot be read, the store still opens and every family that can be read is read, but every change is refused with that reason, because writing on would carry the meta key's count to its bound. A `format` record that fails authentication under the key that was read is a store that this device's key does not open, and is reported as LOC-016 says. | M1 | U, UI |

## 6. Durability and limits

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-030 | Writes MUST be atomic. A batch of writes commits together or not at all (ARC-024), and a crash or power loss at any point leaves the store in the state before or after the batch, never in between. The IndexedDB adapter MUST open write transactions with durability `strict`, and MUST NOT wait for anything but an IndexedDB request inside a transaction (KC-089, KC-335, KC-336); the desktop engine commits with its immediate durability (KC-334), in two phases, and checks the file each time it opens it, so that a file damaged outside FireCraft is refused or opened at a whole commit and never trusted as it is (KC-397). Because no test can observe a flush to the storage medium, its evidence record (QA-038) cites the guarantees each engine documents for these settings. | M1 | U, R, W |
| LOC-031 | The store MUST have at most one writing instance at a time ([ARC-045](002-architecture.md)). On the web the lock is a Web Lock held by the tab (KC-342); whether a lock held by a tab whose process is killed is released, so that another tab can take the store, is still to be shown (KC-343). | M1 | U, E, W |
| LOC-032 | Retention MUST be enforced at start-up and at least daily while running: expired query history, known names, jobs, log entries, undo snapshots, usage history, assistant conversations and the assistant's request log are deleted. | M2 | U |
| LOC-033 | When the store approaches its size limit (default 1 GiB on desktop; the browser's quota on the web), FireCraft MUST delete the oldest undo snapshots first, then the oldest activity entries, and tell the user what was removed. It MUST NOT delete connections, credentials, settings or saved queries to make room. | M2 | U, UI |
| LOC-034 | The request for persistent storage on the web is held by SEC-077, and MUST be made as that row says. | M1 | W, UI |

## 7. The user's control

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| LOC-040 | The user MUST be able to export settings, connections (without credentials) and saved queries to one JSON file, and import such a file on another device or platform, choosing what to bring in. | M1 | E, UI |
| LOC-041 | After importing connections, each one MUST be shown as needing its credential, with the action to add it. For a connection that used Google sign-in, that means an OAuth client (CON-129) and signing in. | M1 | UI |
| LOC-042 | The user MUST be able to clear each record family separately and to **erase all data** ([SEC-092](003-security-privacy.md)). | M1 | E |
| LOC-043 | Uninstalling on desktop SHOULD offer to remove the store and the keychain item. The user guide MUST say where both are, for manual removal. | M13 | M |
| LOC-044 | Every default in this document (retention periods, sizes, whether undo snapshots are kept) MUST be changeable in Settings. | M2 | UI |
| LOC-045 | The settings file of LOC-040 MUST be JSON with the header fields `"firecraft": "settings"` and `"formatVersion": 1`, and the optional sections `settings` (custom shortcuts included), `connections`, `savedQueries`, `savedJobs`, `bookmarks`, `workspaces`, `dashboards`, `scripts`, `maskingRules` and `assistantEndpoints` (without keys). The shape of each section MUST be fixed by a JSON Schema kept at `docs/formats/settings-v1.schema.json` and generated from the code; a test fails when they differ. The JSON Schema MUST be reviewed as a change of a format that users rely on (REL-005) before the first release that writes it. A file holds only the sections of features the build has. A reader MUST skip a section it does not know, keep the rest, and name the skipped sections in the import summary. The confirmed location of `gcloud` (CON-125) is device-local: it MUST NOT be written to a settings file, and an import MUST NOT set it. Connection and saved-query identifiers are UUID version 4 strings. Until UX-340 is delivered a reader MUST refuse a file that has a `manifest` member. A reader MUST refuse a newer version with a clear message and read every older one. On import the user chooses the sections; for a connection or saved query whose ID already exists the user chooses skip, replace or add as a copy, with no default; imported settings replace the current values. | M1 | U, E |
| LOC-046 | The commands below MUST be registered (ARC-030). | M1 | U |
| LOC-051 | Settings MUST offer to reset all settings, or one section, to their defaults in one confirmed action that leaves connections, credentials, saved queries and other saved data untouched. | M1 | UI |

| Command | Effect | Confirm | Notes |
| --- | --- | --- | --- |
| `settings.get` / `settings.set` / `settings.reset` | local | none | One setting or all |
| `settings.export` / `settings.import` | local | none | LOC-040, LOC-045; import shows what it will change first |
| `data.summary` | local | none | Record families with counts, sizes and retention (LOC-002) |
| `data.clear` | local | required | One record family (LOC-042) |
| `data.erase_all` | local | required | SEC-092; also the separate action that LOC-016 offers |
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
| LQ-4 | The web key design, with and without a passphrase (ADR-0005), must be built as a small prototype against WebCrypto and IndexedDB before the web vault is written (KC-084, KC-089, KC-091). Shown without a passphrase in Chromium, Firefox and Safari by the evidence record of LOC-059 of 2026-12-20. Open for the mode with a passphrase, whose key derivation has not yet run in a browser and whose wrapped keys have not yet been kept and restored there; it is an exit criterion of M1, proven by the evidence record of LOC-059. | M1 |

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
