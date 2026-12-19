# 003 · Security and privacy

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
| Last updated | 2026-12-19 |

## 1. Purpose

FireCraft holds credentials that can read and destroy production data, and it displays personal
data belonging to its users' customers. This document states what is protected, from whom, and the
controls that every other specification must respect. It is public on purpose: people trusting a
tool with production keys should be able to check how it works.

## 2. What is protected

| # | Asset | Why it matters |
| --- | --- | --- |
| A1 | **Credentials**: service account private keys, refresh tokens, access tokens, the device-bound key | Whoever holds them can act on the project with the credential's full permissions |
| A2 | **Remote data in transit and on screen**: documents, user records, files | Often personal or commercially sensitive |
| A3 | **Local data**: activity-log snapshots, saved queries, job checkpoints, settings, logs | May contain copies or traces of A2 |
| A4 | **Integrity of the user's remote data** | A wrong click on production can be unrecoverable |
| A5 | **Integrity of FireCraft itself**: source, dependencies, build, release artifacts, the hosted web build | A tampered build defeats every other control |

## 3. Threats

| # | Threat | Main controls |
| --- | --- | --- |
| T1 | Another local user, a stolen disk or a synced backup exposes files FireCraft wrote | Encrypted store and vault (section 5, [spec 004](004-local-data.md)). On the web this holds for what is saved under a passphrase (SEC-078); without one, saved data is only as protected as the browser profile, and credentials are not saved at all (SEC-076) |
| T2 | Secrets or personal data leak through logs, diagnostics, exports, the clipboard, URLs or error messages | Redaction by construction (SEC-040 to SEC-043), no secrets in URLs (SEC-024) |
| T3 | A network attacker intercepts or alters traffic | TLS with the OS trust store, no downgrade, no validation bypass (SEC-021) |
| T4 | Data stored in the database is crafted to attack whoever views it: links, formulas, oversized or malformed values | Inert rendering, no automatic fetches, link confirmation, CSV safety, bounded parsers (SEC-030 to SEC-033, section 8) |
| T5 | A malicious file is imported: a parser exploit, a decompression bomb, a path traversal | Bounded, fuzzed parsers; archive checks (section 8) |
| T6 | The user damages production by mistake | Safety policy (section 7) |
| T7 | FireCraft quietly sends data somewhere, or sends one project's data or token to another project's database or bucket | Egress allow list enforced in one place and tested (SEC-020, SEC-090); a resource set per connection (SEC-027) |
| T8 | A dependency, the CI pipeline or a release artifact is compromised | Supply-chain controls (section 10) |
| T9 | The server hosting the web build is compromised and serves altered code | Nothing inside the page can detect this, because its integrity attributes, security policy and displayed build hash come from the same server. The controls are outside the page: self-hosting from a release archive whose checksums and attestations were checked first, a plain warning, and the desktop app recommended for production credentials (section 9) |
| T10 | The OAuth redirect on the loopback interface is intercepted by another local program | PKCE, state, single use, loopback-only binding (SEC-012) |
| T11 | The user thinks they are in the emulator but are in production, or the reverse | Hosts fixed per connection, persistent environment marking (SEC-051, SEC-054) |
| T12 | Someone uses an unlocked, unattended machine | Optional passphrase lock with idle timeout (SEC-004) |
| T13 | Other content served from the same web origin, including an older FireCraft release, uses the app's stored keys and data | A dedicated origin that serves only the current release (REL-030, REL-031); no saved credentials when the app is not at the root of its origin (SEC-079) |

**Out of scope:** an attacker who already runs code as the user's operating-system account, or who
controls the operating system or browser. Such an attacker can use the keychain as the user and
read process memory. FireCraft still limits what is left lying around for them.

## 4. Trust boundaries

