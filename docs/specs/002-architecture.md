# 002 · Architecture

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-22 |

## 1. Purpose

This document fixes the technical shape of FireCraft: the stack, how the code is divided, how the
interface talks to the logic, where desktop and web differ, and the budgets the result must meet.
Decisions are justified in the [decision records](../decisions/README.md); this document states the
outcome as requirements.

## 2. Constraints

These come from the [product spec](001-product.md) and are not open for trade-off inside this
document.

- One Rust codebase produces the Windows app, the macOS app and the web app.
- No server of ours exists. The browser build calls Google's APIs directly.
- Everything saved stays on the device and is encrypted, except a settings sync file the user places in
  their own project (LOC-052).
- The interface is responsive, themed, accessible and fast with large data sets.
- Every operation is available headlessly, so it can be tested and automated.

## 3. Technology choices

| Concern | Choice | Decision |
| --- | --- | --- |
| Language | Rust, edition 2024, latest stable toolchain (1.100 at the time of writing), `unsafe` forbidden | [ADR-0001](../decisions/0001-pure-rust-egui.md) |
| Interface | [egui](https://github.com/emilk/egui) with `eframe`; rendering through `wgpu` (Direct3D 12 or Vulkan on Windows, Metal on macOS, WebGPU with WebGL2 fallback on the web) | ADR-0001 |
| Tabs and split views | `egui_tiles` | ADR-0001 |
| Accessibility bridge | AccessKit, through `eframe` | ADR-0001 |
| Project blueprint | Layered workspace, command registry and design-token discipline modeled on Craft Anything; independent code | [ADR-0002](../decisions/0002-craft-anything-blueprint.md) |
| Code structure | Layered crates with ports and adapters; one command registry behind GUI and CLI | [ADR-0003](../decisions/0003-layered-workspace-command-registry.md) |
| Remote APIs | REST with JSON over HTTPS for everything it can do; gRPC only where REST cannot (Firestore live updates, desktop, from M7) | [ADR-0004](../decisions/0004-rest-first-transport.md) |
| HTTP and TLS | `reqwest` with `rustls` on desktop, with cryptography from `aws-lc-rs` and certificates checked by the operating system (KC-209, KC-210); the browser's `fetch` on the web | ADR-0004 |
| Async runtime | `tokio` on desktop; the browser event loop on the web | ADR-0003 |
| Credential protection | On desktop, a device-bound key in the OS keychain that encrypts everything saved; on the web, keys that script cannot read, with saved credentials under a passphrase | [ADR-0005](../decisions/0005-credential-and-data-protection.md) |
| Local database | `redb` on desktop; IndexedDB on the web; one storage port in front of both | [ADR-0006](../decisions/0006-local-store.md) |
| Serialization | `serde`, `serde_json`; JSON Schema for command parameters through `schemars` | ADR-0003 |
| Translation | A `tr!` macro of our own with plural categories from `icu_plurals`; catalogs compiled into the program | [ADR-0011](../decisions/0011-translation-macro-with-standard-plural-rules.md) |
| Web build | `trunk`, producing static files with no handwritten JavaScript | ADR-0001 |
| Desktop packaging | Windows installer and portable archive; macOS universal disk image | [Delivery](013-delivery.md) |

Library versions current when this was written are in the
[knowledge register, KC-080](../research/knowledge-register.md#rust-ecosystem). The lockfile pins
the exact versions.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-001 | The application MUST be written in Rust only. The repository MUST NOT contain JavaScript or TypeScript files written by hand, and the app MUST NOT embed a webview: no dependency embeds or binds a web-page renderer. `cargo xtask rust-only` refuses the crates it lists as such; a renderer under another name would pass that list, so every new dependency is read for it when it is added. The only JavaScript engine the app may contain is an interpreter written in Rust that runs user scripts (spec 014, ADR-0010); no other feature may depend on it. The generated WebAssembly glue, a static `index.html` and the tab icon that page names are the only web files of the app. Three pieces of JavaScript are written by hand, as text in Rust code, because no browser offers another way: the loading elements of the page, an import map and a loader of a few lines that `cargo xtask wasm` writes and checks byte for byte (SEC-072); the scripts that the browser tests send through WebDriver to read a page's state and to act in it (the prototype of LOC-059 creates databases and keys in the app's page this way); and the small pages and scripts that the browser tests' own server serves. The last two never ship. None may grow into application logic. The browser companion (spec 017) is a separate deliverable: the entry-point JavaScript that browsers require of an extension is allowed only in its own directory, under the decision record that EXT-001 requires. | M0 | R, U |
| ARC-002 | `unsafe` code MUST be forbidden workspace-wide by lint. An exception requires a decision record naming the single module allowed to contain it. | M0 | U |
| ARC-003 | The workspace MUST build with the latest stable Rust toolchain, declared as `rust-version`. Raising it is a pull request of its own. | M0 | U |
| ARC-004 | Non-test code MUST NOT panic on any input from a file, the network, the clipboard or the local store. Lints MUST deny `unwrap`, `expect`, `panic!`, unchecked indexing and unchecked arithmetic on such paths outside tests. | M0 | U, P |
| ARC-005 | Every dependency MUST come from crates.io at a released version, carry a license on the allow list, and be justified by the change that adds it: in its pull request, or, while there is one maintainer, in the comment above its entry in `Cargo.toml` (SEC-082, ADR-0016). A license outside the allow list is admitted only by an exception for one crate in `deny.toml`, which states the reason and the builds the crate is part of. Git dependencies and vendored forks require a decision record. `cargo xtask rules` holds the license exceptions to an accepted list. | M0 | U, R |

## 4. Workspace and layering

```text
crates/
  model             L0  Data types and pure logic. No I/O, no async, no clock.
  i18n              L0  The translation layer: the `tr!` macro, catalogs, plural rules.
  ports             L1  Traits for everything outside the process, plus in-memory fakes.
  auth              L2  Turns a credential into access tokens.
  clients           L2  Typed REST clients: Firestore, Identity Toolkit, Realtime Database,
                        Cloud Storage, project discovery, emulator hub.
  store             L3  Local persistence: encryption envelope, record schemas, migrations.
  engine            L4  Session, connections, command registry, safety policy, jobs,
                        activity log and undo, cost meter.
  ui-core           L5  The interface without its drawing: tokens, view models, what screens say.
  ui                L6  The egui interface: components, screens, shell. `gui` replaces it.
  gui               L6  The GPUI interface (ADR-0019): theme, components, screens, shell.
  platform-native   A   Desktop adapters: HTTP, keychain, redb, files, dialogs, processes.
  platform-web      A   Browser adapters: fetch, WebCrypto, IndexedDB, file pickers.
  testkit           T   Emulator harness, fixtures, UI test harness.
apps/
  firecraft             Desktop app: wires platform-native + engine + ui.
  firecraft-web         Browser app: wires platform-web + engine + ui.
  firecraft-cli         Headless CLI: wires platform-native + engine.
xtask/                  Project automation: ci, fmt, layers, secrets, wasm, trace, e2e, dist.
```

Crates are published under the names `firecraft-<directory>`.

```mermaid
flowchart TD
    subgraph Apps["apps (composition roots)"]
        D[firecraft<br/>desktop]
        W[firecraft-web<br/>browser]
        C[firecraft-cli<br/>headless]
    end
    UI[ui, gui · L6]
    UC[ui-core · L5]
    E[engine · L4]
    S[store · L3]
    AU[auth · L2]
    CL[clients · L2]
    P[ports · L1]
    M[model · L0]
    I[i18n · L0]
    PN[platform-native · adapter]
    PW[platform-web · adapter]

    D --> UI
    W --> UI
    D --> PN
    C --> PN
    W --> PW
    C --> E
    UI --> UC
    UI --> E
    UC --> E
    E --> S
    E --> AU
    E --> CL
    S --> P
    AU --> P
    CL --> P
    P --> M
    UI --> I
    UC --> I
    C --> I
    PN -.implements.-> P
    PW -.implements.-> P
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-010 | A crate MUST depend only on crates in lower layers. Adapters depend only on `model` and `ports`. Only apps depend on adapters, with one exception: the tests of the test kit may use the desktop adapter as a dev-dependency, so that the emulator harness is proven through the app's own HTTP path. `cargo xtask layers` MUST enforce this and run in the gate (QA-093). | M0 | U |
| ARC-011 | Crates other than `ui` and `gui` MUST NOT depend on `gpui`, `egui`, `eframe`, `egui_tiles` or any other interface library. `ui` and `gui` MUST NOT depend on each other: `gui` replaces `ui` (ADR-0019), and an app that ships contains one of the two; `ui-core` is the interface without a toolkit, and never names one. There are three exceptions: the desktop and browser apps depend on `eframe`, and on nothing else of the kind in a release build, to start the application frame; until `gui` ships, the desktop app may also name `gpui` and its Windows and macOS platforms, and the browser app `gpui` alone, behind a feature that no release build turns on (ARC-091), to start the interface that `gui` draws; and the test kit's interface test harness depends on the toolkit's test library, behind a feature that only tests turn on (ARC-091). | M0 | U |
| ARC-012 | Crates in layers L0 to L6 MUST compile for `wasm32-unknown-unknown`. `cargo xtask wasm` MUST check this in the gate (QA-093). | M0 | U |
| ARC-013 | Code that differs between desktop and web MUST live in an adapter behind a port. Layers L0 to L4 MUST NOT contain a compile-time branch on the platform (a `cfg` on `target_arch`, `target_os`, `target_family`, `unix`, `windows` or another platform key, `cargo xtask target-cfg`) except for the `Send` bound described in ARC-041. Code of any layer MAY branch at run time on the `PlatformKind` that the composition root takes from its adapters and passes through `ports` (ARC-022): such a branch chooses between rules, words or features by a value it is given, and never calls a platform's interface itself. | M0 | U, R |
| ARC-014 | `model` MUST have no dependency that performs I/O, reads the clock or generates randomness. Time and randomness reach it as values. | M0 | U |

## 5. Ports and adapters

A port is a trait in `ports`. Layers L2 to L4 see the outside world only through ports, which is
what lets the same engine run on desktop, on the web and under test with fakes.

| Port | Responsibility | Desktop adapter | Web adapter |
| --- | --- | --- | --- |
| `HttpClient` | Send a request, receive a response or a byte stream; enforces the egress allow list | `reqwest` + `rustls` | `fetch` |
| `KeyProtector` | Create and hold the device's keys; seal and open a record for a record family, and compute keyed hashes, without handing key bytes to callers; from M2, on the web, the vault's operations under a passphrase (ARC-024) | Key in the OS keychain; family keys derived in memory | WebCrypto keys that script cannot read |
| `Signer` | Import a service account private key, return a sealed form that can be stored and loaded again, and sign assertions, without exposing the key to callers | Pure-Rust RSA | WebCrypto `sign` |
| `KvStore` | Ordered key-value storage with atomic write batches and range scans | `redb` | IndexedDB |
| `WholeStoreWrite` (from M2) | Write records, keys and the copy kept before a migration in one transaction, for the web passphrase and the deletions that remove the copy (ARC-024) | Not available until SEC-004 (M13) | One IndexedDB transaction over every object store |
| `Clock` | Current time; monotonic time | System clock | `performance.now`, `Date` |
| `Random` | Cryptographically secure random bytes | OS generator | `crypto.getRandomValues` |
| `FileSource` / `FileSink` | Streamed reading and writing of user-chosen files | Filesystem | File and File System Access APIs |
| `FilePicker` | Ask the user to choose files or a save location | Native dialogs | Browser pickers |
| `Opener` | Open a URL in the system browser | OS shell | New tab |
| `Process` | Find and run an allow-listed external program (`gcloud`, SEC-011): give the folders to search (CON-125), say whether a path names a file, examine a location without running it (SEC-126), and run a confirmed location with constant arguments under an output limit and a time limit (SEC-061, SEC-119), capturing what it writes | Child process | Not available |
| `LocalListener` | Accept loopback connections: the OAuth redirect (SEC-127) and the automation server (SCR-124) | Loopback TCP | Not available |
| `HubLocators` | Read the hub locator files the Firebase CLI writes, `hub-<project>.json` in its temporary directory (KC-019, KC-406, CON-030): at most 64, the newest first, each at most 16 KiB, regular files only, never through a link; the caller names no path | The temporary directory as the CLI names it | Not available |
| `Spawner` | Start a background task; yield so that input and rendering can run | `tokio` | Browser task queue (tasks, not microtasks, which would not let the page render) |
| `InstanceLock` | Ensure one writer to the store | File lock | Web Locks API |
| `LogSink` | Keep log records, which are already free of secrets and data values when they reach it (ARC-081) | Rotating files (ARC-080) | A ring buffer in memory |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-020 | Every port MUST have an in-memory fake in `ports` suitable for deterministic tests, including injectable failures and a controllable clock. | M0 | U |
| ARC-021 | The `HttpClient` port MUST be the only way any crate opens an outbound network connection, and inbound connections MUST be accepted only through the `LocalListener` port, on loopback (SEC-127, SCR-124). One request does not go through the port: at start the web app asks the page's own origin for `canonical-origin.txt` (REL-034) with a `fetch` of the web adapter's own, without cookies and following no redirect, and only where SEC-021 lets it. The port admits only the hosts of SEC-020, and the page's own host, which may be any, would be admitted there for every request. A protocol that is not plain request and response over HTTP (the gRPC listener of FS-250, the MongoDB protocol of FS-269) MUST go through a port that enforces the egress allow list and the resource set exactly as `HttpClient` does (SEC-020, SEC-027). Only the platform adapters may depend on a networking library. Beside the desktop adapter, only the CLI turns on `tokio`'s `net` feature, and not `full`, because `tokio`'s signal handling on Unix, with which the CLI stops cleanly on Ctrl-C, does not compile without it; the CLI opens no connection with it, and the bans on calls below hold for it too. The layering check enforces this on direct dependencies and, for the desktop networking libraries, through other crates as well (normal and build dependencies, followed as far as `tokio`, an interface library or another workspace crate, and not below them). It also refuses, outside the desktop adapter, a direct dependency on a system crate with safe socket calls, and in every manifest a `Networking` or `Web` feature of the `windows` crate. The lint configuration bans, outside the HTTP adapter, the calls that build a client, change the trust store, route a connection or log traffic, and in every crate the standard-library and `tokio` calls that open a listening or datagram socket over TCP or UDP, a Unix domain socket, or a `tokio` named pipe. Neither check covers a named pipe opened as a file, or networking reached below `tokio` or below an interface library; the review of each added dependency (SEC-082) and the security review look for them. Test code is the one exception: the test kit's stand-in servers and harnesses, the tests of any crate and the desktop adapter's test-only stand-in browser listen on and connect to loopback directly; every listener outside the adapters comes from the kit's `net` module, each such call states its reason, and none of this code is in a release build (ARC-091). | M0 | U, R |
| ARC-022 | A capability absent on a platform MUST be reported by its adapter as *unsupported* with a reason, never as an empty success. The engine exposes the set of capabilities so the interface can hide or explain features (PRD-003). Every reason and every partly supported operation that an adapter can report is listed in one place in the ports crate, and the interface has words for each in every language, so a report never shows a code. | M0 | U, UI |
| ARC-023 | The device's keys (on desktop the device-bound key and every key derived from it, on the web the vault's key objects) MUST be held only inside the `KeyProtector` and `Signer` adapters. The `store` crate passes plaintext and associated data to `KeyProtector` and stores what comes back; it never sees the bytes of those keys on any platform (CON-012, LOC-014). A service account's private key is a credential, not one of the device's keys. On the web it is a key object that script cannot read from the moment it is imported, and only the `Signer` adapter holds it for longer than one operation. A key that is saved under a passphrase (SEC-078) is also in the hands of the `Vault` port's adapter, during these operations only. While the key is saved, the adapter holds its PKCS #8 bytes, in buffers that erase themselves, from the call until they are encrypted, which includes the derivation from the passphrase, and the key object that script cannot read, until the key is stored and it hands the object to the `Signer`. At an unlock it holds the key object that script cannot read, until all keys are unwrapped and it hands this one to the `Signer`. While the passphrase is changed it unwraps one key after the other as an extractable key object, because WebCrypto wraps no other, wraps it under the new key and drops it before the next; it never reads the bytes out. On desktop the `Signer`'s sealed form is the key's PKCS #8 encoding (ADR-0014): it passes, only in buffers that erase themselves (CON-012), through `auth`, the engine and the store, which seals it in a `credentials` record under the device's keys, and it is written nowhere else. | M1 | U, R |
| ARC-024 | A `KvStore` transaction MUST be a batch of writes and deletes prepared beforehand. A batch MAY carry one precondition, that a named key still holds given bytes, which the adapter checks inside the transaction and which aborts the whole batch when it does not hold (ARC-045). No port method may read, wait for other work and then write inside one transaction, because browser engines differ in what becomes of a transaction that is made to wait: Firefox and Safari refuse its next request and Chrome admits it (KC-089), so nothing may depend on either answer. Sequences that need read-modify-write are serialized by the engine under the instance lock. From M2, on the web, the `KvStore` and `KeyProtector` adapters MUST offer together one more operation, which writes a batch of records, keys and the copy of LOC-022 prepared beforehand like any batch, in one IndexedDB transaction over every object store of the database, with the epoch precondition of ARC-045, and reads nothing inside the transaction but the epoch; only setting, changing and removing the web passphrase (SEC-130) and a deletion that also removes the copy (LOC-073) use it. It is the one method of the port trait `WholeStoreWrite` in `ports` (module `kv`), `write_whole`, which takes a `WholeBatch`: a `WriteBatch` of `records` with its precondition, the changes to `keys` (put a wrapped key, the `passphrase` record or a key object the `KeyProtector` adapter holds, under its name; delete a name), and the changes to the copy (clear it, or put and delete in its records and keys). The web adapter implements it over the database that both adapters open; desktop has no such operation until SEC-004 (M13), and the engine is given none there. From M2, the web `KeyProtector` adapter MUST offer the vault's operations, and is the only code that holds the derived key while one runs (SEC-078): the vault's state (SEC-129), unlocking with a passphrase, and setting, changing and removing the passphrase (SEC-130), each of which prepares the `WholeBatch` above and seals under keys that are not yet live; at unlock it hands the `Signer` adapter the signing keys it unwrapped, as key objects. Each of these operations has an in-memory fake (ARC-020), and on desktop each fails as `Unsupported` (ARC-022) until SEC-004 (M13). | M1 | U, W |
| ARC-048 | The web adapter MUST give the program that shows the interface in the page four things of the browser that no port covers, without naming an interface toolkit. The first is a request to confirm leaving the page (`window.onbeforeunload`) that is set and cleared only when what it stands for changes, that is gone when its owner is, and that is taken back for good before the page loads itself again (LOC-069) and when the app has crashed. The second is whether the browser says that it has no network (`navigator.onLine`): a browser that says nothing counts as online, each change is told once, and nothing is sent to find out. The third is the files dropped on the page: a bounded number of each drop, each under a path of the page's own making that opens it once through the file port, until the next drop, until the program lets go of them or until it stops listening. The fourth is whether a toolkit that makes its own canvas has graphics to draw with: whether the browser offers any, that the toolkit's start failed, which is told once and never concluded from time alone while its canvas is there, and that the browser took the graphics away later, as far as the browser says so, which it does of WebGL 2 and not of WebGPU. What the app does with the four is required, and shown, by UX-365, PRD-017, CON-010 and PRD-002. | M2 | U, W |
| ARC-093 | A request given to the `HttpClient` port MUST carry a destination class: real project, emulator, or application (the release check only). A request made for a connection carries that connection's class; a request made while a connection is being added carries the class of the connection being created; a discovery probe carries emulator; the token-information call (CON-021) carries real project (SEC-054). The adapter MUST refuse a request whose host belongs to another class. | M1 | U |

## 6. The engine: commands, events, jobs

Everything the user can do is a **command**: a named operation with typed parameters, registered
once in the engine and invoked the same way by the GUI, the CLI and tests.

```text
CommandSpec
  id            "firestore.documents.query"        stable; <service>.<nouns>.<verb>
  title         translation key
  summary       translation key
  params        Rust type → JSON Schema
  result        Rust type → JSON Schema
  effect        local | read | write | destructive  the strongest effect any invocation can have
  external      no | yes                            also sends data to a host outside Google's APIs
  scope         app | connection | resource
  runs_as       call | job                          a job reports progress, can be cancelled and resumed
  undo          none | inverse | snapshot           how the activity log can reverse it
  confirm       none | required                     for a local command that deletes saved data
  estimate      optional: predicts items and bytes touched, for previews and cost
```

Command IDs are lowercase, dot-separated, with a plural noun and words inside a segment joined by
an underscore: `auth.users.revoke_sessions`. Commands that belong to no service omit the first
segment: `connections.add_emulator`.

**Effects** are defined once, here, and used by the safety policy:

| Effect | Meaning |
| --- | --- |
| `local` | Touches only the local store or the interface. No request to a project. |
| `read` | Reads remote data. Changes nothing remotely. |
| `write` | Adds items, fields or values, or changes the values the user named. Nothing is removed and nothing else changes. |
| `destructive` | Removes something: deletes an item, a field or a subtree; makes it unreachable at its previous address (move, rename of an item or a field); or replaces existing content from another source (overwrite or merge on import, copy, transfer or upload). |
| `external` | Sends data to a host that is not a Google API for the user's own projects: a model endpoint the user added for the assistant ([spec 016](016-assistant.md), M12), or a host the user approved for a script (SCR-092 in [spec 014](014-scripting-automation.md), M9). It changes nothing remotely by itself. Nothing leaves before the user has seen and approved where it goes, in the form the defining specification states: each send to a remote model endpoint is previewed in full and confirmed (AST-021); the preview may be turned off only for a loopback endpoint (AST-023); an embeddings fill is confirmed once, with a sample (AST-082); and a script reaches only the origins the user approved for that script's exact content, with every request listed as it is made (SCR-092). An invocation can reach only the hosts shown. A command may be `external` and also `write` or `destructive`; the safety policy then applies as well. |

The first four effects are ordered from weakest to strongest, and a command declares exactly one of
them. `external` is a separate mark that a command carries beside its effect: a script that deletes
documents and calls an origin the user approved is `destructive` and `external`. Where a command
table in these specifications gives `external` alone, the effect is `local` with the mark.

A command declares the strongest effect it can have. For a given invocation the engine computes the
actual effect from the invocation's parameters and the local records they name, before any request
is sent, by a rule that the command's table states; the computed effect is never stronger than the
declared one and never weaker than what the invocation does (ARC-032). It may be weaker: an import
with "skip existing" is a `write`; the same import with "overwrite" or "merge" is `destructive`. An
edit that removes a field, or replaces a value with one from another source, is `destructive`; one
that only adds fields or sets values the user typed, over existing values included, is a `write`. An
undo has the effect of the requests it issues, which its log entry fixes before anything is sent:
undoing a creation deletes, so it is `destructive`; undoing an edit puts back values from its
snapshot, another source, so it is `destructive` whenever it puts a value over an existing one, and
a `write` only when it recreates fields or items that are absent. A paste over existing values is
`destructive` for the same reason: its values come from the clipboard, not from the user's typing.
The safety policy acts on the invocation's computed effect.

A command also runs one way: as a call or as a job. An operation that suits a call for a few items
named in the invocation and a job for many is two commands, the call and the job, each due in its
own stage. A command table gives each command's declared effect and, where an invocation can be
weaker, the rule; and where its commands arrive in different stages, the stage of each.

The safety policy protects remote data, so `local` commands are outside it. An `external` invocation is gated by the approval described above, as the specification that defines it states. A local command that
deletes saved data (removing a connection, clearing a record family, erasing everything) declares
`confirm: required` instead: the interface asks first, and the CLI needs an explicit flag.

```mermaid
sequenceDiagram
    participant V as Interface or CLI
    participant E as Engine
    participant P as Safety policy
    participant L as Activity log
    participant R as Remote API

    V->>E: invoke(command id, params)
    E->>P: check(effect, connection, estimate)
    alt needs confirmation
        P-->>V: confirmation required (what, how many, where)
        V->>E: confirm(token)
    end
    E->>L: begin entry (before-images when undoable)
    E->>R: request(s) with preconditions
    R-->>E: response(s)
    E->>L: complete entry (outcome, after-state)
    E-->>V: events: started, progress, partial results, finished or failed
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-030 | Every operation that reads or changes remote data or the local store MUST be a registered command. The interface MUST NOT call clients or the store directly, nor any adapter but those this row names. Actions that only change what is shown (switching a view, resizing, sorting loaded rows, copying to the clipboard) are interface-only and need no command. On the web `crates/gui` writes copied text through a port that it declares (`Writer`), and `crates/ui` empties the clipboard through one (`ClipboardWriter`, SEC-033) and copies through the toolkit; the web app implements both with the web's platform adapter. On desktop the toolkit writes the clipboard. Also interface-only are choosing, reading and writing a file the user chose, opening an address in the system browser, reading the system's time zone and whether it shows a 12- or a 24-hour clock, and asking the browser to keep the app's data (SEC-077), which the interface does through the `FilePicker`, `FileSource`, `FileSink`, `Opener`, `LocalTimeFormat` and `PersistentStorage` ports, and running and timing its own work through `Spawner` and `Clock`: none of them reads or changes remote data or a record of the store, and what a file holds reaches the store only as the parameter of a command. Opening the store when a program starts is the work of the program's composition root, which calls the engine for what the command `store.open` does; every later opening is that command, but for one. When the user chooses on the web to take the store over from another tab (ARC-045), the interface asks the composition root, which calls the engine in the same way and lets this one opening take the store. The interface also calls the engine without a command to go on without saved data (SEC-129), to read the states of the store and of the vault, to take what changed since it last looked, to read how many invocations that may reach remote data were started, to tell it how the system shows times (ARC-072), and to switch verbose logging: none of these changes a record of the store. | M1 | U, R |
| ARC-031 | Command IDs MUST have the form given above: two or three segments separated by dots, each starting with a lower-case letter and holding lower-case letters, digits and single underscores between words, at most 64 characters in all. They MUST be stable: renaming or removing one is a breaking change that needs a changelog entry and, after 1.0, a deprecation period of one minor release. | M1 | U |
| ARC-032 | Each command MUST declare the strongest effect any invocation of it can have, as defined above, and the engine MUST compute each invocation's effect from its parameters and the local records they name, before any request is sent: never stronger than the declared effect and at least as strong as what that invocation does. Tests MUST fail if a `read` invocation issues a mutating request, a `write` invocation deletes an item, removes a field or replaces a whole document, or an `external` invocation reaches a host other than the one shown to the user. From M2, with paste and undo, tests MUST also fail if a `write` invocation puts over an existing value one that the user did not type. | M1 | U, C |
| ARC-033 | The engine MUST run every invocation whose computed effect (ARC-032) is `write` or `destructive` through the safety policy ([spec 003, section 7](003-security-privacy.md#7-protecting-the-users-data-from-mistakes)) before any request is sent. No caller can bypass it. The gate exists from M1 with the read-only rule (SEC-050), proven with a write command that only test builds register (QA-057); the other rules join it in the milestones spec 003 gives them. | M1 | U, E |
| ARC-034 | Every action the interface can trigger MUST be a variant of one action enumeration in the `ui` crate. A headless-parity table in the test suite MUST map every variant to either the command that performs it or the mark "interface-only" with the reason. A variant without a row MUST fail the build. An action is what can be reached from more than one place or from the command palette: it starts or cancels a command on a connection or on the device, or opens a dialog of its own. A handler that acts only inside the dialog or flow that draws it (a step, a choice between the dialog's own pages, Back, Cancel, the confirmation of what the dialog asked) is not an action. A handler that starts or cancels an engine command on a connection or an account goes through the enumeration even when only one control draws it: Home's menu, the overview's refresh, credential and account actions, and a Google account's actions. | M1 | U |
| ARC-035 | The CLI MUST be able to list commands with their schemas and invoke any command by ID with JSON parameters, returning JSON results and a non-zero exit code on failure. Parameters come from an argument, a file or standard input, are limited to 16 MiB, and a key given twice is refused. The exit codes are fixed: 0 success, 1 the command failed or was refused, 2 the command line or the parameters cannot be read, 70 the CLI crashed (SEC-043), 74 the output could not be written, 130 the user interrupted it, whether before a command runs, while it runs, or a second time while it is being cancelled. A command that has begun work a cancel does not drop (ARC-037, SEC-092) goes on after the first interrupt: the CLI says so on standard error at once (`cli.interrupt.command_goes_on`), and the exit code is that of the outcome. An output that cannot be written is a full disk, a handle that refuses writes, or on Windows a stream the CLI was started without. On macOS and Linux a closed stream cannot be told from output sent to `/dev/null` and is treated the same (KC-227). A pipe whose reader has gone is not a failure. In text taken from the command line, control characters, format characters and line separators are escaped before it is printed. | M0 | E, U |
| ARC-036 | Commands MUST deliver results as a stream of events (started, progress, partial result, finished, failed, cancelled), read by one consumer. Progress is a level and not a history: only the latest unread value is kept. Partial results are never dropped while the invocation runs and has neither been cancelled nor lost its handle: at most 64 wait unread, and the command waits for room before it adds another. Exactly one of finished, failed or cancelled ends the stream, and nothing follows it. An invocation the engine refuses yields only failed, and a command that panics ends as failed. Cancelling an invocation, or dropping its handle, discards what waits unread, except a started event not yet read, and after that only the end is delivered. A cancelled invocation ends as cancelled when its work stops or reports the cancellation, as finished when the work had completed at the same moment, and as failed when the work fails for a reason of its own. The interface is told when an empty stream gains an event and when it ends, and renders partial results as they arrive. | M0 | U |
| ARC-037 | Every command that performs network I/O MUST be cancellable, and cancellation MUST stop further requests within one second. From M2, cancelling withdraws a request that has not left (ARC-052) and drops a read that has; a request that changes remote data and has left when the user cancels is not dropped: its attempt runs to its answer or its time limit, no further request is sent, and the command ends with what that attempt gave, an unknown outcome included (JOB-260). | M1 | U, C, W |
| ARC-038 | A command that runs as a job MUST record checkpoints in the store so that it can resume after cancellation, failure or restart, as specified in [Data jobs](011-data-jobs.md). | M3 | E |
| ARC-039 | A command MUST be declared `interactive_only` when it changes what protects the user or hands out a credential: one that changes connections, credentials, settings, automation or assistant settings; one that clears or exports the activity log; one that changes a read-only mark, an environment tag, a resource set or masking rules (SEC-050, SEC-051, SEC-110, SEC-111, SEC-027, JOB-254); one that hands out a credential for someone else to use (SEC-116); and every `local` command that requires a confirmation. The engine MUST refuse an `interactive_only` command invoked by a script, an automation client or the assistant, whatever their settings; only the interface and the CLI may invoke it. A test MUST list the commands of each of these classes and fail if one lacks the mark. | M1 | U |
| ARC-095 | A command's parameter schema MUST mark each field that holds a private key, a token or a passphrase with `"x-firecraft-secret": true`, and the CLI MUST refuse parameters given as an argument that hold a marked field; such parameters come from a file or standard input (PRD-020, ARC-035). `firecraft-cli run` refuses a marked field given in `--params` with `cli.params.secret_on_command_line` and exit code 2, before the command is looked at. | M1 | U |

## 7. Concurrency

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-040 | The interface thread MUST NOT block on I/O, locks held across I/O, or computation longer than 4 ms. Such work runs in engine tasks and reports back through events (ARC-036). An instrumented test asserts the frame time of the shell under a slow command, and that of a long list while the window is resized (the list of libraries in Settings, About), against the same resize without the list. | M0 | U, R, UI |
| ARC-041 | Engine code MUST be written once for both targets. Futures are `Send` on desktop and need not be on the web; this difference is expressed once, by the marker traits and the boxed-future alias in one module of `ports`, not by duplicated code. | M0 | U |
| ARC-042 | On the web, where there is one thread, CPU-bound work (parsing, encoding, diffing) MUST yield through the `Spawner` port at least every 8 ms. Deriving a key from a passphrase is exempt: it runs only when the user submits the passphrase and shows a progress state while it runs. | M3 | B, W |
| ARC-043 | The interface MUST repaint only in response to input, an engine event or an animation in progress. It MUST NOT repaint continuously while idle: a test counts the repaints over a period with no input and expects none. | M0 | U, UI |
| ARC-044 | Concurrent requests to one remote service MUST be bounded per connection (default 8, configurable) and MUST back off on rate-limit responses as in ARC-052. The bound is one gate for each connection, shared by every client built for it, in which requests wait in the order they came; a request holds its place until its response body ends. | M1 | U |
| ARC-047 | An answer MUST reach only the tab, connection and database that asked for it, however late it comes. Closing a tab, or showing something else in it, MUST cancel its requests at once and free the data it held. | M2 | U, UI |
| ARC-045 | Two instances MUST NOT write to the local store at the same time (`InstanceLock`). On desktop a second launch of the app focuses the first and opens no window. The two find each other by files in the store's folder, without a socket or a pipe (ARC-021): the first holds the lock of a file of its own there, and a later one leaves an empty file, which the interface of the first takes away once it has shown its window. A first one that is quitting answers no more, and the later one takes its place, with the store, as soon as it has ended. A question that the first cannot take away, as while another program holds the file open, is tried again, and the window does not come forward for it twice, unless another start asks meanwhile: each one marks the question with the time at which it asked. A later one that cannot leave its question yet, because another program keeps the file to itself, tries again for as long as it would wait for an answer; one that is refused access, as Windows does for a moment while the first takes a question away, tries again a few times only. The first marks when it took its place by the time its lock file was last changed. A later one waits for an answer or an end for three seconds, or, when that time is less than 15 seconds past and the first may still be opening its window, for up to 15 seconds; a time that is still to come gives three. A question that it could leave only late has at least one second for its answer, so that no start waits longer than 16 seconds. After that, as when the first hangs, the later one opens its window, without the store's lock, and leaves its question to any other start that waits. A CLI command run while the app holds the store fails at once with a message that the app is running and holds the store; from M9 it is instead handed to the app over a local channel that only the same operating-system user can open, and runs there (SCR-109). On the web a second tab offers to take over. An instance that does not hold the lock MUST refuse `write` and `destructive` commands and every change to saved data, MUST pause its jobs so that the holder can resume them, and MUST say why; from M2 such an invocation is refused with `activity.log_unavailable` (SEC-125). Because a tab that lost the store may still have a write in flight, taking the store on the web (the first tab's included) MUST raise the store's epoch, the meta record `_meta/g<m>/epoch` of the live meta generation *m* (LOC-064, a 64-bit unsigned big-endian integer sealed like the other meta records, taken as 0 while absent), by one in the IndexedDB transaction that takes the store; and every write transaction of a tab MUST read that record within the same transaction and abort, changing nothing, when it is not the epoch that tab holds. Since nothing is decrypted inside a transaction (ARC-024), a tab opens the epoch and seals the next value beforehand, and both checks compare the stored bytes with the sealed value that tab read or wrote; a takeover is also conditional on the bytes of `_meta/g<m>/count` that the tab read at open, so that it never lowers a count another tab raised, and a takeover that finds other bytes of either record starts again, after a wait drawn from the `Random` port so that two tabs differ, below 100 ms before the second attempt and doubling each time; after five attempts in all it stops with an error that says another window took the store (`store.epoch.takeover_failed`). Deleting a key is such a write: `KeyProtector::forget` and `retain` take the condition, and an adapter that deletes keys checks it in the transaction of the deletion and deletes nothing when it does not hold (`kv.precondition.failed`); the desktop adapter, whose keys are derived and never deleted, does not read it. A browser that offers no Web Locks writes nothing (`store.locks_unavailable`). The interface learns that a tab lost the store from the instance guard (`InstanceGuard::lost`), without polling; the epoch fences the writes whatever the tab believes. A tab that finds its lock taken while it is opening the store opens nothing. One that raised the epoch before it could tell has taken it from the tab that holds the lock: that tab's next change is refused, and at its next use of the store it lets its lock go, asks for it anew and opens the store again, so that only the tab that is granted the lock raises the epoch. A browser may give back a lock that was let go only some turns of the page later, so the tab asks for it up to 20 times in that one opening, a turn of the page between two; when it is not granted by then, the tab says that another tab holds the store and asks again only when the user tries again. Where the lock is granted the session goes on: a credential kept for the session only (SEC-076), a pasted token (CON-026) and a Google sign-in that waits for its answer (CON-132) go back to the connections and accounts they belong to, but never to a connection that another tab removed meanwhile, or whose project, sign-in method, credential, principal (or the label that stands for it, CON-029) or emulators it changed. Where it is not granted they are dropped, as at every other loss of the store. A command that is cancelled while it opens the store ends at once, and the opening goes on by itself: the next use of the store waits for the same opening, so that no call of an adapter still under way meets a second one. Where it cannot go on, as in a program that ends, it leaves the store closed: the next use of the store opens it, and asks for the lock as the dropped one did. A request in flight that changes remote data goes on while the lock is asked for anew, and is cancelled as at every other loss when the lock is not granted, when asking for it fails, or when the opening ends without it. On desktop the instance lock is exclusive for the life of the process and no epoch is kept. From M2, a web tab with a passphrase set asks for the Web Lock only once it is unlocked, in the order SEC-129 gives. From M2, a tab or program that learns that it no longer holds the store MUST cancel, within one second (ARC-037), every request it has in flight that changes remote data, and MUST write no outcome for them. A change stopped before it left ends as failed with `activity.log_unavailable` (SEC-125) and the state `held_elsewhere`, not as cancelled, unless the user had cancelled it before. After a takeover is committed, the tab MUST read the store's own records again before it seals anything, because the tab it took the store from may have raised a count in the meantime. An instance commits nothing that rewrites pointers or counts until it holds the store. | M1 | U, P, E, W, UI |

## 8. Platform capability matrix

The same features ship everywhere unless this table says otherwise. Each row with a difference has
a technical cause.

| Capability | Desktop | Web | Cause of the difference |
| --- | --- | --- | --- |
| Start with no network | Yes | Only if the page is already loaded | The web build has no service worker, which would need handwritten JavaScript (ARC-001) |
| Connect with a service account key | Yes | Yes | |
| Connect with the `gcloud` sign-in | Yes | No | A browser cannot read local credential files or run programs |
| Connect with a pasted access token | Yes | Yes | |
| Connect with the Firebase CLI sign-in (CON-124) | No | No | The Firebase CLI prints no short-lived token (KC-170), and FireCraft never reads its stored one; **Add connection** offers the `gcloud` method |
| Save credentials on the device | Yes | Only under a passphrase (SEC-078); otherwise for the session | The browser has no secret store bound to the user; keys kept by a page live in the same profile as its data |
| Connect to emulators | Yes | Loopback only, and not in Safari | Browsers restrict calls from a secure page to plain-HTTP hosts other than loopback (KC-022), and Safari blocks loopback too (KC-305); the page's security policy is fixed when it is built (SEC-070) |
| Use the CLI while the app is open | Through the running app (SCR-109) | Not applicable | One instance holds the store (ARC-045), so the CLI passes its commands to the app |
| Find running emulators | Hub probe and locator file | Hub probe on the default port | A browser cannot read the temporary directory (KC-019) |
| Find emulators at start (CON-117) | Yes, when the setting is on | No: the web app looks only when the user asks | A browser may ask the user for permission before a page reaches this computer (KC-302, KC-304), and a question at every start that the user did not cause would be asked for nothing (CON-030) |
| Screen readers and other assistive technology | Yes | No; the web app says so at first run and on Home | The toolkit's web runner exposes no accessibility tree (KC-086) |
| Google sign-in (CON-080) | A session that is renewed without the user | Not before M11; then about one hour, and the user signs in again | Browsers without a backend get no refresh token (KC-005) |
| Vault | Key in the OS keychain; on Linux without a Secret Service, credentials for the session only, or under a passphrase from M13 (SEC-114) | Browser keys that script cannot read | No OS keychain in the browser |
| Local store durability | Durable | Durable only if the browser grants persistent storage | Browsers may evict site data under storage pressure |
| Import from files | Any size, streamed | Any size, streamed | |
| Export to files | Any size, streamed | Streamed where the File System Access API exists; otherwise built in memory with a size limit | API availability differs by browser |
| Download a Storage folder | Yes | Only where the browser offers directory access | API availability differs by browser |
| Resumable Storage upload | Yes | Only once KC-015 is confirmed; otherwise single-request uploads | A response header must be readable cross-origin |
| Conditional Realtime Database writes | Yes | Only once KC-015 is confirmed; otherwise an explicit unconditional write | A response header must be readable cross-origin |
| Open a file in the system's default app | Yes | No | A page cannot launch local applications |
| Background jobs | Run while the app is open | Run while the tab is open; background tabs are slowed by the browser | Browser scheduling |
| Firestore live updates (FS-250, from M7) | Yes, gRPC (KC-122) | Polling at an interval the user sets | No documented browser transport (KC-032) |
| Copy a chart as an image (DSH-063, from M8) | Yes | Where the browser allows writing images to the clipboard | Clipboard support for images differs by browser |
| Realtime Database live updates | Yes | Yes | Server-sent events work with `fetch` |
| Command-line interface | Yes | No | A page is not a program that a terminal can start |
| Install the CLI from the app | Yes | No | There is no CLI on the web |
| User scripts and job transforms | Yes | Yes, once KC-135 confirms that the interpreter builds for WebAssembly | Interpreter support (SCR-005) |
| Script file access | File picker and save dialog | File picker and download | Browser file APIs |
| A folder granted to a script run | Yes | No | A browser offers no folder grant whose links and relative paths FireCraft can check (SCR-093) |
| A proxy | None until M2 (SEC-028); from then the system's or one the user enters, when turned on (SEC-123) | The browser's own | A page cannot choose how its requests are routed |
| Following a redirect | After the egress policy has checked the target (SEC-023) | No | A page cannot read where a redirect leads |
| HTTPS requests from a script to origins the user approved (SCR-092) | Yes | Not in the reference deployment; a self-hosted build may add origins to its own policy | The page's security policy is fixed when it is built (SEC-070) |
| Enterprise databases over the MongoDB protocol (FS-269) | Once KC-126 is verified | No | A page cannot open the connection the protocol needs |
| Automation server over standard input and output | Yes | No | It is started from the CLI |
| Automation server over HTTP | Yes, loopback only | No | A browser page cannot listen for connections |
| Native menus, file drag-out | Yes | Browser tabs | The browser owns the window, its menus and what may be dragged out of a page |
| Several windows (UX-300, UX-302) | Native windows of one process, sharing state | A second browser tab runs a second instance that cannot write while another holds the store, and offers to take over | One store, one writer (ARC-045) |
| Open FireCraft links (UX-335, UX-336) | `firecraft://` links | `https` links to the app's origin with the target after `#` | A page cannot register a custom scheme (KC-187) |
| Always-on-top window (UX-303) | Yes | No | A page cannot set its window's level |
| Model endpoints for the assistant (AST-100) | Loopback, and hosts the user adds | Loopback, if the local server allows the app's origin; a self-hosted build may add hosts to its own policy (ASQ-1) | The page's security policy is fixed when it is built (SEC-070) |
| Native messaging host for the browser companion (EXT-081) | Optional, off by default | Not applicable | A page cannot install programs |
| Update notification | Optional release check | Not needed; shows the served build | |
| Emulators on other hosts or over HTTPS (CON-035, CON-122) | Yes | No | The page's security policy is fixed when it is built (SEC-070) |
| Settings sync to the user's own project (LOC-052) | Yes | Yes | |
| Download and verify an update (REL-052) | Yes | Not needed | The web build is always the served version |
| Register the link scheme and bundle file type (REL-059, REL-060) | Installers, deb and rpm | No | A page cannot register handlers outside the browser |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-046 | This matrix MUST be kept true. A test MUST compare the capabilities each adapter reports with a checked-in copy of the matrix, so that a difference cannot appear or disappear silently. | M1 | U |

## 9. Errors and retries

Every failure reaches the user as one error type with a category, a message in plain language, the
technical detail for diagnostics, and what to do next.

| Category | Typical cause | Retried automatically | What the user sees |
| --- | --- | --- | --- |
| `Auth` | Credential missing, expired, revoked | Once, after refreshing the token | What to re-connect and how |
| `Permission` | The credential lacks an IAM permission | No | The permission or role that is missing, when the API names it |
| `NotFound` | The resource does not exist (any more) | No | What was looked for |
| `Conflict` | A precondition failed: the data changed since it was read | No | That it changed, with the option to reload and compare |
| `Quota` | Rate limit or quota exceeded | Yes, with backoff, when ARC-053 allows (ARC-052) | That FireCraft is waiting, and why |
| `Network` | Offline, DNS, TLS, timeout, or a 5xx answer from Google's service | Yes, with backoff, when ARC-053 allows (ARC-052) | That the network or Google's service is the problem |
| `InvalidInput` | A value breaks a documented limit or rule, or names a host outside the egress allow list | No | Which value and which rule, before anything is sent where possible |
| `Unsupported` | The platform, edition or emulator cannot do this | No | Why, and what would work instead |
| `Cancelled` | The user stopped it | No | What was and was not done |
| `Internal` | A bug | No | An apology, a diagnostics bundle to copy, and a link to report it |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-050 | Every error shown to the user MUST carry a category from this table, a translated message, and a next step. Raw API payloads appear only in an expandable detail section, after redaction. One function of the interface turns an error into what is shown, and it records the error's category and code so that the diagnostics (ARC-082) count the errors shown by category and code, never by message. | M1 | U, UI |
| ARC-051 | Google API error responses MUST be mapped to categories by their documented status, not by matching message text. From M2, where one status has two meanings the request decides, never the message: `FAILED_PRECONDITION` answering a `commit` is `Conflict` (`google.failed_precondition`), and answering any other request it is `Unsupported` (`google.precondition_not_met`), because the state of the database and not a change to the data the user read stands in the way (KC-475, KC-544, KC-565, KC-622). `ABORTED` is `Conflict` (`google.aborted`) and is never retried: Google has the caller retry at a higher level (KC-622), which here is the user. An HTTP 409 whose body names no status is read as `google.already_exists`. | M1 | U, C, P |
| ARC-052 | A request that fails with the category `Quota` or `Network` MUST be retried when ARC-053 allows, after a delay drawn uniformly between 0 and min(32 s, 0.5 s × 2^(n−1)) before the n-th retry (full jitter), with at most `network.retry_attempts` attempts in all (default 5, from 1 to 10, where 1 means no retry) and no attempt started later than 60 s after the first. A wait that the answer asks for, by a `Retry-After` header or a `google.rpc.RetryInfo` detail, replaces the drawn delay when it is longer, and a wait that would end beyond those 60 s ends the retries at once; the register does not record whether Google's APIs send either, so FireCraft MUST behave correctly with neither. While it waits, the command reports a progress event that names the cause and the time left (ARC-036), and cancelling ends the wait at once (ARC-037). When the retries end, the command fails with the last attempt's error, which carries the facts `attempts` and `waited_ms`. The renewal and single retry of an `Auth` failure (CON-052) are not counted among these attempts. Each attempt of a request that changes remote data MUST be given at most 60 seconds from the moment it starts, connecting included, to its last byte received (it starts when the request is admitted for sending, before a name is looked up or a connection opened, and a redirect does not start the 60 seconds again), after which it is abandoned as a `Network` failure with the code `network.attempt_abandoned`, whose outcome is unknown, its fact `outcome` holding `unknown`: ARC-053 then decides whether it is retried, and JOB-260 how its outcome is settled. The retry that follows an `Auth` renewal (CON-052) of such a request is an attempt for this purpose: it MUST NOT be started later than 60 seconds after the first attempt, and when it would be, the request fails with the rejected attempt's `Auth` error, which wrote nothing; the rejection's body is read within the same limit, and when it has not ended by then the status alone is the answer. The first attempt of such a request MUST start no later than 30 seconds after the time its activity entry records (JOB-120, SEC-055): a request that is still waiting then, for whatever reason, its place in the connection's gate (ARC-044) and a token (CON-052) among them, is not sent, fails with the category `Network` and the code `network.start_deadline`, carrying the fact `waited_ms`, and is not retried; it wrote nothing, and its entry is completed as failed. A request given up before it left is withdrawn in the same step that finds it unsent, so that no layer can send it afterwards (a late send is refused as `Cancelled` with `network.request_withdrawn`); and a retry that cannot start, of a request one of whose attempts left without a whole answer, fails with that attempt's error and its unknown outcome, never with `network.start_deadline`. Reads are not given these limits, and nothing here changes them: no row gives a read a time limit, and the one way a row ends a read early is cancellation (ARC-037). | M2 | U, P, UI |
| ARC-053 | A request that is not idempotent MUST NOT be retried automatically. Reads are idempotent. A Firestore write is retried only when it carries a `currentDocument` precondition on the document's `updateTime` (KC-476), or creates a document under an ID given in the request, generated by FireCraft or typed by the user and never one the server assigns, with the precondition `exists: false`, and carries no field transform; a `commit` is retried only when every write in it qualifies. Any other write, a write with the precondition `exists: true` and a creation under an ID the server chooses included, is never retried. When an attempt got no answer, or an answer that leaves its outcome unknown (JOB-260), and a retry is then refused because its precondition no longer holds or the document already exists, the outcome is settled by reading as JOB-260 says, never taken from that refusal, whose codes are those of KC-478 and KC-541. A contract test MUST use a stand-in that applies the first attempt of a write carrying `exists: true` and drops its answer, then accepts a write from another client, and show that FireCraft does not retry and the newer value stays. | M2 | U, C |
| ARC-054 | Limits documented by the remote service (sizes, counts, name rules) MUST be validated locally before sending, using the values in the knowledge register. | M2 | U |

## 10. Performance budgets

Budgets are measured on the reference machines (a 2019 four-core laptop with integrated graphics
for desktop; current Chrome on the same machine for the web) before each release, and tracked by
benchmarks between releases as an early warning (QA-067). They are initial targets, to be
confirmed or revised with measurements at the end of M2.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-060 | Cold start to an interactive window MUST take at most 1.5 s on desktop. On the web, start after the files are cached MUST take at most 3 s. | M13 | B |
| ARC-061 | On desktop, scrolling a table of 100,000 loaded rows and 30 columns of short strings and numbers from top to bottom at 40 rows a frame, and back, MUST hold a frame time of at most 16.7 ms at the 95th percentile and 33 ms at the 99th, measured over the whole run on the reference machine that the benchmark's evidence record names (QA-067). Tables, trees and lists lay out and draw only the visible rows, plus at most one screen above and below. | M2 | B |
| ARC-062 | With no input and no activity the app MUST NOT repaint, so that rendering uses no CPU while idle (ARC-043). | M0 | U, UI |
| ARC-063 | With 100,000 documents of 1 KiB of Typed JSON each loaded in one table tab, the desktop app's peak private bytes (Windows) or peak resident set (macOS) MUST stay under 300 MiB, measured by the benchmark after the last page is loaded and the table has been scrolled through once. | M2 | B |
| ARC-064 | Every user action MUST change what is drawn in the first frame after the input (a pressed state, a progress indicator or the result), and work still running 100 ms after the input MUST show progress. The interface test checks the first frame; the 100 ms is checked by the manual script on the reference machine (QA-067). | M2 | UI, M |
| ARC-065 | The WebAssembly module MUST be at most 16 MiB uncompressed and 5 MiB with Brotli compression. The build fails beyond 24 MiB uncompressed. | M0 | U |
| ARC-066 | Imports, exports and transfers MUST use memory that does not grow with the size of the data set: at most 64 MiB above the idle baseline on desktop. | M3 | B, W |
| ARC-067 | The desktop installer MUST be at most 40 MiB. | M13 | U |

## 11. Internationalization

Dates and times are needed from M1, when the connection details show when a credential was added
and last used (SEC-009). The formatting module therefore starts with them in M1 (ARC-072), and the
rest of it follows in M2 (ARC-094).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-070 | Every user-facing string MUST be looked up through the translation layer using its English text as the key. A test MUST fail on a hard-coded string in the `ui` crate. | M0 | U, UI |
| ARC-071 | Messages with variable parts MUST use named placeholders and plural rules, never string concatenation. | M0 | U |
| ARC-072 | Dates and times MUST be formatted through one module that honors the user's settings (time zone, 12- or 24-hour clock), from M1, where SEC-009 shows when a credential was added and last used. Data values are shown exactly; only their presentation is localized. Numbers, sizes and the rest follow in M2 (ARC-094). "Your system's time zone" shows each instant in the offset the system's port reports for that instant, and "As your system shows it" follows the clock the port reports; Windows, macOS and the browsers report both; Linux does not yet. Where the port reports neither, the setting shows UTC, named as such, on a 24-hour clock, and Settings says that the system does not report its time zone. | M1 | U, UI |
| ARC-094 | Numbers, sizes and every other localized value that is not a date or a time MUST be formatted through the module of ARC-072, honoring the user's settings. Data values are shown exactly; only their presentation is localized. Sizes use binary units (KiB, MiB, GiB) with at most one digit after the separator; digit grouping of the numbers FireCraft itself shows (counts, sizes, the meter, durations) is the setting `appearance.digit_grouping` (`locale`, the default, groups digits as the locale of the system or the browser does; `none` groups none). The digits of a data value are not governed by it: they are grouped only when UX-212's `appearance.number_grouping` is on, which it is not by default. | M2 | U, UI |
| ARC-073 | Layout MUST tolerate strings 40% longer than English without clipping. Right-to-left layout is out of scope for 1.0 but MUST NOT be precluded by hard-coded directions in components. | M13 | UI |
| ARC-074 | The translation mechanism (library, catalog format, plural rules) MUST be chosen by a decision record before the first screen is built (ADR-0011). The test of ARC-070 MUST flag every string literal that non-test code in the `ui` crate passes to an interface text API outside the translation call. | M0 | R, U |

## 12. Diagnostics and logging

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-080 | The app MUST keep a local, size-capped, rotating log (default 5 files of 2 MiB) on desktop and an in-memory ring buffer on the web. The CLI keeps its log in memory and writes no log file. While a rotation cannot happen, as when another program holds a file open on Windows, the current file may grow to twice its limit; beyond that, entries are dropped and counted, and the first line after the next rotation says how many. On macOS and Linux the log directory and its files are readable by the user only, a wider mode found there is narrowed, and a current file with a second hard link is refused. A log directory or file that is a symbolic link is refused on every platform. On Windows a hard link is not detected. Logs never leave the device unless the user copies them. | M0 | U |
| ARC-081 | Logging MUST go through one facility that redacts secrets and data values by construction, as required by [SEC-040 to SEC-043](003-security-privacy.md). A log message, the name of a fact, a fact's text value and an error code can be built only from text written in the source code, so no value met at run time can reach a log through them. The one exception is a name that a parameter type declares, which only the parameter reader may make. Control characters, format characters and line separators are escaped when a record is written. `cargo xtask rules` refuses an implementation of the trait behind those source texts outside the model's macros, and hand-written deserialization in the product's crates outside the parameter reader, since either would open a second way in. In the product's crates, what a scan of the source cannot see is refused as well: a `macro_rules!` body whose `impl` keyword, trait or `for` could come from a macro variable; `impl`, `for` or a protected trait's name passed apart from a whole item to a macro; a macro or an attribute named by a macro variable; and an `include!` with `..` or of the build's output directory other than the listed forms. Crates that paste identifiers or hand serde's deserializer to hand-written code are banned in `deny.toml`. Code generated by a build script or a procedural macro is held to this rule by the review of the dependency (SEC-082). | M0 | U, R |
| ARC-082 | **Settings → About → Copy diagnostics** MUST produce a redacted text bundle: version, build hash, platform, renderer, capabilities, recent errors by category. It contains no project IDs, paths, document data or credentials. | M1 | U, UI |
| ARC-083 | The app and CLI MUST report their version, commit hash and build date, through the `app.info` command. The build date is the date of the commit, or the date the build was given in `SOURCE_DATE_EPOCH`, so that building the same commit twice reports the same date. Where the build can read neither, the hash and the date read `unknown`. | M0 | U, E |

## 13. Configuration

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ARC-090 | All user settings MUST live in the local store ([spec 004](004-local-data.md)) and be editable in the interface. No setting may require editing a file. Before the store exists (M0), settings last for the session. | M1 | UI |
| ARC-091 | Features under development MUST be controlled by compile-time feature flags that are off in release builds, never by hidden runtime switches. The test kit's endpoint redirection and egress record (QA-057) are such a feature: release builds MUST NOT include it, and the self-test of packaged artifacts (QA-054) fails if it is present. The CLI, which has no self-test, MUST say so in a fifth line of its `--version` answer when it is present, and the check of a packaged CLI MUST fail on an answer that holds more than the four lines of a release build. | M0 | R, U |
| ARC-092 | Every default that affects safety, cost or privacy MUST be listed in one table in the user guide, with how to change it. | M13 | R |

## 14. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| ARQ-1 | Which pure-Rust RSA signer on desktop (KC-082)? | M1 |
| ARQ-2 | Answered 2026-12-19: the toolkit baseline uses about 30% of each budget in ARC-065 (KC-085). The budgets stand and are measured at every build. | M0 |
| ARQ-3 | Answered 2026-12-19: `egui_tiles` 0.19 is used, with the workarounds that KC-081 lists for accessible names and roles, pane focus and the Compact class. | M0 |
| ARQ-4 | Answered 2026-12-19: a small macro with standard plural rules (ADR-0011). | M0 |
