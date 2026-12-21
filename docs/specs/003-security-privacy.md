# 003 · Security and privacy

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-21 |

## 1. Purpose

FireCraft holds credentials that can read and destroy production data, and it displays personal
data belonging to its users' customers. This document states what is protected, from whom, and the
controls that every other specification must respect. It is public on purpose: people trusting a
tool with production keys should be able to check how it works.

## 2. What is protected

| # | Asset | Why it matters |
| --- | --- | --- |
| A1 | **Credentials**: service account private keys, OAuth client secrets, refresh tokens, access and ID tokens, signed assertions, the authorization code, PKCE verifier and `state` of a sign-in, the device-bound key and, on the web, the keys that script cannot read. Each is listed below with where it is held | Whoever holds them can act on the project with the credential's full permissions |
| A2 | **Remote data in transit and on screen**: documents, user records, files | Often personal or commercially sensitive |
| A3 | **Local data**: activity-log snapshots, saved queries, job checkpoints, settings, logs | May contain copies or traces of A2 |
| A4 | **Integrity of the user's remote data** | A wrong click on production can be unrecoverable |
| A5 | **Integrity of FireCraft itself**: source, dependencies, build, release artifacts, the hosted web build | A tampered build defeats every other control |

What A1 holds, and where:

- **Stored, sealed in the vault** (SEC-001): a service account's private key, a Google sign-in's
  refresh token, and the secret of an OAuth client the user supplied (CON-129). On the web none of
  them is saved before SEC-078 (SEC-076).
- **The device-bound key**, in the operating system's keychain (SEC-002). On the web its place is
  taken by the data keys and the index key, generated as keys that script cannot read and kept as
  key objects in the browser's storage (SEC-003, LOC-067). A service account key on the web is
  imported as such a signing key and held while the page lives (SEC-076).
- **In memory only**, in types that erase themselves (SEC-005): access tokens, until they expire or
  are replaced (CON-050), a pasted one included (CON-027); a service account's signed assertion,
  made for one token request and valid for an hour (KC-001); the ID token of a sign-in's
  answer, while the answer is read (CON-131); and the PKCE verifier, `state` and authorization code
  of a sign-in, made or received for that sign-in alone (SEC-012). `state` and the code challenge
  also leave in the address of Google's page, and the code comes back through the browser
  (section 13); the verifier never leaves.
- **Not a secret**: the emulator admin token, `owner`, a fixed word that the emulators
  accept from any caller (KC-020, KC-020a, KC-315, CON-032).

## 3. Threats

| # | Threat | Main controls |
| --- | --- | --- |
| T1 | Another local user, a stolen disk or a synced backup exposes files FireCraft wrote | Encrypted store and vault (section 5, [spec 004](004-local-data.md)). On the web this holds for what is saved under a passphrase (SEC-078, from M2); without one, saved data is only as protected as the browser profile, and credentials are not saved at all (SEC-076). On desktop the device-bound key is protected by the operating-system account (DPAPI on Windows, the login keychain on macOS), so a stolen disk is protected only as well as the account's password or the disk's full-disk encryption (section 13). A secret in use is not locked in memory, so what the system writes from memory to disk is not protected by FireCraft (section 13) |
| T2 | Secrets or personal data leak through logs, diagnostics, exports, the clipboard, URLs or error messages | Redaction by construction (SEC-040 to SEC-043), no secrets in URLs (SEC-024) |
| T3 | A network attacker intercepts or alters traffic | TLS with the OS trust store, no downgrade, no validation bypass (SEC-021) |
| T4 | Data stored in the database is crafted to attack whoever views it: links, formulas, oversized or malformed values | Inert rendering, no automatic fetches, link confirmation, CSV safety, bounded parsers (SEC-030 to SEC-033, section 8). Inert rendering, no fetches and link confirmation (SEC-030 to SEC-032) arrive from M2 with the data they protect, CSV safety (SEC-062) from M3 |
| T5 | A malicious file is imported: a parser exploit, a decompression bomb, a path traversal | Bounded, fuzzed parsers (SEC-061); archive checks (SEC-063, from M3) |
| T6 | The user damages production by mistake | Safety policy (section 7). In M1 it holds read-only connections, environment tags and the typed confirmations of the CLI and of **Erase all data** (SEC-050, SEC-051, SEC-124); the confirmations of SEC-052 and SEC-053 arrive from M2 and M3 |
| T7 | FireCraft quietly sends data somewhere, or sends one project's data or token to another project's database or bucket | Egress allow list enforced in one place and tested (SEC-020, SEC-090); a resource set per connection (SEC-027, from M2); a redirect never takes a body or an unlisted header to another origin (SEC-023) |
| T8 | A dependency, the CI pipeline or a release artifact is compromised | Supply-chain controls (section 10): among them, the release compares every file with the digests that the jobs which built it recorded, twice, and publishes exactly the files it compared (SEC-084), and the workflows are held to tables of their values, not only of their keys (SEC-083). What a workflow file cannot enforce by itself is stated in sections 4 and 13 |
| T9 | The server hosting the web build is compromised and serves altered code | Nothing inside the page can detect this, because its integrity attributes, security policy and displayed build hash come from the same server. The controls are outside the page: self-hosting from a release archive whose checksums and attestations were checked first, a plain warning, and the desktop app recommended for production credentials (section 9). The host also serves `canonical-origin.txt`, which names the deployment's one origin (REL-034): whoever can change it can send every visitor to an origin of their choosing, as altered code could. The app reads it from its own origin without cookies, cache or redirects, and goes only to an `https` origin, or `http` on a loopback host |
| T10 | The OAuth redirect on the loopback interface is intercepted by another local program | PKCE, state, single use, loopback-only binding (SEC-012, SEC-127). Requests that another program or a web page sends to the listener are counted and change nothing: it can delay a sign-in only by keeping the listener's connections busy, and it cannot obtain a token. A program that can read the sign-in address could sign the user in as another account, which the user sees and confirms before the account is kept (CON-132) |
| T11 | The user thinks they are in the emulator but are in production, or the reverse | Hosts fixed per connection, persistent environment marking (SEC-051, SEC-054); a redirect never crosses between a Google host and this machine (SEC-023) |
| T12 | Someone uses an unlocked, unattended machine | Optional passphrase lock with idle timeout (SEC-004, from M13), which applies on the web as well wherever a passphrase is set. From M2 a web passphrase keeps every saved record unreadable until it is given (SEC-078, SEC-129), but a tab that was unlocked stays unlocked until it closes, until the idle lock of M13 |
| T13 | Other content served from the same web origin, including an older FireCraft release or the helper pages a hosting platform serves on every site (KC-099), uses the app's stored keys and data | A dedicated origin that serves only the current release (REL-030, REL-031); a policy that admits the app's own script files and no others (SEC-070); no saved credentials when the app is not at the root of its origin (SEC-079, from M2). A site's second default host name serves the same files at another origin (KC-097, KC-257): there the app reads and saves no local data and sends the user to the canonical origin, or does not start where the host sends the header policy (REL-034, REL-032) |
| T14 | A script, a link, a shared file, a program using the automation interface or a program running the CLI makes the app do something the user did not intend | All of them reach remote data only through registered commands, so the safety policy of section 7 applies; opening a file or a link never runs anything by itself ([spec 014](014-scripting-automation.md), [spec 006](006-app-shell-design-system.md)). The CLI refuses a secret given as an argument (ARC-095) and asks for `--confirm` where the interface would confirm (SEC-124), which stops a mistake, not a program (section 13). Scripts, the automation interface and FireCraft files arrive from M9, links found in data from M2 (SEC-032) |
| T15 | Data read from a project carries hidden instructions that steer the assistant | The assistant can act only through registered commands, its writes are off by default and each one is confirmed by the user, and no tool it has can send data anywhere ([spec 016](016-assistant.md)). The assistant arrives in M12 |
| T16 | Data leaves through a destination the user configured: an assistant's model provider, a host a script was allowed to reach, a settings sync target | Each destination is added by the user and named in the interface; what is sent is shown before it leaves; credentials are never among it (SEC-065, OD-12). These destinations arrive from M9 (scripts), M11 (settings sync) and M12 (the assistant) |
| T17 | A program planted on the search path, or a file left in a shared folder, poses as a tool FireCraft runs (`gcloud`) | `gcloud` is run only after a user action, by the real path, on a local drive, of a location that the user confirmed and that, on macOS and Linux, no other account owns and not everyone can write to (SEC-117, SEC-118, SEC-126, CON-125); constant arguments; output and errors treated as secrets (SEC-121); time limit and process-tree termination (SEC-119) |
| T18 | A local process, of the user or of another account on the same machine, answers on an emulator's port, or writes a locator file, and poses as an emulator | On macOS and Linux discovery reads only the locator files that belong to the account FireCraft runs as, and none when it cannot learn that account; on Windows it reads every locator file of the directory (section 13). A locator file is used only when the hub at one of its origins answers with the file's process ID (CON-030). Emulator connections are tagged Local and carry only the emulator admin token, never a real credential (CON-032, CON-033); destination classes keep real credentials off loopback and emulator connections off Google (SEC-054, ARC-093); discovery contacts only loopback and, on desktop, emulator hosts the user added, and never adds a host named in an answer (CON-030); answers are bounded (SEC-061) and shown as inert text (SEC-030, from M2) |
| T19 | Someone who can write FireCraft's files replaces, deletes or restores saved records | Authenticated encryption binds each record to its family, key and schema (LOC-011); a record that fails is set aside (LOC-015); rollback of a record to an older version and deletion are not detected (section 13) |
| T20 | The user is given someone else's OAuth client file, or grants more than they meant when signing in with Google | The client's ID is shown before it is saved, with the advice to use a client of one's own (CON-129); the scopes are chosen and named before the browser opens (CON-105); read-only connections are enforced by the engine whatever was granted (SEC-050) |

**Out of scope:** an attacker who already runs code as the user's operating-system account, or who
controls the operating system or browser. Such an attacker can use the keychain as the user and
read process memory. FireCraft still limits what is left lying around for them.

## 4. Trust boundaries