```mermaid
flowchart LR
    subgraph Device["User's device (trusted while the user's session is)"]
        UI[Interface]
        ENG[Engine and safety policy]
        VAULT[(Vault:<br/>device-bound key)]
        STORE[(Encrypted local store)]
        UI --> ENG
        ENG --> VAULT
        ENG --> STORE
    end
    FILES[/Files the user imports/]
    GOOGLE[(Google APIs<br/>for the user's projects)]
    EMU[(Local emulators)]
    REMOTE[/Data stored in the user's databases/]
    HOST[(Web host that serves<br/>the browser build)]

    FILES -- untrusted input --> ENG
    ENG -- TLS, allow-listed hosts only --> GOOGLE
    ENG -- loopback --> EMU
    GOOGLE -- untrusted content --> REMOTE
    REMOTE -- rendered as inert text --> UI
    HOST -. delivers code: must be trusted .-> Device
```

Everything crossing into the device is untrusted input: imported files, and also the *content* of
the user's own databases, which other people and programs wrote.

## 5. Credentials and the vault

The design is described in [ADR-0005](../decisions/0005-credential-and-data-protection.md). On
desktop, one random 256-bit **device-bound key** per installation, held in the OS keychain,
encrypts everything FireCraft saves. On the web, where there is no keychain, FireCraft uses keys
that script can use but cannot read, keeps credentials for the session by default, and saves them
only under a passphrase.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-001 | Secrets (service account private keys, refresh tokens, client secrets) MUST be persisted only encrypted: under the device-bound key on desktop, and on the web only under a key derived from the user's passphrase (SEC-078). They MUST NOT appear in plain form on disk, in settings exports, logs, diagnostics, error messages, URLs, window titles or the clipboard. The interface offers no way to view or copy a stored secret. | M1 | U, E, R |
| SEC-002 | On desktop the device-bound key MUST be generated from the OS random source on first run and stored only in the OS keychain (Windows Credential Manager, macOS Keychain) under the application identifier. | M1 | U, M |
| SEC-003 | On the web, application code MUST NOT hold the bytes of any key it stores or reuses. Data keys are generated inside WebCrypto as keys that script cannot read, and a service account private key is imported as such a signing key, after which the app discards every copy of the key material it held. This rests on KC-084 and KC-091, which MUST be proven by a web test before the web vault is built. | M1 | W, R |
| SEC-004 | On desktop the user MUST be able to set a passphrase that additionally wraps the device-bound key using Argon2id (at least 64 MiB memory, 3 passes). With a passphrase set, the app asks for it at start and locks after a configurable idle time (default 15 minutes). The idle lock applies on the web as well wherever a passphrase is set (SEC-078). | M7 | U, UI |
| SEC-005 | Secrets in memory MUST be held in types that erase themselves when dropped and that cannot be formatted, logged or serialized. Access tokens are cached in memory only and never persisted. | M1 | U |
| SEC-006 | After importing a service account key file, FireCraft MUST NOT keep a reference to the file or read it again, and MUST tell the user the file is no longer needed. It MUST NOT delete or modify the user's file. | M1 | U, UI |
| SEC-007 | Removing a connection MUST delete its credential at once. **Erase all data** MUST delete the device-bound key on desktop, which makes any remaining ciphertext unreadable, and the whole database with its keys on the web. | M1 | E |
| SEC-008 | Tokens SHOULD be requested with the narrowest scopes that cover the services a connection uses. A read-only connection MUST request read-only scopes wherever the API offers them. With a `gcloud` sign-in or a pasted token, the scopes are those the user's credential already has (KC-095): read-only is then enforced by the engine alone, and the connection says so. | M1 | U, C |
| SEC-009 | For each connection the interface MUST show the credential type, the principal (service account or user email), when it was added and last used, and how to revoke it at Google. | M1 | UI |
| SEC-010 | FireCraft MUST NOT copy credentials belonging to the `gcloud` CLI into its own storage. It obtains tokens from `gcloud` when needed and holds them in memory only. | M1 | U, R |
| SEC-011 | FireCraft MUST NOT run any external program, with two exceptions. The first is `gcloud`, from a location the user has confirmed, with a fixed set of constant arguments that contain no text supplied by the user or by remote data, its output treated as a secret. It is run without a shell where its entry point is an executable; on Windows, where the entry point is a batch file (KC-088), it is run through the command interpreter, which the constant arguments make safe. The second is the operating system's opener, for a link or file the user explicitly asks to open (SEC-032, ST-057). | M1 | U, R |
| SEC-012 | A loopback OAuth redirect listener (Later) MUST bind only to the loopback address on an ephemeral port, use PKCE (S256) and a random `state`, accept one request, time out after five minutes and close immediately afterwards. | Later | U |
| SEC-013 | FireCraft MUST warn, when a service account key is added, that such keys are long-lived and powerful, and recommend a least-privilege role and, where available, the `gcloud` method or a temporary access token (CON-026) instead. | M1 | UI |

## 6. Network, content and logs

### Network

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-020 | FireCraft MUST contact only the hosts in the egress allow list below. The `HttpClient` adapter MUST refuse any other host before a connection is opened, and a test MUST prove it. | M0 | U |
| SEC-021 | All traffic to non-loopback hosts MUST use HTTPS with TLS 1.2 or later, validated against the operating system's trust store. There MUST be no setting, flag or environment variable that disables certificate validation. | M0 | U, R |
| SEC-022 | Plain HTTP MUST be used only for loopback addresses and, on desktop, for emulator hosts the user has added explicitly, each of which shows a persistent "not encrypted" marker. | M1 | U, UI |
| SEC-023 | Redirects MUST NOT be followed to a host outside the allow list, and credentials MUST NOT be sent to a redirect target on a different host. | M0 | U |
| SEC-024 | Access tokens MUST be sent only in the `Authorization` header, never in a URL. | M1 | U, C |
| SEC-025 | Checking for a new release MUST be off until the user turns it on. When on, it is one request to the release API carrying no identifier. FireCraft never downloads or installs an update by itself; it shows the release page. | M7 | U, UI |
| SEC-026 | Requests MUST identify the client only as `FireCraft/<version>`. No device, installation or user identifier is ever generated or sent. | M0 | U |
| SEC-027 | Each connection MUST have a **resource set**: the Realtime Database instance hosts and the bucket names that discovery returned for its project, or that the user added and confirmed (CON-042). The `HttpClient` MUST refuse a request made with a connection's credential to an instance or bucket outside that set, so that one project's token and data cannot reach another project's database or bucket by mistake or by a crafted name. | M2 | U |

**Egress allow list**

| Host | Used for |
| --- | --- |
| `oauth2.googleapis.com` | Exchanging and refreshing tokens |
| `firebase.googleapis.com` | Listing the user's Firebase projects |
| `firestore.googleapis.com` | Cloud Firestore |
| `identitytoolkit.googleapis.com` | Firebase Authentication |
| `firebasedatabase.googleapis.com` | Listing Realtime Database instances |
| `*.firebaseio.com`, `*.firebasedatabase.app` | Realtime Database instances in a connection's resource set (SEC-027) |
| `storage.googleapis.com` | Cloud Storage objects in buckets of a connection's resource set (SEC-027) |
| `firebasestorage.googleapis.com` | Listing buckets linked to Firebase |
| Loopback (`127.0.0.1`, `::1`, `localhost`) | Local emulators; the OAuth redirect (Later) |
| Emulator hosts added by the user | Emulators on another machine (desktop only, CON-035) |
| `api.github.com` | Release check, only if the user enabled it (desktop) |

Adding a host to this list is a specification change that requires a deep security review.

### Content from remote data

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-030 | Data read from a project MUST be displayed as inert text or as a decoded image. FireCraft MUST NOT interpret it as markup, script or a command. | M2 | U, UI |
| SEC-031 | FireCraft MUST NOT fetch any URL found in data. This rules out image previews from URL fields, user avatars, link previews, map tiles and web fonts. A URL found in data can only be opened in the system browser, under SEC-032. | M2 | U, R |
| SEC-032 | Opening a link found in data MUST require a confirmation that shows the full URL, MUST allow only `http` and `https`, and MUST open it in the system browser. | M2 | U, UI |
| SEC-033 | FireCraft MUST read the clipboard only when the user pastes, and write to it only when the user copies, or accepts FireCraft's offer to clear a secret they pasted (CON-010). | M0 | R |