```mermaid
flowchart LR
    subgraph Device["User's device (trusted while the user's session is)"]
        UI[Interface]
        ENG[Engine and safety policy]
        VAULT[Vault]
        STORE[(Encrypted local store)]
        LISTEN[Sign-in listener<br/>on 127.0.0.1]
        UI --> ENG
        ENG --> VAULT
        ENG --> STORE
        ENG --> LISTEN
    end
    KEYS[(Keychain, or on the web<br/>the browser's storage)]
    FILES[/Files the user imports/]
    GOOGLE[(Google APIs<br/>for the user's projects)]
    EMU[(Emulators on loopback<br/>or on hosts the user added)]
    REMOTE[/Data stored in the user's databases/]
    HOST[(Web host that serves<br/>the browser build)]
    BROWSER[The system's opener<br/>and the user's browser]
    GCLOUD[gcloud program]
    OTHER[Other programs and accounts<br/>of the same machine]

    VAULT -- device-bound key --> KEYS
    FILES -- untrusted input --> ENG
    ENG -- TLS, allow-listed hosts only --> GOOGLE
    ENG -- emulator admin token only --> EMU
    GOOGLE -- untrusted content --> REMOTE
    REMOTE -- rendered as inert text --> UI
    HOST -. delivers code: must be trusted .-> Device
    ENG -- sign-in and console addresses --> BROWSER
    BROWSER -- code and state --> LISTEN
    ENG -- constant arguments --> GCLOUD
    GCLOUD -- access token, read as a secret --> ENG
    OTHER -. any request .-> LISTEN
    OTHER -. answers on ports, locator files .-> ENG
```

The diagram shows the main flows. Every boundary that a program of FireCraft crosses at run time,
with what crosses it and the threats that cover it:

| Boundary | What crosses it | Threats |
| --- | --- | --- |
| Google APIs | Requests with a credential, over TLS, to the hosts of the egress allow list only (section 6); data and errors back | T3, T7, T11 |
| Emulators | Desktop and web: requests to loopback. Desktop only: requests to an emulator host the user added, over plain HTTP unless the user chose `https` (CON-035, CON-122). Every request carries only the emulator admin token, and whatever the user writes goes with it (CON-032) | T3, T11, T18 |
| The system's opener and the user's browser | The address of Google's sign-in page, with the client ID, the code challenge, `state` and, when an account signs in again or grants one more scope, its `sub`; the addresses of the console and Google Account pages, with a project ID where they name one (SEC-011). On Windows the system's launcher is given the address; on macOS `/usr/bin/open` and on Linux `/usr/bin/xdg-open` get it as their one argument; on the web `window.open` opens it with no handle back to the app and no `Referer`. The browser keeps the addresses in its history | T10, section 13 |
| The sign-in listener | Desktop only. Google's redirect, with the code and `state`, from the user's browser. Any program of the machine, and any web page the browser shows, can send requests to it while it waits (SEC-127) | T10 |
| `gcloud` | Desktop only. FireCraft starts it with constant arguments and its own environment unchanged (SEC-011, SEC-120), and reads from its output an access token, or the answer of the version check (SEC-118), all of it treated as a secret (SEC-121). `gcloud` makes requests of its own | T17, section 13 |
| The temporary directory | Desktop only. Discovery reads the locator files the Firebase CLI writes there (CON-030); on macOS and Linux FireCraft also makes there, and removes at once, one empty file of its own, to learn which account it runs as. The files where the Firebase CLI keeps its sign-in are never read (CON-124) | T18, section 13 |
| Ports of this machine | Any program, of the user or another account, can answer where discovery or an emulator connection expects an emulator | T18, section 13 |
| The keychain | Desktop only. The device-bound key, read as the user by the app and by the CLI (SEC-002, SEC-122) | T1, T12, section 13 |
| The browser's storage | Web only. The store's records and its keys, the keys as objects that script cannot read, in one IndexedDB database of the origin, and the Web Lock that shows which tab writes (LOC-067, ARC-045). Every page of the same origin reaches them | T1, T13 |
| The CLI | A second program on the same store and the same keychain item. The app and the CLI never open the store at the same time (ARC-045). Any program running as the user can run it | T14, section 13 |
| The web deployment's files | The page, its script and module, and `canonical-origin.txt`, which decides whether the page keeps data and where it sends the user (REL-034) | T9, T13 |
| Files the user imports or exports | A key file, a client file or a settings file read under limits (SEC-061); a settings export written in plain form, holding no credential (SEC-065) | T1, T2, T5, T20 |

Everything crossing into the device is untrusted input: imported files, and also the *content* of
the user's own databases, which other people and programs wrote.

The project's own pipeline is a second boundary. A pull request is untrusted input to continuous
integration: it brings its own copy of the workflows, of the check tools and of their
configuration, so its checks run what its author chose (KC-214). What the pipeline may trust is
fixed outside any pull request, in the repository's settings: who may merge to `main`, who may
create a release tag, and who approves a release (SEC-087, REL-003, REL-041). The build of the
desktop app also trusts the machine it runs on: the environment variables that steer how the TLS
library is built, and the toolchain and tools installed there, which is why release artifacts are
built only by continuous integration on a fresh image (SEC-084).

At run time the app trusts two things outside itself for every connection to an allow-listed
host: the certificate decisions of the operating system (SEC-021), and the answers of the name
service for the names on the list. A wrong answer for an allow-listed name leads to a host that
cannot present that name's certificate, so the connection fails rather than reaching it.

## 5. Credentials and the vault

The design is described in [ADR-0005](../decisions/0005-credential-and-data-protection.md). On
desktop, one random 256-bit **device-bound key** per installation, held in the OS keychain,
encrypts everything FireCraft saves. On the web, where there is no keychain, FireCraft uses keys
that script can use but cannot read, keeps credentials for the session by default, and saves them
only under a passphrase.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-001 | Secrets (service account private keys, refresh tokens, client secrets, model API keys, the masking key and the automation token) MUST be persisted only encrypted: under the device-bound key on desktop, and on the web only under a key derived from the user's passphrase (SEC-078). In the code a stored secret serializes only into the plaintext the store seals; serializing it anywhere else fails. They MUST NOT appear in plain form on disk, in settings exports, logs, diagnostics, error messages, URLs, window titles or the clipboard. The interface offers no way to view or copy a stored secret, with one exception: the automation token, which the user must hand to a client, is shown once, when it is generated or regenerated (SCR-124), and copied only by an explicit action that offers to clear the clipboard afterwards (SEC-033). | M1 | U, E, R, C |
| SEC-002 | On desktop the device-bound key MUST be generated from the OS random source, only when neither the keychain item nor a store exists (LOC-062), and stored only in the OS keychain (Windows Credential Manager, macOS Keychain), in one item under the service `io.github.georgemilroy.firecraft` and the account `device-key/v1` (ADR-0014). The only other account a release build names under that service is `self-test/v1`, which the packaged self-test writes, reads back and removes on a runner of continuous integration (QA-054, LOC-017). The service name is a constant of the build, never taken from an environment variable or a command-line flag. Test builds MUST use a service name of their own (LOC-017), so that no test reads, changes or deletes the item of an installed FireCraft. | M1 | U, M |
| SEC-003 | On the web, application code MUST NOT hold the bytes of any key it stores or reuses. Data keys are generated inside WebCrypto as keys that script cannot read, and a service account private key is imported as such a signing key, after which the app discards every copy of the key material it held. This rests on KC-084 and KC-091, which MUST be proven by a web test before the web vault is built. | M1 | W, R |
| SEC-004 | On desktop the user MUST be able to set a passphrase that additionally wraps the device-bound key using Argon2id (at least 64 MiB memory, 3 passes). With a passphrase set, the app asks for it at start and locks after a configurable idle time (default 15 minutes). The idle lock applies on the web as well wherever a passphrase is set (SEC-078). | M13 | U, UI |
| SEC-005 | Secrets in memory MUST be held in types that erase themselves when dropped and that cannot be formatted, logged or serialized. Access tokens are cached in memory only and never persisted. On the web a token placed in a request header is copied into the browser's own memory as a string, which script cannot overwrite (KC-345), so the app cannot erase that copy; it drops its own copy as on desktop. On desktop the HTTP library copies a secret header value and a secret body into buffers of its own, and receives an answer in read buffers of its own, which it frees without erasing them (KC-396). FireCraft gives the library each secret once, from memory that erases itself, reads a secret answer into one buffer allocated once at its limit, and erases each copy of its own when it is no longer needed. | M1 | U, P, C |
| SEC-006 | After importing a service account key file, FireCraft MUST NOT keep a reference to the file or read it again, and MUST tell the user the file is no longer needed. It MUST NOT delete or modify the user's file. | M1 | U, UI, E |
| SEC-007 | Removing the last connection that uses a credential MUST delete that credential at once (CON-054). **Erase all data** MUST delete the device-bound key on desktop, which makes any remaining ciphertext unreadable, and the whole database with its keys on the web. A Google sign-in is the exception to the first sentence: it stays until the user signs the account out, and Home shows it meanwhile (CON-132). | M1 | E, U, C |
| SEC-008 | Tokens SHOULD be requested with the narrowest scopes that cover the services a connection uses. A read-only connection MUST request read-only scopes wherever the API offers them; the scope requested for each service, and whether a read-only one exists, is listed in [spec 005](005-connections.md#4-service-account-key) (CON-013). With a `gcloud` sign-in or a pasted token, the scopes are those the user's credential already has (KC-285, KC-095): read-only is then enforced by the engine alone, and the connection says so. With Google sign-in the scopes are those the user granted to the account (CON-105), shared by every connection of that account, so read-only is enforced by the engine alone there too, and the connection says so. | M1 | U, C |
| SEC-009 | For each connection the interface MUST show the credential type, the principal (service account or user email), when it was added and last used, and how to revoke it at Google. The dates and times are formatted by ARC-072. The date a connection was added is saved with it; a connection saved before that date was kept says that its date is not known. The time of last use is saved with the connection when it is added or tested, and at most once an hour while it is used, on a task of its own so that no request waits for the store; a write that fails is logged and fails no request. A replaced key starts without one. | M1 | U, UI, E |
| SEC-010 | FireCraft MUST NOT copy credentials belonging to the `gcloud` CLI into its own storage. It obtains tokens from `gcloud` when needed and holds them in memory only. | M1 | U, R, C |
| SEC-011 | FireCraft MUST NOT run any external program, with two exceptions. The first is `gcloud`, from a location the user has confirmed (SEC-126) and FireCraft has checked (SEC-117, SEC-118, CON-125), with a fixed set of constant arguments that contain no text supplied by the user or by remote data, its output treated as a secret. It is run without a shell where its entry point is an executable; on Windows, where the entry point is a batch file (KC-088), it is run through the command interpreter, which the constant arguments and SEC-117 make safe. The second is the operating system's opener, for a link or file the user explicitly asks to open (SEC-032, ST-057), and, without a confirmation, for pages whose scheme, host and path are constants of the application and whose query parameters FireCraft built from constants, from values it made itself, and from values it validated: the client ID (CON-129), an account's `sub` (CON-131) and a project ID, which is refused here when it is empty, longer than 128 bytes or holds anything but printable ASCII without a space; each is percent-encoded. These pages are Google's sign-in page (CON-080), and the console and Google Account pages that CON-100, CON-134 and CON-106 offer, and the console page that enables an API, in the one form CON-103 keeps. The opener MUST be the system's own interface or program for opening an address, given the URL as one argument, and never a command interpreter or a command line built as text. A test MUST show that the sign-in address has the scheme `https`, the host `accounts.google.com` and the path of KC-004, that every parameter value comes back unchanged when the address is decoded, and that the address is never logged. The Firebase CLI is not run: no command of it prints a short-lived access token (KC-170), and its JSON output would hand FireCraft the tokens it stores (KC-291, CON-124). | M1 | U, R, C, W |
| SEC-012 | A Google sign-in request MUST use PKCE with the `S256` method and a verifier of at least 43 characters from the system's random source (KC-364), and a random `state` of at least 128 bits; both are made anew for every sign-in. The redirect address named to Google is `http://127.0.0.1:<port>` with no path (KC-361; whether Google accepts a path is not known, KC-362). The code and the verifier are held in memory that erases itself (SEC-005). Neither they, nor `state`, nor the address FireCraft opens is ever logged. | M1 | U, C, E |
| SEC-013 | FireCraft MUST warn, when a service account key is added, that such keys are long-lived and powerful, and recommend a least-privilege role and, where available, the `gcloud` method, Google sign-in (CON-080) or a temporary access token (CON-026) instead. | M1 | UI |
| SEC-114 | On Linux the device-bound key MUST be held in the Secret Service of the user's session (KC-178). Where none is available, FireCraft MUST say so and keep credentials for the session only, until the desktop passphrase of SEC-004 exists (M13); from then on it MUST also offer to save them under that passphrase. | M11 | U, M |
| SEC-117 | On Windows, a location of `gcloud` whose path contains `%`, `^`, `&`, `\|`, `<`, `>`, `"`, `!` or a control character MUST be refused, with the reason, because the entry point is a batch file run through the command interpreter (KC-088). | M1 | U, P |
| SEC-118 | A location MUST be checked to be the Google Cloud CLI by running it with the constant arguments `version --format=json` and requiring a JSON object that names the Google Cloud SDK in the member named in KC-350. Anything else is refused, and the location is not used. The check runs only after the user has confirmed the location (SEC-126). It guards against choosing the wrong program by mistake; it runs the program and so does not establish that the program is genuine. | M1 | U, C |
| SEC-119 | `gcloud` MUST be run with a time limit of 30 seconds. When the limit is reached, or when the command that needed it is cancelled (ARC-037), the whole process tree MUST be ended: on Windows through a job object to which the process is assigned before it can start a child, by creating it suspended or giving it the job at creation (KC-224); on macOS and Linux by starting it in a new process group and ending that group. A run is complete when the program itself has exited. On Windows the job also ends the tree when FireCraft exits while `gcloud` runs; on macOS and Linux a tree that is running when FireCraft is killed is not ended, and a process that leaves the group by starting a session of its own is not reached (section 13). A contract test with the stand-in `gcloud` (QA-057), which starts a process of its own that holds its output streams, shows for the time limit, for the output limit and for a cancelled run that this process is gone. | M1 | U, C |
| SEC-120 | `gcloud` MUST inherit FireCraft's environment unchanged: FireCraft adds, changes and removes no variable. Nothing from a connection, a setting or remote data is added to it. On Windows the command interpreter that runs `gcloud.cmd` may define variables of its own, such as `PROMPT`. `gcloud` makes requests of its own under its own settings, proxy variables included; SEC-028 governs FireCraft's own requests only. The stand-in `gcloud` (QA-057) records the names of the variables it received, never their values, in the test's own folder; a contract test requires exactly the names of its own environment, plus, on Windows, those the command interpreter sets for itself. | M1 | C, R |
| SEC-121 | What `gcloud` writes to standard error MUST be treated as a secret like its output. A failure is classified by exit status and by the patterns recorded in KC-282, and is never shown or logged verbatim (CON-022). | M1 | U, P, C |
| SEC-122 | When the CLI's keychain read has not returned within 30 seconds, the CLI MUST end with exit code 1 and the stable error `keychain_unavailable`, naming the cause (KC-093). When the read fails at once, the CLI ends in the same way, naming the cause as LOC-016 does. | M1 | U, M |
| SEC-126 | `gcloud` MUST be started by the real path of its confirmed location, the one examined in the same step, so that what was judged is what runs; on Windows through the standard library's handling of batch files (KC-354) and never through a command line FireCraft builds itself, with standard input connected to the null device, no console window, and as working directory the folder that holds that file. A location MUST be refused, with the reason, when it is not an absolute path on a local drive (no `\\server\share`, `\\?\` or `\\.\` form, and on macOS and Linux no path that begins with `//`), or when its file name is not `gcloud.cmd` on Windows, in any letter case, or exactly `gcloud` elsewhere, or when it contains a control character, a Unicode format character (category Cf, which includes the controls that change the direction of text) or a line or paragraph separator, any of which could make the path shown for confirmation read as another. On every system the location MUST first be resolved to its real path, with links followed, which MUST pass the same rules as the location; the confirmation and every message name the location, and the confirmation shows the real path too when it differs. On Windows the real path is the final path the system gives for the file, and a location whose final path is not on a drive letter (a share, a volume without a letter, a device) MUST be refused as not on a local drive. On macOS and Linux the location MUST be refused when the file, or any folder above its real path, is owned by an account other than the user or root, or can be written by everyone; when a group can write to the file or to the folder that holds it, the confirmation says so. On Windows FireCraft does not examine who may write to the folder, and it takes a drive letter by what the system resolves it to (KC-398): deliberate limits of M1, not impossibilities, and the remaining risk is stated in section 13. Running `gcloud` for the first time from a location, found or chosen, MUST need the user's action on a confirmation that shows the location's full path. A confirmed location is started only while its real path and the file's owner, mode (on Windows its attributes), size and modification time are as they were when it was confirmed, and while it still passes the ownership rule; otherwise it MUST be confirmed again. In the CLI that confirmation is `--confirm <the location's full path>` (SEC-124); the CLI never confirms a location by itself. | M1 | U, UI, P, C |
| SEC-127 | The listener for the OAuth redirect MUST bind only to `127.0.0.1`, on a port the system assigns, with no option that lets another socket share the address, and on Windows for exclusive use where the adapter can ask for it; a test of the adapter MUST show that a second bind of the same port fails and that nothing answers on `[::1]` at that port. It serves each connection separately, at most 16 at the same time (one accepted beyond that is closed at once), and reads from each at most 8 KiB of request line and headers, within 10 seconds of the connection opening; a connection that exceeds either is closed, and one that sends nothing does not end the wait. A request whose method is not `GET`, whose path is not `/`, or whose `Host` is not `127.0.0.1:<port>`, and a request to `/` whose query names none of `state`, `code` and `error`, is answered 404 and ignored. FireCraft reads the three from the query (KC-363). A request to `/` ends the wait only when its query names `state` exactly once with the value of this sign-in, compared without stopping at the first difference. Every other request to `/` whose query names `state`, `code` or `error` is answered with the failure page, exchanges nothing and does not end the wait: FireCraft counts them, without a limit that would end the sign-in, and when the sign-in ends it says how many arrived and that another program or a web page may have sent them. A matching request MUST name exactly one of `code` and `error`, and that one once; otherwise the sign-in ends as an answer that could not be used, and nothing is exchanged. The query's `scope` is not used: the scopes granted are read from the token answer (CON-105). The listener closes when the wait ends, after five minutes in any case, because some refusals never come back to it (KC-367), and when the user cancels. Its answer is one of two fixed pages, for success and for failure, that tell the user to return to FireCraft: no script and nothing taken from the request, sent with `Content-Type: text/html; charset=utf-8`, `Content-Security-Policy: default-src 'none'`, `Cache-Control: no-store` and `Referrer-Policy: no-referrer`. | M1 | U, P, C, E |

## 6. Network, content and logs

### Network

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-020 | FireCraft MUST contact only the hosts in the egress allow list below, on their default ports, and MUST refuse a URL that carries a user name or a password. The `HttpClient` adapter MUST refuse any other host before a name is looked up or a connection is opened, and a test MUST prove it. The name `localhost` is never looked up: it means the loopback addresses. | M0 | U |
| SEC-021 | All traffic to non-loopback hosts MUST use HTTPS with TLS 1.2 or later, validated against the operating system's trust store; the only exception is an emulator host that the user added, under SEC-022. There MUST be no setting, flag or environment variable that disables certificate validation. While it validates, the operating system may itself ask a certificate authority whether a certificate was revoked; that traffic is the system's own and carries nothing from FireCraft (KC-210). On Linux the trust store is found as the system's TLS libraries find it, which includes the `SSL_CERT_FILE` and `SSL_CERT_DIR` variables. | M0 | U, R |
| SEC-022 | Plain HTTP MUST be used only for loopback addresses and, on desktop, for emulator hosts the user has added explicitly, each of which shows a persistent "not encrypted" marker. | M1 | U, UI |
| SEC-023 | Redirects MUST NOT be followed to a host outside the allow list, from HTTPS to HTTP, or into another destination class (Google hosts; this machine and the emulators the user added; the release API). A redirect to another origin (scheme, host or port) MUST be followed only for a GET or HEAD without a body, and MUST carry only `accept`, `accept-language`, `range`, `if-none-match`, `if-modified-since` and the client's own `user-agent`, so that neither a body nor a header nobody listed can take a credential with it. A redirect to the same origin keeps method, body and headers as its status requires (a 303 makes any method but HEAD a GET, and a 301 or 302 makes a POST a GET; a request made a GET carries no body and no `content-*` header). A chain is limited to five hops and each hop is decided again. In every other case the redirect response is returned to the caller unfollowed. In the browser a page cannot read where a redirect leads, so the web build follows none. | M0 | U, P, C |
| SEC-024 | Access tokens MUST be sent only in the `Authorization` header, never in a URL. The `HttpClient` port MUST refuse to build a request, and to follow a redirect, whose URL names one of the query parameters `access_token`, `id_token`, `token`, `refresh_token`, `client_secret`, `code_verifier`, `key` or `auth`, compared without regard to case after percent-decoding: no request of FireCraft uses one of them, and a key or token that a Google API accepts in the query is sent in a header instead (RT-121). | M1 | U, C |
| SEC-025 | Checking for a new release MUST be off until the user turns it on. When on, it is one request to the release API carrying no identifier. The user can also run the check once on request (REL-050). FireCraft never installs an update by itself; it shows the release page. | M13 | U, UI |
| SEC-026 | Requests MUST identify the client only as `FireCraft/<version>`. No device, installation or user identifier is ever generated or sent. A caller of the `HttpClient` port MUST NOT be able to set `Host`, `User-Agent`, `Referer`, `Origin`, `Cookie`, `Proxy-Authorization`, `Forwarded`, `Via`, any `X-Forwarded-` header, or a framing or connection header, nor to repeat a header: such a request is refused before an adapter sees it. In the browser the `User-Agent` and `Origin` headers are the browser's own and a page cannot change them; FireCraft adds no identifying header there. | M0 | U |
| SEC-027 | Each connection MUST have a **resource set**: the Realtime Database instance hosts and the bucket names that discovery returned for its project, or that the user added and confirmed (CON-042). The `HttpClient` MUST refuse a request made with a connection's credential to an instance or bucket outside that set, so that one project's token and data cannot reach another project's database or bucket by mistake or by a crafted name. The `HttpClient` MUST also refuse a Firestore request made with a connection's credential whose path names a project other than the connection's, by ID or, once the connection knows it (CON-040), by number. The resource set is kept in the connection record (LOC-070) and written to the settings file with the connection (LOC-071). In M2 no request reaches an instance or a bucket, so the rule for them is proven at the port; their requests arrive in M5 and M6. | M2 | U |
| SEC-028 | Until the user turns a proxy on (SEC-123), FireCraft MUST route no traffic through a proxy, and a proxy named by an environment variable or by the operating system's settings MUST NOT take effect. When a connection to an allow-listed host fails before TLS, the details MUST name, among possible causes, a network that requires a proxy, which is not supported until release 0.2. A test MUST show that, with `HTTPS_PROXY` and `ALL_PROXY` naming a loopback recorder, no request of FireCraft reaches it. | M1 | U, E, C |
| SEC-123 | On desktop the user MUST be able to turn on, in **Settings → Behavior**, the operating system's proxy or one the user enters: the setting `network.proxy` is `off` (the default), `system` or `manual`, and a manual proxy is given by `network.proxy_host` and `network.proxy_port`. The kinds of proxy and of proxy authentication supported are those SPQ-1 settles. Automatic configuration scripts (PAC, WPAD) are not supported, and the app says so. With `system`, FireCraft uses the proxy that the operating system's settings name for HTTPS, with the hosts those settings exempt; when the settings cannot be read, or name only an automatic configuration script, requests fail with `network.proxy_unreadable` and are never sent without the proxy. Loopback addresses and emulator hosts the user added never go through a proxy. A proxy's user name and password are one credential record (LOC-070), never exported and never logged; `network.proxy`, the host and the port are exported with the other settings. A proxy that cannot be reached fails the request with the category `Network` and `network.proxy_unreachable`, and a proxy that refuses the credentials given fails it with `network.proxy_auth_refused`. Through a proxy, connections to allow-listed hosts stay encrypted end to end and certificates are still validated (SEC-021), so the proxy learns host names only, and the proxy in use is shown with the connection. The web app has no proxy settings: the browser's own apply, and Settings says so. The test kit provides a loopback CONNECT proxy for the end-to-end test. | M2 | U, E |

The proxy feature of SEC-123 arrives in M2, not M1, because M1 has no setting screen for it and
nothing in M1 depends on it. M1 holds only the prohibition of SEC-028.

**Egress allow list**

| Host | Used for |
| --- | --- |
| `oauth2.googleapis.com` | Exchanging and refreshing tokens; revoking a Google sign-in (CON-106); learning the expiry and account of a token that `gcloud` printed (CON-021) |
| `firebase.googleapis.com` | Listing the user's Firebase projects |
| `firestore.googleapis.com` | Cloud Firestore |
| `identitytoolkit.googleapis.com` | Firebase Authentication |
| `firebasedatabase.googleapis.com` | Listing Realtime Database instances |
| `*.firebaseio.com`, `*.firebasedatabase.app` | Realtime Database instances in a connection's resource set (SEC-027). The `*` stands for one or more name labels: regional instances have two |
| `storage.googleapis.com` | Cloud Storage objects in buckets of a connection's resource set (SEC-027) |
| `firebasestorage.googleapis.com` | Listing buckets linked to Firebase |
| Loopback (`127.0.0.1`, `::1`, `localhost`) | Local emulators. The listener for the OAuth redirect (SEC-127) accepts on `127.0.0.1` and never makes a request |
| Emulator hosts added by the user | Emulators on another machine (desktop only, CON-035) |
| `api.github.com` | Release check, only if the user enabled it (desktop) |
| A proxy the user turned on (desktop, from M2, SEC-123) | Carrying connections to the hosts above, still encrypted end to end |

`accounts.google.com`, `myaccount.google.com`, `console.cloud.google.com` and
`console.developers.google.com` are opened in the user's own browser (SEC-011) and never requested
by FireCraft, so they are not on this list.

Adding a host to this list is a specification change that requires a deep security review.

**Hosts planned for later stages.** The capabilities below need hosts that are not on the list. A
row here is a plan, not a permission: a host joins the list above only through the deep security
review held when its stage is refined (REL-006), and until then the `HttpClient` refuses it. If a
review turns a host down, the capability that needs it goes to the owner under PRD-023. For hosts
that the user adds while the app runs (emulator hosts, the origins a script may reach, model
endpoints) the review approves the kind of host and the controls that bound it, not each host.

| Host | Used for | Stage |
| --- | --- | --- |
| `firebaserules.googleapis.com` | Reading Firestore Security Rules and rulesets (FS-270 to FS-273, KC-127) | M7 |
| `serviceusage.googleapis.com` | Turning on the Firestore API for a project when the user asks (FS-268, KC-125) | M7 |
| The source of Firestore query insights, once KC-119 names it | Exporting query insights (FS-247) | M7 |
| The MongoDB-compatible endpoint of a connection's own Enterprise database (KC-126) | Reading such a database over the MongoDB protocol, desktop only (FS-269) | M8 |
| HTTPS origins the user approved for one library script | HTTP requests from that script, never carrying a FireCraft credential (SCR-092, OD-12) | M9 |
| `iamcredentials.googleapis.com` | Signing custom tokens and signed URLs as a service account the user names (AU-218, ST-215, KC-154, KC-161) | M10 |
| Model endpoints the user added | The assistant's requests only (AST-100, OD-12) | M12 |
| `github.com`, for the release files of FireCraft's own repository only, and the content host those downloads redirect to (KC-180) | Downloading an update the user asked for, verified before it is shown (REL-052). The redirect is followed only from that path to that host (SEC-023) | M13 |

### Content from remote data

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-030 | Data read from a project MUST be displayed as inert text or as a decoded image. FireCraft MUST NOT interpret it as markup, script or a command. | M2 | U, UI |
| SEC-128 | Names, addresses and codes that FireCraft shows and that come from outside it MUST be shown as plain text, with every control character, every Unicode format character (category Cf, which includes the bidirectional controls) and every line or paragraph separator replaced by a visible mark, and cut at 200 characters with an ellipsis; the whole cleaned value stays available in the details. In M1 this covers a project's display name and ID as Google lists them, an account's e-mail address, an error code from an answer or from the redirect, and a file's name as the system or the browser gives it (an imported settings file, a key file, a dropped file), which is cut at 80 characters. A connection named after such a value keeps the cleaned form. This row does not apply to data read from a project, which SEC-030 governs and which is never cut or altered. | M1 | U, P, UI, C |
| SEC-031 | FireCraft MUST NOT fetch any URL found in data. This rules out image previews from URL fields, user avatars, link previews, map tiles and web fonts. A URL found in data can only be opened in the system browser, under SEC-032. Reading an object of the connection's own resource set (SEC-027) that a `gs://` URI or a Firebase Storage download URL in the data names is not fetching that URL: FireCraft reads the object through the Storage API with the connection's credential, only when the user asks (FS-299). | M2 | U, R |
| SEC-032 | A string value that parses whole as an absolute `http` or `https` URL is a link; any other scheme is shown as text and cannot be opened. Opening a link found in data MUST require a confirmation that shows the full URL, with every control character, Unicode format character (category Cf) and line or paragraph separator replaced by a visible mark as SEC-128 does, wrapped and never cut, and MUST open it in the system browser through the `Opener` port (SEC-011); on the web it opens in a new tab with no handle back to the app and no `Referer`. | M2 | U, UI |
| SEC-033 | FireCraft MUST read the clipboard only when the user pastes, and write to it only when the user copies, or accepts FireCraft's offer to clear a secret they pasted (CON-010, CON-129) or a credential they copied (AU-221). In the desktop app on Windows and macOS the toolkit reads the system clipboard only for the paste shortcut and writes it only for a copy, a cut or one of FireCraft's own copy actions, never from a masked field (KC-412). Clearing replaces what the clipboard holds with empty text; it is not known to remove an entry that a clipboard history, a cloud clipboard or a clipboard manager already recorded, so FireCraft says after clearing that a history may still hold the secret. On Linux the desktop app does not use the system clipboard before M11 (PRD-060), because the toolkit there reads the primary selection on every middle click and writes it whenever text is selected (KC-412): until then, text is copied and pasted within FireCraft only. | M0 | R, UI, M |

### Logs and diagnostics

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-040 | Logs and diagnostics MUST NOT contain credentials, tokens, signed assertions, `Authorization` headers, or the content of documents, user records or files. | M0 | U |
| SEC-041 | Identifiers (project IDs, resource paths, email addresses, user IDs) MUST NOT be logged, at any level: a log record holds static text and no run-time value. A verbose level, which keeps more records, can be enabled only for the current session, shows a visible indicator while it is on and is off again at the next start. The diagnostics bundle never includes identifiers. | M1 | U, UI |
| SEC-042 | HTTP logging MUST record only the method, the host in its log form, a path *template*, status, duration and sizes. The log form of a host is: a host named exactly on the allow list as it is; a host admitted by a wildcard entry as that entry's pattern, such as `*.firebaseio.com`, because its first label names a project or a database (SEC-041); a loopback address as `loopback`; any other host as `other`. | M1 | U |
| SEC-043 | On an unrecoverable error the app MUST write a local note containing only version, platform and a stack location: the source file, the line and the column. The file is named by its path inside the repository, by the crate's name and version and the path inside it for a dependency, or by its path inside the standard library; of any other path only the file name is kept, so that no folder of the machine that built the app appears. Where a path holds more than one registry place, the last one names the crate. The note MUST NOT contain the error's message, which may hold data. Nothing is uploaded. The CLI also prints the note as the error `app.crashed`. | M0 | U, E |

## 7. Protecting the user's data from mistakes

These rules are the **safety policy**. The engine applies them to every command whose effect is
`write` or `destructive`, whichever interface invoked it ([ARC-033](002-architecture.md)).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-050 | A connection can be marked **read-only**. The engine MUST then reject every `write` and `destructive` command before any request is sent. The rule is applied with the marks of the saved connections: a command that arrives before the engine has read them, as each command of the CLI does, is judged once they are read and before it runs, so that a write through a read-only connection is refused as read-only, one through a writable connection is not refused by this rule, and one that names no saved connection is refused as unknown. The interface shows a lock and disables, rather than hides, the affected actions, with the reason on hover or focus. | M1 | U, E, UI |
| SEC-051 | Every connection MUST carry an **environment tag**: Production, Staging, Development or Local. A real project that reaches the app without a tag, for example through a settings import, is treated as Production. An emulator is always Local. The tag is shown persistently wherever that connection's data is visible, by text and icon as well as color. | M1 | UI |
| SEC-052 | On a Production connection: a `destructive` invocation on a single item MUST require an explicit confirmation that names the item; a `destructive` invocation on more than one item, or on anything with nested data, MUST require the user to type the project ID; and a `write` invocation touching more than a configurable number of items (default 25) MUST require an explicit confirmation that states the count. A count that is not known is treated as above every threshold. These confirmations cannot be switched off, skipped or remembered. On other connections every `destructive` invocation requires an explicit confirmation, except where the user turned on the skip of SEC-113 on a Local or Development connection. A step that already shows the item and exactly what will be removed, such as the difference shown before an edit is saved, counts as the single-item confirmation. An invocation touches nested data only when it deletes a document's subcollections as well: deleting one document and leaving its subcollections in place is one item, confirmed by the single-item confirmation, which says that the subcollections stay and are then reachable only by their path (FS-091). The count threshold is `safety.production_confirm_items` (default 25, from 1 to 1,000). The policy judges the invocation's computed effect (ARC-032), and an undo is judged like any other invocation, by the effect and the count of what it sends. In the CLI each confirmation is given as SEC-059 says. | M2 | U, E, UI |
| SEC-053 | Before any command writes or deletes more than a configurable number of items (default 1,000, lower on Production per SEC-052), FireCraft MUST show how many items are affected and a sample of the change. | M3 | UI, E |
| SEC-054 | A connection's hosts are fixed when it is created. A destination class is real project (Google hosts), emulator (this machine and the emulator hosts the user added) or application (the release API, used only by the release check of SEC-025). Every request MUST carry a destination class: a request made for a connection carries that connection's class; a request made while a connection is being added carries the class of the connection being created; a discovery probe carries emulator; the token-information call of CON-021 and the requests of Google sign-in (the exchange, the listing of an account's projects, renewals and the revocation: CON-080, CON-024, CON-106) carry real project. The `HttpClient` adapter MUST refuse a request whose host is of another class than the one it carries. The test kit's redirection to stand-ins happens after this check. | M1 | U, C |
| SEC-055 | Every invocation whose computed effect is `write` or `destructive` MUST be recorded in the local activity log, with the content JOB-120 lists, in this order: first, where undo needs it, the items it will change are read (a `read`, counted by the meter, PRD-016); then the entry is written with what the invocation intends; then the change is sent; then the entry is completed with the outcome. When the entry cannot be written (the store refuses the write, is full, or is held by another instance, ARC-045), the change MUST NOT be sent, and the invocation fails with `activity.log_unavailable`. An invocation refused before its entry is written, by the safety policy or by a check of its parameters, is not recorded; one that fails after is recorded with its outcome. | M2 | U, E |
| SEC-056 | Undo MUST NOT overwrite a change made after the logged write, unless the user decides so for that item after seeing both versions. Where the service offers a server-side precondition, undo MUST use it. Where it offers none, undo MUST re-read the item immediately before writing and compare it with the logged state, and the interface MUST say that this check leaves a short window in which a concurrent change could be lost. | M2 | C, E |
| SEC-057 | Editing a single item MUST by default be conditional on the item not having changed since it was read, by the same means as SEC-056. If it has changed, the user sees both versions and chooses. | M2 | C, UI |
| SEC-058 | Recursive deletion, overwrite on import and deletion of enabled user accounts MUST be chosen explicitly for each operation. None may be a default. | M3 | U, UI |
| SEC-059 | The CLI MUST enforce the same policy. Every confirmation that the interface would ask for an invocation (SEC-052, PRD-015, JOB-130) is given as `--confirm <text>`, in the form SEC-124 fixed: the project ID for a typed confirmation; the item as the confirmation names it (for a document, its path relative to its database, such as `users/abc`) for a single-item confirmation; and the number of items, in decimal digits without separators, for a count confirmation. The text is compared exactly. When an invocation needs more than one of these, the CLI asks for the strongest (typed, then count, then single item), which covers the others. Without it, or with another text, the command fails before the request it guards is sent, with exit code 1 (ARC-035) and `command.confirmation_required`, whose fact `confirm` is the text expected. The CLI has no skip (SEC-113). The automation interface takes no confirmation from its client (SCR-123, from M9). | M2 | E |
| SEC-060 | Emulator-only operations that wipe data (KC-021) MUST NOT be reachable as user commands. | M1 | U |
| SEC-110 | The user MUST be able to mark one resource of a connection read-only: a Firestore database, a Realtime Database instance or a bucket. The engine MUST then reject `write` and `destructive` commands on that resource as SEC-050 does for a connection, and the lock is shown wherever the resource appears. The marks are kept in the connection record (LOC-070) and written to the settings file with it (LOC-071). A mark is set and removed with `connections.read_only_marks.set`; removing one needs a confirmation, which in the CLI is `--confirm <the resource's name>`: the database ID, the instance's host or the bucket's name. | M2 | U, E, UI |
| SEC-111 | The user MUST be able to mark path prefixes of a resource read-only: a Firestore collection or document path, a Realtime Database path or a Storage prefix. The engine MUST reject any `write` or `destructive` invocation that would touch an item at or below such a prefix, including a recursive operation started above it. | M6 | U, E |
| SEC-112 | A typed confirmation (SEC-052) MUST put focus in its input, show as the user types whether each character matches by a mark that does not rely on colour alone, enable its confirm button only on an exact match, and accept the confirm shortcut once enabled. | M2 | UI |
| SEC-113 | The user MAY turn on, for a connection tagged Local or Development, the connection's setting `skipSingleConfirmation`, which lets the held modifier that SPQ-2 settles skip the single-item confirmation of an action. It MUST be off by default, MUST NOT be offered for Staging or Production connections, has no effect while the connection carries either tag, and skips no other confirmation: not a typed one, not a count, and not that of JOB-130. The change is still logged (SEC-055). The setting is kept and exported with the connection (LOC-070, LOC-071), and an import that turns it on shows it for confirmation (SEC-065). The CLI has no skip (SEC-059). | M2 | U, UI |
| SEC-116 | A command that hands the user a credential for someone else to use (a download token, a custom token, an ID token, an action link or a signed URL, each from the stage of its feature) MUST declare at least the strongest effect that the credential allows its holder: `write` when the holder can act as a user, `read` when the holder can only read. It MUST be refused on a read-only connection when its effect is `write`, MUST require on a Production connection a confirmation that states what the holder will be able to do and until when, MUST NOT store or log the credential or any part of it, and MUST be `interactive_only` (ARC-039), so that no script, automation client or assistant can obtain one (ST-025, AU-221 to AU-223, ST-216). | M5 | U, E |
| SEC-124 | Until SEC-059 is delivered, the CLI MUST refuse a command that needs a confirmation (`data.clear`, `data.erase_all`, `connections.remove`, `connections.remove_credential`, and any command that would run `gcloud` for the first time from a location, SEC-126) unless it is given `--confirm <text>`, where the text is the name of the connection the command acts on, the name of the record family for `data.clear`, the word `erase` for `data.erase_all`, or the location's full path for a command that would run `gcloud`: the whole path as the decision shows it, cleaned (SEC-128) and compared exactly, so that a path which cleaning would change is refused before it is shown and can never be confirmed by a look-alike (SEC-126). Signing out a Google account that no connection names is confirmed with the account's address as FireCraft shows it, cleaned (SEC-128) and compared exactly, or with the credential's ID when Google gave no address, and removing an OAuth client with the client's name; the refusal says which text is expected. Adding with `gcloud` is one run in the CLI: `--confirm` carries the program's full path and the parameters carry the account the user expects, and when `gcloud` shows another account nothing is saved. In the interface, **Erase all data** requires typing `erase`. | M1 | U, UI, C, E |

## 8. Input handling

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-061 | Every parser of external input (JSON, JSONL, CSV, typed JSON, service account files, settings and backup files, API responses) MUST bound its memory, nesting depth and item sizes, and MUST fail with a located error rather than crash. Each has a fuzz target. The limits that apply in M1: a service account key file larger than 64 KiB or nested deeper than 16 is refused; the settings file is refused above 16 MiB or a nesting depth of 64; an answer of the token endpoint or of the token-information endpoint above 64 KiB, what `gcloud` writes above 64 KiB on either stream, and an answer to a discovery or connection probe (the Emulator Hub, the Emulator UI, and the project and resource listings used by the connection test) above 1 MiB, are refused; an answer that announces a length above its limit (`Content-Length`) is refused before its body is read, and one that announces none is refused when the limit is passed. For Google sign-in: an OAuth client file is held to the limits of a key file (CON-129), the request to the redirect listener to 8 KiB (SEC-127), and the ID token is read within the limit of the answer that carries it (CON-131). A page of the listing of an account's projects (CON-024) above 1 MiB is refused. In the client file, the token answer and the ID token's payload, an object that names a member twice is refused, as in a key file (CON-010). The limit on what `gcloud` writes is given to the `Process` port, whose adapter stops reading and ends the program when a stream passes it; the output is never read whole and measured afterwards. The fuzz target for service account key files MUST carry its input through the signer's own key parser, not only up to the PEM step. Limits for service data arrive with each service's milestone. | M1 | P, U, E, C, UI |
| SEC-062 | CSV export MUST by default neutralize values that a spreadsheet would treat as a formula (those starting with `=`, `+`, `-`, `@`, tab or carriage return). The option is labeled as changing the data, and the lossless formats are offered alongside. | M3 | U |
| SEC-063 | Reading an archive MUST reject entries with absolute paths or parent-directory components and MUST enforce limits on total uncompressed size and compression ratio. | M3 | U, P |
| SEC-064 | A remote name used as a local file name (for example a Storage object name) MUST be sanitized against path traversal, reserved device names and over-long paths. An existing local file is never overwritten without confirmation. | M5 | U |
| SEC-065 | Exported settings and connection lists MUST NOT contain credentials. Importing one, or opening a FireCraft file (UX-342), validates its schema and version before anything is applied, and MUST show for the user to confirm item by item: every connection it would add; every change to a connection's hosts, environment tag, resource set (SEC-027) or read-only state; every replace that drops a connection's link to its credential: the link is kept only when the method, the project and the principal are all unchanged, and an import never removes a credential record; every read-only mark on a resource or path it would remove (SEC-110, SEC-111); every model endpoint or script origin it would add; and every setting it would make less safe or less private (the thresholds of PRD-015, SEC-052 and SEC-053, the skip of SEC-113, the release check of SEC-025, retention periods). A setting the build does not know is never applied from a file: the import leaves it out and says how many it left out (LOC-045). A library script that an imported or synced file adds or changes MUST be listed in the same way, never brings origin approvals with it (SCR-092), and MUST NOT run from a schedule or as a job's transform until the user has opened and confirmed its new content. | M1 | U, P |
| SEC-115 | A settings file read from a sync target (LOC-052) MUST be treated as untrusted input like an imported file (SEC-061), and every change that SEC-065 lists MUST be shown and confirmed item by item before it is applied, whatever conflict strategy the user chose (LOC-055). A scheduled sync (LOC-056) MUST NOT apply such a change unattended; it waits for the user. | M11 | U, UI |

## 9. The web build

A web application is only as trustworthy as the server that delivers it. The browser build is
designed so that a careful user or organization can host it themselves and check what they run.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-070 | The web build MUST declare a Content Security Policy that allows scripts only from its own origin and the build's two inline scripts, the import map and the loader, by their hashes (KC-203, KC-231), allows WebAssembly to be compiled (KC-094), allows connections only to its own origin (the WebAssembly module is itself fetched as a connection), the fixed hosts of the egress allow list and loopback addresses, and allows no frames, plugins, workers, form submissions or other sources. It names `worker-src 'none'`, because that directive would otherwise fall back to the script sources, and it admits style attributes only by the exact hashes of the two that the toolkit writes when it starts (KC-228). It admits images only from its own origin, for the page's tab icon (SEC-071, KC-246), and no `data:` image; the policy that a host sends names the icon by its exact URL instead (REL-032). It requires Trusted Types and allows no Trusted Types policy (`require-trusted-types-for 'script'; trusted-types 'none'`), so that no script on the page can make markup or code from a string; the build's own scripts need neither (KC-232). The policy MUST be generated by the build, because the hashes and the file names change with every build. Because the policy is fixed when the app is built, hosts added later cannot be reached from the web build. For the same reason it reaches a local emulator only at `127.0.0.1` and `localhost`: the policy cannot name the IPv6 loopback address or an emulator on another host. Loopback is admitted on every port, since an emulator may listen on any, so the policy would let the web build send requests to any HTTP service on the user's own machine; the app itself contacts only the emulator hosts of a connection the user made (SEC-051). Where the host serves files of its own on the app's origin, as the reference deployment's does (KC-099), the policy sent by that deployment MUST admit the app's script files one by one, by exact URL, instead of the whole origin, if every supported browser allows it (KC-107). The header form of the policy MUST be produced by one implementation, from which both the deployment samples and the web smoke tests' server take it, so that the smoke tests exercise the policy and the headers that ship. | M0 | U, W |
| SEC-071 | The web build MUST load nothing from another origin: no third-party scripts, fonts, analytics or CDNs. The page's only image is its tab icon, linked once to a file of the build. The build MUST hold the page to an allow-list of the elements it is written with, the attributes each may carry, and the `meta` names with their exact content, and MUST refuse anything else, including any other icon link and any element that names an image. | M0 | W, R, U |
| SEC-072 | Script and WebAssembly files MUST have names that contain a hash of the bytes actually served, and the browser MUST check the integrity of both. Because the build tool hashes a file before it is optimized, and browsers ignore the integrity attribute on a WebAssembly preload (KC-203), `cargo xtask wasm` MUST recompute the names and hashes from the final files and write the loading elements itself: an import map that gives the script's integrity value to every fetch of it (KC-231), a module preload with the same value, and a loader that fetches the WebAssembly module once, with its integrity value. The build MUST fail if a name, an integrity value, any of the three elements or a hash in the policy differs from what it writes for the final files. So that no browser reads the page otherwise than the build did, the build MUST also refuse a page that is not plain ASCII, that declares its encoding late or that names a character set anywhere but in the first element of its head, a character reference in an attribute, a document in an attribute (`srcdoc`), a style outside the small grammar the page uses, a source map reference in the script, and a custom section of the module other than those the pinned toolchain writes. The tab icon is named by a hash of its bytes like the script and the module; a browser checks no integrity value for an icon, so its name and the build's comparison of the icon link are the check. These checks show that the files agree with each other; that they are the files of the release is shown by its published hashes (SEC-073). When a file fails its check, the page says that FireCraft could not load; when the app itself cannot start, the page shows only the app's own reason. | M0 | U, W |
| SEC-073 | The web app MUST show the origin it was served from and its build hash, labeled as information that an altered copy could falsify. Verification happens outside the page: each release publishes the hashes of its web files, and the user guide explains how to self-host from an archive that was verified first. | M1 | UI, M |
| SEC-074 | On first use, and whenever a credential is added, the web app MUST state plainly that the desktop app or a self-hosted copy is the safer choice for production credentials. | M1 | U, UI |
| SEC-075 | The web app MUST refuse to run when it is embedded in a frame of a different origin. This MUST be enforced in code as well as by policy, because a policy declared inside the page cannot restrict framing (KC-094, REL-032). | M0 | W |
| SEC-076 | On the web, a service account private key MUST be held only as a WebCrypto signing key that script cannot read (KC-337, KC-084), and access tokens only in memory under SEC-005; both are gone when the tab closes. Saving a credential on the device is opt-in per connection, off by default, and possible only under a passphrase (SEC-078). Until SEC-078 is delivered, **Add connection** shows **Save on this device** disabled, with the reason that saving needs a passphrase, which a later release adds. | M1 | W, UI, U |
| SEC-077 | The web app MUST ask the browser for persistent storage (`navigator.storage.persist()`) when the user first saves something, and MUST show what the browser answered (KC-338, KC-339). Without persistent storage, the app warns that the browser may clear saved data and recommends exporting settings. In Safari the warning also says that the browser deletes a site's saved data after seven days of use without interaction with the site (KC-340), and says it whether or not persistent storage was granted, until KC-341 settles whether persistence exempts the site. | M1 | W, UI, U |
| SEC-078 | On the web, a credential MUST be saved only under a passphrase the user sets, and once a passphrase is set, every key of the store (the family keys, the index key and the meta key, LOC-067) and every saved service account key MUST be kept only wrapped under a key derived from it, as the key diagram of spec 004 shows, so that no saved record can be read until the passphrase is given. The key is derived with Argon2id (at least 64 MiB memory, 3 passes, and one lane, since a page derives on one thread: KC-410) from the UTF-8 bytes of the passphrase in Unicode normalization form C, with a salt of 16 bytes from the `Random` port, made anew each time a passphrase is set or changed and kept with the cost beside the wrapped keys, in the object store `keys` under the name `passphrase`. A passphrase MUST have at least 12 characters. Unlocking asks for the passphrase and yields only keys that script cannot read; the key that could release them in readable form MUST NOT be kept after unlocking, neither as a key object nor as bytes that script can read, so a change that needs a new key (saving another credential, the first record of a family, a new generation, LOC-012, or a replaced meta key, LOC-061) asks for the passphrase again. The derived bytes and the memory the derivation worked in MUST be overwritten, or discarded with a worker that is ended, as soon as the derived key is imported; that key is imported for one use at a time (`wrapKey`, `unwrapKey` or `encrypt`) and never for `decrypt`. Every wrapped key MUST be bound to its record by associated data (ADR-0005), and the keys a session works with after a passphrase is set MUST be ones that script cannot read. Without the passphrase the saved data cannot be recovered, and the app says so when the passphrase is set. | M2 | W, U, UI |
| SEC-129 | The web vault MUST be in one of three states: **no passphrase** (the keys kept as LOC-067 says, credentials kept for the session only, SEC-076), **locked** (a passphrase is set and this tab has not been given it) and **unlocked**. A locked tab reads and writes nothing of the store and shows only the unlock screen, drawn with the default of every setting, since none can be read: a field for the passphrase, **Unlock**, **Continue without saved data**, which runs the tab in session-only mode as SEC-125 describes, and **Erase all data** (SEC-092). The commands are `vault.passphrase.set`, `vault.unlock`, `vault.passphrase.change` and `vault.passphrase.remove`, each `local` and `interactive_only` (ARC-039), and exist on the web only; on desktop they fail as `Unsupported` (ARC-022) until SEC-004 (M13). A wrong passphrase fails with `vault.passphrase.wrong`, with no limit on the number of attempts, each of which costs a whole derivation; a passphrase shorter than 12 characters is refused with `vault.passphrase.too_short`; a derivation that fails, for lack of memory or for another reason, fails with `vault.passphrase.derivation_failed` and changes nothing. While the key is derived the tab shows progress (ARC-042). Each tab unlocks for itself: a second tab is locked until it is given the passphrase, and unlocking it does not take the store (ARC-045). | M2 | W, U, UI |
| SEC-130 | Only the tab that holds the store (ARC-045) MUST be able to set, change or remove the web passphrase, and changing or removing it asks for the current passphrase first. Setting or removing it writes the whole store again under new keys (ADR-0005): new family, index and meta keys, and every record sealed again; the old keys and records are deleted only after the new ones are committed, so that an interruption at any point leaves the store readable as it was, under its old keys. Removing it also deletes every saved credential, since none is kept without a passphrase (SEC-076), after a confirmation that names them. Changing it unwraps each key with the old derived key, wraps it with the new one under a new salt, and stores them in one batch (ARC-024); the records stay as they are. A forgotten passphrase is handled as LOC-016 says: nothing can be recovered, and **Erase all data** is the only way to start again. A tab that finds the store under keys it does not hold, because another tab set or removed the passphrase, reads and writes nothing more and asks to be reloaded; a tab unlocked before the passphrase was changed keeps working, because its keys did not change. | M2 | W, U, UI |
| SEC-079 | The web app MUST NOT save credentials when it is not served from the root path of its origin, a page path of `/` or `/index.html`, because other content on that origin could use them, and MUST say why (`vault.not_at_root`). Use for the session remains possible there, with a warning. | M2 | W, UI |
| SEC-125 | When the page is not a secure context, or IndexedDB, WebCrypto or the Web Locks API is unavailable, the web app MUST start in session-only mode: it saves nothing, says why, and offers the desktop app (KC-300, KC-344). Without Web Locks no tab can show that it alone writes to the store (ARC-045, KC-342), so the store adapter refuses to take the store (`store.locks_unavailable`) and nothing is written. The vault's adapters say which of the others is missing (`keys.insecure_context`, `store.unavailable`, `keys.webcrypto_unavailable`). | M1 | W, U, UI |

## 10. Supply chain and releases

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-080 | Continuous integration MUST run `cargo deny check` (advisories, licenses, bans, sources) on every pull request, and its advisory check daily on `main` against a freshly fetched advisory database. `deny.toml` is the one place where an advisory is accepted, each with its reason. A known vulnerability with a fix available blocks merging. | M0 | U |
| SEC-081 | `Cargo.lock` MUST be committed and every build MUST use it unchanged. Dependency updates arrive as reviewed pull requests and are never merged automatically. Build tools that the lockfile does not cover (Trunk, the `wasm-bindgen` command and `wasm-opt`) MUST be installed at pinned versions with verified checksums before the build, which MUST NOT let a tool download another (KC-203). | M0 | U, R |
| SEC-082 | A pull request that adds a dependency MUST state why it is needed, its license, its maintenance state, and whether it runs code at build time. Default features are disabled unless needed. | M0 | R |
| SEC-083 | Workflow actions MUST be pinned by commit hash. Each job declares the minimum `permissions`. No secret is available to code from a fork, and the repository holds no repository-level secret: a secret lives only in a protected environment. `pull_request_target` MUST NOT be combined with checking out the pull request's code. No text from an event or an input is written into a script. A workflow MUST NOT restore a cache that another run saved unless a decision record answers how a poisoned cache is ruled out. `cargo xtask workflows` checks what the files can show. It also holds every workflow and composite action to tables of what is there today: the jobs and their keys, the keys of every step, every `if:` with its place, the steps of every job and action by name and in the order they run, every action with its commit and the value of each of its inputs, the environment variables with their values, each job's image, time limit, needs, environment, permissions and outputs, the triggers, concurrency and inputs of each workflow, the matrix of the checks, and every script by its text or its SHA-256; a test changes each value of the real files in turn, and moves each step to every other place of its job, and requires every change to be refused, the names of workflows and jobs and descriptions aside; and it holds `.config/nextest.toml` to no setup script, no experimental feature and no other store. These tables catch a weakening made by mistake and make every change visible in review; the control for a deliberate change is the owner's review (SEC-101). | M0 | U, R |
| SEC-084 | Release artifacts MUST be built only by continuous integration from a tagged commit on `main`, and published with SHA-256 checksums, build provenance attestations and a software bill of materials. Each packaging job records the SHA-256 of every file it uploads as an output of the job, which no other job can write (KC-252); the release run downloads each artifact by its exact name and compares exactly the expected set of files with those outputs, before `SHA256SUMS` is written and again, with plain tools, before the draft release is created. The job that creates the draft refuses a release folder that holds anything but regular files, and gives the draft exactly the files it compared, by name. Every commit of `main` rehearses both comparisons on the dry run's artifacts and outputs, with the same script text; a carriage return in a job's output is removed before comparing, and a public notice says which line ends each output arrived with. | M1 | U, M |
| SEC-085 | From 1.0, Windows artifacts MUST be Authenticode-signed and macOS artifacts MUST be signed with a Developer ID and notarized. Signing keys are held outside the repository. | M13 | M |
| SEC-086 | Secret scanning with push protection MUST be enabled on the repository, and `cargo xtask secrets` MUST check every commit. Test keys are generated when tests run and are never committed. | M0 | U |
| SEC-087 | `main` MUST be protected: changes arrive by pull request, required checks pass, force-pushes are refused. | M0 | R |
| SEC-088 | Static analysis MUST run on every pull request: Clippy with warnings denied, and a code-scanning analyzer for Rust. | M0 | U |
| SEC-089 | A release artifact MUST NOT contain a path of the machine that built it. Builds remap the source, registry and toolchain paths, debug-symbol files are not shipped because they keep such paths, and a check MUST fail the build if a path of the home directory, the Cargo home, the toolchain or the workspace is found in the binary of any program a release ships (the desktop app and the CLI) or in any file of the web build (KC-204). C code compiled into those programs has the same prefixes trimmed from the source file names it embeds: by `-ffile-prefix-map` where the C compiler is GCC or Clang, and by `/d1trimfile` where it is MSVC, there for each prefix in its long form and in its 8.3 short form (KC-401, KC-402). The check MUST find a path however its prefix and separators are written (with or without the drive, as `/mnt/d` or `/d`, in the verbatim form that begins `\\?\`, also for a network share, with either separator or a run of them, with backslashes doubled, percent-encoded once or twice, or with single components percent-encoded as a `file:` URL has them), in UTF-8 and in UTF-16 little-endian, and MUST print what it does not search for; with nothing to search for, it reports that it did not run instead of passing, and so does the verification of an artifact that had nothing to search for. Error text that becomes a public annotation has this machine's paths replaced in every form the check finds. The files Inno Setup writes at install time (`unins000.dat`, `unins000.msg`) are not build artifacts and are not searched; the uninstaller program is. | M0 | U |

## 11. Privacy

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-090 | The end-to-end suite MUST fail if any outbound request goes to a host outside the allow list or carries an identifier not required by the API. It reads the egress record that test builds write for every request (QA-057), whether or not the request was sent to a stand-in, and fails on a host outside the allow list and on a header or a query parameter whose name is not in the list of names FireCraft's requests may carry. That list is kept beside the check, and a name is added to it only together with the requirement that needs it. | M1 | U, E, C |
| SEC-091 | Remote data MUST NOT be persisted locally except: in the record families that the inventory of [spec 004](004-local-data.md#2-what-is-stored-and-what-is-not) marks as holding it (undo snapshots, which are encrypted, time-limited and can be turned off; and the identifiers, names and literal values in the workspace session, saved queries, history, known names, saved views and filters, the activity log and job reports); assistant conversations and the assistant's request log, which are encrypted, time-limited and can be turned off (AST-090, AST-091); in files the user explicitly exports or downloads; and, on desktop, in a temporary copy made when the user explicitly opens a file in another application, which is removed on exit and at the next start. Query results, documents, user records and file contents are otherwise held in memory only. | M2 | U, R |
| SEC-092 | **Erase all data** MUST remove the store, its keys, the logs, the pre-migration copy (LOC-022) and the crash notes (SEC-043) in one confirmed action, after which the app returns to its first-run state without a restart. The keys are removed first and the store after them, so that an interrupted erasure leaves a store that nothing can read, which the next start reports and offers to finish (LOC-016); the pre-migration copy and the logs follow, and the logs are erased even when the store could not be removed. On desktop the instance lock file (ARC-045) is neither removed nor released: it is empty, and the running app holds it so that no second instance opens the store meanwhile. On the web the keys are removed from the object store `keys` and from the copy made before a migration (`premigration_keys`) in one transaction. A test MUST show that nothing readable remains: on desktop, that the device-bound key and the store files are gone; on the web, that the database and its keys are deleted. The user guide states that a browser may keep deleted bytes on disk until it compacts its storage. Google sign-ins deleted this way are not revoked at Google: the confirmation says so and names the page of the Google Account where the user removes the access (KC-387). | M1 | E, U |
| SEC-093 | The app and the repository MUST carry a short privacy statement listing exactly what leaves the device, to which hosts, and when. It MUST also say what the host of the reference web deployment records about visitors, as every web host does (KC-100). Among the requests to `oauth2.googleapis.com` it MUST name the token-information call, which FireCraft makes only for a `gcloud` connection (CON-021), and the requests of Google sign-in: the exchange of the code, the renewals and the revocation (CON-080, CON-106). It MUST say that Google's sign-in page is opened in the user's own browser and that FireCraft sees neither the password nor the page. From M12 it MUST describe what the assistant can send, to which endpoint and when (AST-026), and state that the browser companion sends nothing (EXT-004). | M1 | R, U, UI |

## 12. Process

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| SEC-100 | This threat model MUST be reviewed whenever a trust boundary, a credential type or an allow-listed host changes, and before every minor release. | M1 | R |
| SEC-101 | A **deep security review** MUST be carried out for any change that touches `auth`, the vault, the store's encryption, the `HttpClient` and `LocalListener` adapters, a parser of external input, the update check, the script interpreter and the script API's boundary with the engine, the automation interface, the handling of links and FireCraft files, settings sync, the assistant's requests to model endpoints, the browser companion and its native messaging host, or a workflow that builds or releases. Its outcome is recorded in the pull request. | M0 | R |
| SEC-102 | Before 1.0 the project SHOULD obtain a review of the credential and storage design by someone who did not write it. | M13 | R |
| SEC-103 | Vulnerabilities MUST be handled as described in [SECURITY.md](../../SECURITY.md): private report, fix, advisory, patched release. | M0 | R |

## 13. Risks that remain

Stated so that nobody assumes more protection than exists.

- **Code running as the user** can use the keychain item and read memory. A passphrase (SEC-004)
  raises the cost; it does not remove the risk.
- **A secret in memory is not locked there, and some copies cannot be erased.** FireCraft reads a
  secret into buffers that erase themselves (CON-012), but it does not lock its memory, so a
  secret in use can reach the disk through the page file or swap, through hibernation and through
  a memory dump (KC-421, KC-422, KC-424); on macOS the system encrypts what it swaps (KC-423).
  Locking would keep a secret out of the page file and swap, not out of a hibernation file: Linux
  says that suspending saves memory whatever is locked, and Windows promises of a locked page
  only that it is not written to the page file (KC-421, KC-424). Copies made by
  others are freed or kept without being erased (SEC-005): the working copies of the JSON parser
  where a command's parameters arrive as JSON, as the CLI gives them, the toolkit's text field
  while a key or token is pasted, the operating system's file cache, and on the web the browser's
  `File`, `Blob` and read buffers.
- **The sign-in address is an argument of the system's opener.** On macOS and Linux the address
  of Google's sign-in page, with its `state` and code challenge, is the one argument of the
  program that opens it (SEC-011), and on every system it may be the argument of a browser that
  is started for it: a desktop browser on Windows is handed the address through its command
  line as well, as far as its registration shows (KC-427). Programs of the same user can read a
  program's arguments while it runs. Programs of other accounts can on Linux, unless the system
  hides other accounts' processes (KC-417). On macOS the kernel refuses them (KC-418), but the
  system's `ps` appears to show every account's arguments (KC-419). For Windows the register
  does not settle it (KC-420). Neither value lets them complete a sign-in: the code reaches only FireCraft's loopback
  listener and is exchanged only with the verifier, which never leaves FireCraft (SEC-012,
  KC-364).
- **On Windows the store's directory inherits the access list of the user's local application data
  directory**, and an inherited list can admit readers other than the user, for example once an
  administrator widens it (KC-346). What protects saved data from another reader on the machine is
  its encryption (LOC-010), not the access list, and that protection ends where the device-bound
  key can be read: by a program running as the user, or by an administrator (below). Whether the
  directory should instead get an access list of its own is the owner's decision (OD-16).
- **A typed confirmation guards against mistakes, not against a program.** The word or name that a
  destructive command asks for (SEC-124), `--confirm` of the CLI included, stops a slip of the
  hand. Any program running as the user can run the CLI with the confirmation and erase or remove
  what the user could.
- **Loopback is open to every account of the machine, and on Windows the locator files may be.**
  Another account can listen on a port that discovery asks without any locator file: the Emulator
  Hub's, the Emulator UI's and, when no hub answers, each emulator's own (CON-118, CON-119). So
  discovery can be shown emulators that are another account's (T18). Locator files add little to
  this. On macOS and Linux discovery reads only those that belong to the account FireCraft runs
  as. It learns that account from an empty file it makes in the temporary directory and removes at
  once; when it cannot make one, it reads no locator file and says that it could not. On Windows
  every locator file of the directory counts, whoever wrote it. The directory is the one the
  Firebase CLI names, by default the one `TEMP` names, else `temp` under the Windows directory
  (KC-406). The second lets every account create files, as far as is known (KC-425); for the
  first, whether another account can write there is not settled (KC-426). A planted file can
  name only loopback or an emulator host the user added, and is used only when a hub there answers
  with the file's process ID (CON-030), so it reaches no host that the ports do not already
  expose. What protects the user is that an emulator connection is tagged Local and carries only
  the emulator admin token (CON-032, CON-033).
- **A save that is cut short can leave its partial file.** While a file is saved, its contents
  are written to a temporary file beside the chosen path (LOC-005). If the process ends before
  the save does, that file stays, with what had been written: settings or exported data, never a
  credential.
- **A Google sign-in is as powerful as its account.** Its refresh token reaches, within the
  scopes granted, every project the account can reach, and Google ends it only when it is revoked
  or left unused for six months (KC-369). FireCraft protects the stored copy as it protects a key
  (SEC-001). Granting fewer services when signing in (CON-105), and a read-only role for the
  account, are the user's controls.
- **Grants FireCraft no longer holds stay valid at Google** until Google ends them (KC-369): a
  refresh token replaced to add a scope, which cannot be revoked by itself without ending the new
  one (KC-388); a sign-in the user declined to keep (CON-132); and Google sign-ins deleted by
  clearing data or by **Erase all data** (SEC-092). A copy of the store taken earlier still holds
  them. The Google Account's page of connected apps removes them (KC-387).
- **The browser keeps the addresses of a sign-in.** The address FireCraft opens (with `state`, the
  challenge and the client ID) and the one Google sends the browser back to (with the code and
  `state`) stay in the browser's history, and travel wherever the user synchronizes it. The code
  works once and only with the verifier, which never leaves FireCraft's memory (SEC-012).
- **Google sign-in is tested against stand-ins.** That Google refuses a code without its
  verifier, how far a revocation reaches, that a Personal-mode client admits one account, how a
  browser treats a page's requests to loopback, and whether another account on the machine can
  read the sign-in address from a process listing, are Google's or the platform's behaviour. They
  rest on the register and on the owner's checks (OA-15, OA-16 of spec 013), not on a test.
- **A compromised web host** can serve altered code to everyone who visits it. Self-hosting and
  published hashes let a user avoid this; they do not protect a user who does not check.
- **The reference web deployment's host serves files of its own on the app's origin.** Firebase
  Hosting answers under a reserved path on every site with Google's scripts and sign-in helper
  pages, and offers no way to turn them off (KC-099). The app never loads them, and its policy is
  written to refuse them (SEC-070), but a flaw in one of those pages would be a flaw on the app's
  origin. Google already holds the data of every project the app connects to, so this adds a way
  in for others, not a new party to trust. A self-hosted copy on a plain static host does not have
  this property.
- **Whoever hosts the web build sees who loads it.** A web host receives the address of every
  visitor. The app sends it nothing else, and the privacy statement says what the reference host
  keeps (SEC-093).
- **On the web, saved data without a passphrase is only as protected as the browser profile.** The
  keys are in the same profile as the data, and a script on the same origin can use them even
  though it cannot read them. This is why credentials are never saved on the web without a
  passphrase (SEC-078) and why the app wants an origin of its own (REL-030).
- **The release's checks are rehearsed on `main`, not on a tag.** Every commit rehearses the
  comparison of the artifacts with their recorded digests (SEC-084), but a difference that only a
  tagged run has, such as signing, first shows on the day of a release. The artifacts of a dry
  run can be downloaded for one day by anyone signed in to GitHub: they are unsigned builds of a
  public commit and hold no secret. An update of an action needs its pin changed by hand in the
  table of `cargo xtask workflows`, or the check fails.
- **The web build may send requests to any port of the local machine.** Its policy admits loopback
  on every port, so that it can reach local emulators wherever they listen (SEC-070). Code that
  took over the page could therefore call other HTTP services on the same machine.
- **Trusted Types protect only where the browser enforces them.** Safari before 26.0 ignores that
  part of the policy (KC-232). The other layers hold there: no inline script beyond the build's
  two, each by its hash, and an integrity check on the script and the module.
- **A pull request defines the checks that judge it.** The hosting service runs the workflows, the
  check tools and their configuration as the pull request has them (KC-214). A change to those
  paths can turn the required check green without proving anything. The control is review, not
  automation: only the owner merges, the code owners file names the paths, and such a change is
  read before its result is trusted (QA-094).
- **Whoever can push a release tag starts a release.** A tag push runs the release workflow as the
  tagged commit has it, so the checks inside that file bind only an honest tag. What binds
  everyone is in the settings: a rule that lets only the owner create version tags and lets
  nobody move them, and a protected environment that holds every release secret and waits for
  the owner's approval (REL-003, REL-041). No release tag is pushed before those settings exist.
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
- **The device-bound key is as safe as the operating-system account.** On Windows any program
  running as the user reads it without a prompt, and an administrator can obtain it while the user
  is signed in. On a stolen disk without full-disk encryption, someone who guesses or cracks the
  account's password can decrypt it, and with an account that has no password, anyone can.
  Full-disk encryption (BitLocker, FileVault) and an account password are the user's controls.
- **A build that is not signed may be asked for keychain access again after each update** on
  macOS; whether it is, is not yet settled (KC-093). The user should allow access only right after
  starting FireCraft themselves.
- **The store detects a damaged or moved record, not an old one.** Someone who can write the
  store's files and kept an older copy can put back an earlier version of a record, such as a
  connection that was not yet read-only, or delete records, without the app noticing.
- **What the store does not hide:** which record families hold data, how many records each has,
  their sizes, and the order of ordered records.
- **FireCraft cannot vouch for the `gcloud` it runs.** It runs the one whose location the user
  confirmed. Checking its version shows that the wrong program was not chosen by mistake; it does
  not show that the program is genuine, because the check runs it. A folder on the search path
  that another account can write lets that account run code as the user, in FireCraft as in the
  user's own terminal. On Windows FireCraft does not examine who may write to the folder that
  holds `gcloud` (SEC-126). Looking for `gcloud` asks every drive letter on the search path
  whether the file is there, which reaches the share behind a mapped network drive (CON-125);
  a location whose final path is a share is refused once examined. Windows was seen to give
  that form for a letter mapped to an SMB share (KC-398); for other kinds of network drive it
  is not established, so `gcloud` on such a drive may still be offered for confirmation.
- **Ports on this machine belong to no one.** Another program or account can answer where an
  emulator is expected. FireCraft sends it only the emulator's well-known admin token, never a
  real credential, but anything the user writes to that "emulator" goes to that program.
- **`gcloud` has its own network traffic and settings.** It refreshes its tokens itself and honors
  its own proxy variables; FireCraft's rules for its own requests do not apply to it (SEC-120).
  The environment it inherits also decides which interpreter, start-up file, configuration and
  credentials it uses (`CLOUDSDK_PYTHON`, `PYTHONSTARTUP`, `CLOUDSDK_CONFIG` and
  `GOOGLE_APPLICATION_CREDENTIALS` are examples). FireCraft passes them on as a terminal would:
  whoever can set the environment FireCraft starts in can already run code as the user. On
  macOS and Linux a `gcloud` that is running when FireCraft is killed keeps running until it
  ends by itself, and a process it started in a session of its own is not ended at the time
  limit either (SEC-119).

## 14. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| SPQ-1 | Which kinds of proxy does SEC-123 support from M2, and with which kinds of proxy authentication? The owner decides; until then the proxy setting cannot be built. | M2 |
| SPQ-2 | Which held modifier skips a single-item confirmation under SEC-113, on each system? The owner decides; until then the skip cannot be built, and every confirmation is asked. | M2 |