### Logs and diagnostics

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-040 | Logs and diagnostics MUST NOT contain credentials, tokens, signed assertions, `Authorization` headers, or the content of documents, user records or files. | M0 | U |
| SEC-041 | Identifiers (project IDs, resource paths, email addresses, user IDs) MUST NOT be logged at the default level. A verbose level that includes them can be enabled only for the current session and shows a visible indicator while on. The diagnostics bundle never includes them. | M1 | U, UI |
| SEC-042 | HTTP logging MUST record only the method, host, a path *template*, status, duration and sizes. | M1 | U |
| SEC-043 | On an unrecoverable error the app MUST write a local note containing only version, platform and a stack location. Nothing is uploaded. | M0 | U |

## 7. Protecting the user's data from mistakes

These rules are the **safety policy**. The engine applies them to every command whose effect is
`write` or `destructive`, whichever interface invoked it ([ARC-033](002-architecture.md)).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-050 | A connection can be marked **read-only**. The engine MUST then reject every `write` and `destructive` command before any request is sent. The interface shows a lock and disables, rather than hides, the affected actions, with the reason on hover or focus. | M1 | U, E, UI |
| SEC-051 | Every connection MUST carry an **environment tag**: Production, Staging, Development or Local. A real project that reaches the app without a tag, for example through a settings import, is treated as Production. An emulator is always Local. The tag is shown persistently wherever that connection's data is visible, by text and icon as well as color. | M1 | UI |
| SEC-052 | On a Production connection: a `destructive` invocation on a single item MUST require an explicit confirmation that names the item; a `destructive` invocation on more than one item, or on anything with nested data, MUST require the user to type the project ID; and a `write` invocation touching more than a configurable number of items (default 25) MUST require an explicit confirmation that states the count. A count that is not known is treated as above every threshold. These confirmations cannot be switched off or remembered. On other connections every `destructive` invocation requires an explicit confirmation. A step that already shows the item and exactly what will be removed, such as the difference shown before an edit is saved, counts as the single-item confirmation. | M2 | U, E, UI |
| SEC-053 | Before any command writes or deletes more than a configurable number of items (default 1,000, lower on Production per SEC-052), FireCraft MUST show how many items are affected and a sample of the change. | M3 | UI, E |
| SEC-054 | A connection's hosts are fixed when it is created. An emulator connection MUST be unable to send a request to a Google host, and a real connection MUST be unable to send one to an emulator. | M1 | U |
| SEC-055 | Every `write` and `destructive` command MUST be recorded in the local activity log before its first request and completed afterwards with the outcome, as specified in [Data jobs](011-data-jobs.md). | M2 | U, E |
| SEC-056 | Undo MUST NOT overwrite a change made after the logged write, unless the user decides so for that item after seeing both versions. Where the service offers a server-side precondition, undo MUST use it. Where it offers none, undo MUST re-read the item immediately before writing and compare it with the logged state, and the interface MUST say that this check leaves a short window in which a concurrent change could be lost. | M2 | C, E |
| SEC-057 | Editing a single item MUST by default be conditional on the item not having changed since it was read, by the same means as SEC-056. If it has changed, the user sees both versions and chooses. | M2 | C, UI |
| SEC-058 | Recursive deletion, overwrite on import and deletion of enabled user accounts MUST be chosen explicitly for each operation. None may be a default. | M3 | U, UI |
| SEC-059 | The CLI MUST enforce the same policy. Commands that would need a confirmation in the interface require an explicit flag carrying the same information (for example the project ID), and fail without it. | M2 | E |
| SEC-060 | Emulator-only operations that wipe data (KC-021) MUST NOT be reachable as user commands. | M1 | U |

## 8. Input handling

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-061 | Every parser of external input (JSON, JSONL, CSV, typed JSON, service account files, settings and backup files, API responses) MUST bound its memory, nesting depth and item sizes, and MUST fail with a located error rather than crash. Each has a fuzz target. | M1 | P, U |
| SEC-062 | CSV export MUST by default neutralize values that a spreadsheet would treat as a formula (those starting with `=`, `+`, `-`, `@`, tab or carriage return). The option is labeled as changing the data, and the lossless formats are offered alongside. | M3 | U |
| SEC-063 | Reading an archive MUST reject entries with absolute paths or parent-directory components and MUST enforce limits on total uncompressed size and compression ratio. | M3 | U, P |
| SEC-064 | A remote name used as a local file name (for example a Storage object name) MUST be sanitized against path traversal, reserved device names and over-long paths. An existing local file is never overwritten without confirmation. | M5 | U |
| SEC-065 | Exported settings and connection lists MUST NOT contain credentials. Importing one validates its schema and version before anything is applied. | M1 | U |

## 9. The web build

A web application is only as trustworthy as the server that delivers it. The browser build is
designed so that a careful user or organization can host it themselves and check what they run.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-070 | The web build MUST declare a Content Security Policy that allows scripts only from its own origin (and the loader by its hash, if the loader is inline), allows WebAssembly to be compiled (KC-094), allows connections only to its own origin, the fixed hosts of the egress allow list and loopback addresses, and allows no frames, plugins, form submissions or other sources. Because the policy is fixed when the app is built, hosts added later cannot be reached from the web build. | M0 | W |
| SEC-071 | The web build MUST load nothing from another origin: no third-party scripts, fonts, analytics or CDNs. | M0 | W, R |
| SEC-072 | Script and WebAssembly files MUST have content-hashed names and integrity attributes. | M0 | W |
| SEC-073 | The web app MUST show the origin it was served from and its build hash, labeled as information that an altered copy could falsify. Verification happens outside the page: each release publishes the hashes of its web files, and the user guide explains how to self-host from an archive that was verified first. | M1 | UI, M |
| SEC-074 | On first use, and whenever a credential is added, the web app MUST state plainly that the desktop app or a self-hosted copy is the safer choice for production credentials. | M1 | UI |
| SEC-075 | The web app MUST refuse to run when it is embedded in a frame of a different origin. This MUST be enforced in code as well as by policy, because a policy declared inside the page cannot restrict framing (KC-094, REL-032). | M0 | W |
| SEC-076 | On the web, credentials MUST by default be kept for the session only: held in memory as keys that script cannot read, and gone when the tab closes. Saving a credential on the device is opt-in per connection, off by default, and possible only under a passphrase (SEC-078). | M1 | W, UI |
| SEC-077 | The web app MUST ask the browser for persistent storage when the user first saves something, and MUST show whether it was granted. | M1 | W, UI |
| SEC-078 | On the web, a credential MUST be saved only under keys derived from a passphrase the user sets, using Argon2id (at least 64 MiB memory, 3 passes). Unlocking asks for the passphrase and yields only keys that script cannot read; the key that could release them in readable form MUST NOT be kept after unlocking, so saving another credential asks for the passphrase again. Without the passphrase the saved credentials cannot be recovered, and the app says so when the passphrase is set. | M2 | W, U, UI |
| SEC-079 | The web app MUST NOT save credentials when it is not served from the root path of its origin, because other content on that origin could use them, and MUST say why. Use for the session remains possible there, with a warning. | M2 | W, UI |

## 10. Supply chain and releases

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-080 | Continuous integration MUST run `cargo deny check` (advisories, licenses, bans, sources) on every pull request and `cargo audit` daily on `main`. A known vulnerability with a fix available blocks merging. | M0 | U |
| SEC-081 | `Cargo.lock` MUST be committed and every build MUST use it unchanged. Dependency updates arrive as reviewed pull requests and are never merged automatically. | M0 | U, R |
| SEC-082 | A pull request that adds a dependency MUST state why it is needed, its license, its maintenance state, and whether it runs code at build time. Default features are disabled unless needed. | M0 | R |
| SEC-083 | Workflow actions MUST be pinned by commit hash. Each job declares the minimum `permissions`. No secret is available to code from a fork. `pull_request_target` MUST NOT be combined with checking out the pull request's code. | M0 | U, R |
| SEC-084 | Release artifacts MUST be built only by continuous integration from a tagged commit on `main`, and published with SHA-256 checksums, build provenance attestations and a software bill of materials. | M1 | U, M |
| SEC-085 | From 1.0, Windows artifacts MUST be Authenticode-signed and macOS artifacts MUST be signed with a Developer ID and notarized. Signing keys are held outside the repository. | M7 | M |
| SEC-086 | Secret scanning with push protection MUST be enabled on the repository, and `cargo xtask secrets` MUST check every commit. Test keys are generated when tests run and are never committed. | M0 | U |
| SEC-087 | `main` MUST be protected: changes arrive by pull request, required checks pass, force-pushes are refused. | M0 | R |
| SEC-088 | Static analysis MUST run on every pull request: Clippy with warnings denied, and a code-scanning analyzer for Rust. | M0 | U |

## 11. Privacy

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-090 | The end-to-end suite MUST fail if any outbound request goes to a host outside the allow list or carries an identifier not required by the API. It reads the egress record that test builds write for every request (QA-057). | M1 | E |
| SEC-091 | Remote data MUST NOT be persisted locally except: in the record families that the inventory of [spec 004](004-local-data.md#2-what-is-stored-and-what-is-not) marks as holding it (undo snapshots, which are encrypted, time-limited and can be turned off; and the identifiers, names and literal values in saved queries, history, known names, the activity log and job reports); in files the user explicitly exports or downloads; and, on desktop, in a temporary copy made when the user explicitly opens a file in another application, which is removed on exit and at the next start. Query results, documents, user records and file contents are otherwise held in memory only. | M2 | U, R |
| SEC-092 | **Erase all data** MUST remove the store, its keys and the logs in one confirmed action. A test MUST show that nothing readable remains: on desktop, that the device-bound key and the store files are gone; on the web, that the database and its keys are deleted. The user guide states that a browser may keep deleted bytes on disk until it compacts its storage. | M1 | E |
| SEC-093 | The app and the repository MUST carry a short privacy statement listing exactly what leaves the device, to which hosts, and when. | M1 | R |

## 12. Process

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-100 | This threat model MUST be reviewed whenever a trust boundary, a credential type or an allow-listed host changes, and before every minor release. | M1 | R |
| SEC-101 | A **deep security review** MUST be carried out for any change that touches `auth`, the vault, the store's encryption, the `HttpClient` adapters, a parser of external input, the update check, or a workflow that builds or releases. Its outcome is recorded in the pull request. | M0 | R |
| SEC-102 | Before 1.0 the project SHOULD obtain a review of the credential and storage design by someone who did not write it. | M7 | R |
| SEC-103 | Vulnerabilities MUST be handled as described in [SECURITY.md](../../SECURITY.md): private report, fix, advisory, patched release. | M0 | R |

## 13. Risks that remain

Stated so that nobody assumes more protection than exists.

- **Code running as the user** can use the keychain item and read memory. A passphrase (SEC-004)
  raises the cost; it does not remove the risk.
- **A compromised web host** can serve altered code to everyone who visits it. Self-hosting and
  published hashes let a user avoid this; they do not protect a user who does not check.
- **On the web, saved data without a passphrase is only as protected as the browser profile.** The
  keys are in the same profile as the data, and a script on the same origin can use them even
  though it cannot read them. This is why credentials are never saved on the web without a
  passphrase (SEC-078) and why the app wants an origin of its own (REL-030).
- **A tool with one maintainer has no second person to review it.** Until there is one, reviews
  are carried out by independent automated review and recorded (QA-101). The outside review of
  SEC-102 is the answer to this, and it has not happened yet.
- **Service account keys are long-lived and powerful by nature.** FireCraft protects the stored
  copy; it cannot limit what the key is allowed to do. Least-privilege roles and key rotation are
  the user's controls.
- **Undo has limits.** It cannot reverse changes made outside FireCraft, and it can only restore
  what was captured before the change (see [Data jobs](011-data-jobs.md) for what is captured).
- **Activity-log snapshots are copies of real data.** They are encrypted and expire, but they exist
  on the device until then unless the user turns them off.
