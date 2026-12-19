# 005 · Connections

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

Before anything else, a user has to point FireCraft at a project. This document defines the ways to
do that, how credentials become access tokens, how projects, databases, instances, buckets and
running emulators are found, and what a user can set per connection. The choice of methods is
justified in [ADR-0007](../decisions/0007-connection-methods.md).

## 2. Concepts

- A **credential** proves who is calling. One credential can reach many projects.
- A **connection** is one project (or one emulator) reached with one credential, plus the user's
  settings for it: name, environment tag, read-only flag and defaults.
- A **principal** is the identity behind a credential: a service account email or a user's email.

## 3. Connection methods

| Method | Desktop | Web | Milestone | Token lifetime | Notes |
| --- | --- | --- | --- | --- | --- |
| **Service account key** | Yes | Yes | M1 | 1 hour, renewed silently | Works everywhere; the key is long-lived and powerful (SEC-013). On the web it is kept for the session unless a passphrase is set (SEC-076, SEC-078) |
| **`gcloud` sign-in** | Yes | No | M1 | 1 hour, renewed by asking `gcloud` | No secret is stored by FireCraft (SEC-010) |
| **Firebase CLI sign-in** | Yes | No | M1 | As `gcloud` | Only if KC-170 holds; otherwise a pointer to the `gcloud` method (CON-124) |
| **Temporary access token** | Yes | Yes | M1 | About 1 hour; the user supplies the next one | The user pastes a token they obtained themselves; nothing is stored (CON-026) |
| **Emulator** | Yes | Loopback | M1 | Not applicable | Always tagged Local |
| **Google sign-in with your own OAuth client** | Yes | Limited | M11 | Refreshable on desktop; one hour on the web | For teams that register their own client (KC-004, KC-005) |
| **Google sign-in, one click** | Yes | Limited | M11, once OD-2 is accepted | As above | Needs a FireCraft-owned client verified by Google (KC-006, OD-2) |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-001 | **Add connection** MUST offer every method available on the current platform, say in one sentence what each needs, and explain why an unavailable method is unavailable (PRD-003). | M1 | UI |
| CON-002 | Adding a connection MUST end with a **test** that sends the probe listed below for each service and reports, per service, whether it is reachable and, if not, the error category and the missing permission or disabled API when the response names one. All probes exist from M1, before the services' own screens do. | M1 | C, UI |
| CON-003 | A connection MUST NOT be saved until the user has chosen its environment tag, with no tag preselected for a real project (SEC-051). | M1 | UI |
| CON-107 | **Add connection** and the user guide MUST state that FireCraft acts with the IAM permissions of the connection's credential, so Security Rules do not apply to anything it reads or writes. | M1 | UI, R |
| CON-126 | When the user opens **Add connection**, and at first run, FireCraft MUST offer as suggestions the sign-ins it finds already on the device (`gcloud` Application Default Credentials, a Firebase CLI sign-in under CON-124, and a service account key file named by `GOOGLE_APPLICATION_CREDENTIALS`), each with its account. None is used until the user confirms it and chooses its environment tag (CON-003), and a key file found this way is imported under CON-010 and SEC-006. | M1 | U, UI |

The connection test sends one small request per service. The answers are used only to report
whether the service can be reached; they are not shown and not kept.

| Service | Probe | Notes |
| --- | --- | --- |
| Cloud Firestore | List databases (KC-011) | |
| Authentication | List users with a page size of one (KC-050) | |
| Cloud Storage | List the buckets linked to Firebase, one page (KC-013) | |
| Realtime Database | List instances, one page (KC-012) | Needs the project number (CQ-5) |
| Emulator connection | One request to each configured emulator address | |

## 4. Service account key

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-010 | The user MUST be able to add a service account key by choosing a file, dropping it on the window, or pasting its text. FireCraft validates that it is a service account key with a project ID, client email and private key before accepting it, and reports precisely what is wrong otherwise. After a pasted key is accepted, FireCraft MUST warn that the key is still in the clipboard and its history, and offer to clear the clipboard (SEC-033). | M1 | U, UI |
| CON-011 | Tokens MUST be obtained with the JWT bearer grant at Google's token endpoint (KC-001). The endpoint is a constant in the application. The `token_uri` and any other URL inside the key file MUST be ignored. | M1 | U, C |
| CON-012 | The private key MUST be handed to the `Signer` port at import and never held by other code afterwards (SEC-003, SEC-005). | M1 | U, R |
| CON-013 | For a service account, FireCraft MUST request a separate token per service with the narrowest scopes that service needs (SEC-008), and read-only scopes for a read-only connection where the service offers them. | M1 | U, C |
| CON-014 | A key whose project differs from the project the user wants MUST be usable: the user can add further project IDs that the same service account can reach. | M1 | UI, C |
| CON-015 | If Google rejects the assertion because the device clock is wrong, FireCraft MUST say that the clock is the cause. | M1 | U |
| CON-100 | **Add connection** MUST explain in a few steps how to create a service account key and MUST offer to open the console page where keys are created for the project the user named (KC-184), in the system browser. | M1 | UI |
| CON-101 | The user MUST be able to replace the credential of an existing connection, for example after rotating a key, keeping its settings, tabs and saved queries. If the new credential's principal differs from the old one, FireCraft MUST name both and ask for confirmation. | M1 | U, UI |

## 5. `gcloud` sign-in (desktop)

People who already use the Google Cloud CLI can connect without creating or storing any secret.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-020 | FireCraft MUST detect whether `gcloud` is installed and whether Application Default Credentials exist (KC-007), and show which Google account they belong to before the user confirms. | M1 | U, UI |
| CON-021 | Tokens MUST be obtained by running `gcloud auth application-default print-access-token` (KC-009) through the `Process` port (SEC-011), held in memory only, and requested again shortly before they expire. | M1 | U, E |
| CON-022 | If `gcloud` is missing or not signed in, FireCraft MUST show the exact command for the user to run in their own terminal. FireCraft never starts a sign-in on the user's behalf. | M1 | UI |
| CON-023 | Requests made with user credentials MUST carry the `x-goog-user-project` header (KC-008). It defaults to the connection's project and can be changed per connection. A quota-project failure MUST be explained with the fix. | M1 | U, C |
| CON-024 | With user credentials FireCraft MUST list the Firebase projects the account can reach (KC-010), with search and paging, and let the user add any number of them as connections. | M1 | C, UI |
| CON-025 | A service account key named by `GOOGLE_APPLICATION_CREDENTIALS` is offered under CON-126. A user Application Default Credentials file (`authorized_user`, KC-007a) MUST NOT be used without running `gcloud` unless the owner decides otherwise (OD-13), because refreshing it uses `gcloud`'s OAuth client, which ADR-0007 rejects; FireCraft runs `gcloud` instead (CON-021). | M11 | U, R |

### Temporary access token (desktop and web)

Anyone who can obtain an OAuth access token for their Google account can use it directly, for about
an hour, without creating a service account key. It is the way to use the web app in an
organization that does not allow such keys.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-026 | The user MUST be able to connect by pasting an OAuth access token they obtained themselves, for example from `gcloud auth application-default print-access-token` (KC-009), together with the project ID. This MUST work on desktop and on the web. | M1 | U, UI, W |
| CON-027 | A pasted token MUST be held in memory only (SEC-005). It MUST NOT be written to the store, to logs or to a settings export. The connection's settings are saved; the token is asked for again when it is missing or no longer accepted. | M1 | U, R |
| CON-028 | FireCraft MUST NOT send a pasted token anywhere to inspect it. It learns that the token is no longer accepted from the service's answer (CON-052), then puts the connection into the "needs attention" state and asks for a new token, keeping the connection's tabs and the checkpoints of its jobs. | M1 | U, E |
| CON-029 | A pasted token MUST be treated as a user credential: CON-023 applies to it, and its scopes are whatever the user's sign-in granted, so a read-only connection is enforced by the engine alone and says so (SEC-008). | M1 | U, C |
| CON-125 | When `gcloud` is not found on the search path, the user MUST be able to choose its location by hand; FireCraft checks that it is the Google Cloud CLI before using it and remembers the confirmed location (SEC-011). | M1 | U, UI |

## 6. Emulators

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-030 | FireCraft MUST find running emulators by asking the Emulator Hub on the loopback address at its default port (KC-018) and, on desktop, by reading the hub locator files (KC-019). Discovery runs when the user opens **Add connection**, when the user asks for it, and once at start when CON-117 is on; never continuously. | M1 | C, E |
| CON-031 | The user MUST be able to add an emulator by hand: a project ID and a host and port per service, prefilled with the default ports (KC-017). | M1 | UI |
| CON-032 | Requests to an emulator MUST use the emulator's admin token (KC-020) and MUST NOT carry any real credential. | M1 | U, C |
| CON-033 | An emulator connection MUST always be tagged Local, MUST NOT be re-taggable, and MUST NOT be able to reach a Google host (SEC-051, SEC-054). | M1 | U |
| CON-034 | The interface MUST show whether each emulator of a connection is currently running, re-check when the user returns to it, and explain how to start it when it is not. | M1 | UI |
| CON-035 | An emulator on a host other than loopback MUST be added explicitly, with a warning that the traffic is not encrypted (SEC-022). This is available on desktop only: the web build's security policy is fixed when it is built (SEC-070), and the web app says so. | M1 | UI, W |
| CON-036 | Where a real project is connected and an emulator for the same project ID is running, FireCraft MUST offer to pair them, enabling "copy to the emulator" (JOB-083). | M3 | UI |
| CON-117 | A setting **Find emulators at start**, on by default, MUST run emulator discovery (CON-030) once when the app starts, on loopback only, and list what it finds without adding any connection. | M1 | U, E |
| CON-118 | The Emulator Hub port and the Emulator UI port used for discovery MUST be settings, defaulting to the ports in KC-017. | M1 | U, UI |
| CON-119 | When no Emulator Hub answers, discovery MUST probe each service's default port on loopback (KC-017) and offer only the ports whose answer identifies the expected emulator (KC-177). | M1 | C, E |
| CON-120 | When an emulator is added by host and port, FireCraft MUST read the project ID from the hub or the Emulator UI at that host where one answers (KC-176), and otherwise ask for it. | M1 | C, UI |
| CON-121 | An emulator host MUST accept a host name, an IPv4 address or an IPv6 address in brackets, so that emulators on another machine or in a container can be reached (CON-035). | M1 | U |
| CON-122 | An emulator address MAY use `https`, for an emulator behind a TLS proxy; the certificate MUST then be validated as in SEC-021, with no exception for the emulator. This is desktop only, like CON-035. | M1 | U, UI |
| CON-123 | Emulators found by discovery but not saved MUST leave the list when a discovery run or a re-check (CON-034) finds them not answering, and return when a later one finds them answering; FireCraft does not poll for them (CON-030). A saved emulator connection MUST stay, be marked stopped (CON-034) and work again without user action once its emulator answers. | M1 | E, UI |

## 7. Finding what is in a project

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-040 | Each service's resources MUST be discovered the first time the user opens that service for a connection, not when the connection is added: Firestore databases (KC-011), Realtime Database instances (KC-012), Storage buckets (KC-013). The connection records the project *number* as well as the project ID once it is known, because instance listing needs it (KC-012, CQ-5). | M2 | C |
| CON-041 | A failure to discover one service (disabled API, missing permission) MUST be shown in that service's place, with the cause, and MUST NOT affect the others. | M2 | C, UI |
| CON-042 | Where discovery is impossible or incomplete (an emulator without a listing API, a bucket not linked to Firebase, an instance in another region), the user MUST be able to add the resource by name or URL. Before it joins the connection's resource set (SEC-027), FireCraft MUST name the host or bucket, say that it may belong to another project, and ask for confirmation. | M2 | UI |
| CON-043 | The user guide MUST list, per feature, the IAM permissions it needs, and suggest a least-privilege custom role for read-only use. | M13 | R |
| CON-102 | With any credential, the user MUST be able to type a project ID by hand when project listing is refused or the project is not listed, including a Google Cloud project that is not a Firebase project. The connection test (CON-002) then checks it before it is saved. | M1 | UI, C |
| CON-103 | When a request or the connection test fails for a missing permission or a disabled API (KC-182), FireCraft MUST name the permission or API, the principal, the smallest predefined role that grants it (KC-173), the steps in the console, and a copyable `gcloud` command that would grant the role or enable the API. FireCraft MUST NOT run that command itself. | M1 | U, UI |
| CON-104 | A Firestore database ID, Realtime Database instance or bucket the user added by hand (FS-004, CON-042) MUST be saved with the connection, listed beside discovered ones with a mark saying it was added by hand, and removable. This applies to emulator connections as well. | M2 | U, UI |
| CON-110 | The user MUST be able to refresh the list of projects that a user credential can reach (CON-024) at any time. Projects that have disappeared are marked on their connections, never removed. | M1 | C, UI |
| CON-111 | The user MUST be able to refresh a connection's discovered resources (Firestore databases, Realtime Database instances, buckets) and its known collection names at any time. New ones appear at once; ones that have gone are marked, and their open tabs show the `NotFound` state. | M2 | C, UI |
| CON-114 | A **database picker** MUST be reachable beside the connection in the switcher and by shortcut. It lists the connection's Firestore databases with their edition, mode and location, and its Realtime Database instances once M6 exists, filters as the user types, and works fully by keyboard. | M2 | UI |
| CON-115 | A project with no Firestore database (KC-181) MUST be addable. Its Firestore view MUST say that no database exists and offer refresh, opening the console in the system browser, and creating a database once that command exists (M7). | M2 | UI, C |

## 8. Tokens

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-050 | Access tokens MUST be cached in memory per connection and scope set, and renewed at least five minutes before they expire. | M1 | U |
| CON-051 | When several requests need a token at once, exactly one renewal MUST be performed and shared. | M1 | U |
| CON-052 | When a request is rejected as unauthenticated, FireCraft MUST renew the token and retry once. A second rejection is an `Auth` error that tells the user what to reconnect. | M1 | U, C |
| CON-053 | A credential that stops working (revoked key, deleted service account, signed-out `gcloud`) MUST put its connections into a visible "needs attention" state without losing their settings, saved queries or tabs. | M1 | E, UI |
| CON-054 | Removing a connection MUST discard its cached tokens at once. Removing the last connection that uses a credential deletes the credential (SEC-007). | M1 | U, E |

## 9. Connection settings

| Setting | Meaning | Default |
| --- | --- | --- |
| Name | Shown in the switcher and on tabs | The project's display name or ID |
| Environment tag | Production, Staging, Development, Local | None; must be chosen (CON-003) |
| Read-only | Blocks every write and destructive command (SEC-050) | Off |
| Default database | The Firestore database opened first | `(default)` |
| Quota project | Sent with user credentials (CON-023) | The connection's project |
| Request concurrency | Parallel requests allowed (ARC-044) | 8 |
| Notes | Free text for the user | Empty |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-060 | Every setting above MUST be editable after the connection is created, except the hosts and project of the connection, which are fixed (SEC-054). | M1 | UI |
| CON-061 | Connections MUST be groupable and reorderable by the user, and searchable by name, project ID and tag. | M1 | UI |
| CON-062 | Duplicating a connection (for example to keep a read-only twin of a production connection) MUST be one action. | M1 | UI |
| CON-108 | The connection switcher MUST be able to group connections by credential, showing the principal as the group heading, as an alternative to the user's own groups (CON-061). | M1 | UI |
| CON-109 | The user MUST be able to remove a credential together with every connection that uses it in one confirmed action. The confirmation lists those connections and says the credential is destroyed (SEC-007). | M1 | E, UI |
| CON-112 | Each connection MUST have an optional colour chosen from a fixed palette that meets the contrast rules of UX-064. The colour is shown in the switcher and on the connection's tabs beside the environment tag and never replaces it (SEC-051). | M1 | UI |
| CON-113 | The user MUST be able to assign a keyboard shortcut to a connection that opens it, with conflicts detected as in UX-143. | M11 | UI |
| CON-116 | Once pairing exists (CON-036), changing a tab's connection (UX-309) MUST offer the paired connection of the same project first, such as its paired emulator, keep the open path where it exists there, and announce the switch. | M3 | UI |

## 10. Commands

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `connections.list` | local | call | — |
| `connections.detect_gcloud` | local | call | — |
| `connections.add_service_account` | local | call | Remove the connection |
| `connections.add_gcloud` | local | call | Remove the connection |
| `connections.add_access_token` | local | call | Remove the connection |
| `connections.add_emulator` | local | call | Remove the connection |
| `connections.add_project` | local | call | Remove the connection. Adds another project reached with a credential already held (CON-014) |
| `connections.discover_emulators` | read | call | — |
| `connections.set_credential` | local | call | — Supplies a missing credential, a new pasted token, or a replacement credential (CON-028, CON-101, LOC-041) |
| `connections.update` | local | call | Restore previous settings |
| `connections.duplicate` | local | call | Remove the copy |
| `connections.arrange` | local | call | Restore the previous order and groups (CON-061) |
| `connections.remove` | local, confirm required | call | Not undoable: the credential is destroyed (SEC-007). The confirmation says so |
| `connections.test` | read | call | — |
| `projects.list` | read | call | — Also the refresh of CON-110 |
| `connections.detect_firebase_cli` | local | call | — CON-124; runs the Firebase CLI's documented account command (KC-171) |
| `connections.add_firebase_cli` | local | call | Remove the connection. Only if KC-170 holds (CON-124) |
| `connections.add_google` | local | call | Remove the connection. Opens the consent page in the system browser and waits on the loopback listener (CON-080, SEC-012) |
| `connections.grant_scopes` | local | call | — Asks Google for one more service's scope (CON-105) |
| `connections.remove_credential` | local, confirm required | call | Not undoable: the credential is destroyed and a Google grant revoked (CON-109, CON-106). The confirmation says so |
| `connections.refresh_resources` | read | call | — CON-111 |
| `connections.read_only_marks.set` | local, confirm required to remove a mark | call | Sets or removes the read-only mark of one resource or path prefix (SEC-110, SEC-111). `interactive_only` (ARC-039) |

The commands for settings and for clearing saved data are listed in
[Local data](004-local-data.md#7-the-users-control).

## 11. Acceptance scenarios

No emulator stands in for Google's token endpoint or project listing. Scenarios that involve them
run against the test kit's stand-ins for those endpoints (QA-057); the emulators provide the rest.

1. **Service account, end to end.** *Given* a valid key for project P, *when* the user drops the
   file, tags the connection Development and confirms, *then* the test passes per service, the
   connection appears in the switcher, the file is not referenced again, and no plaintext key
   exists anywhere under the store directory. (CON-010, CON-011, CON-002, SEC-001, SEC-006)
2. **Malicious key file.** *Given* a key file whose `token_uri` points to another host, *when* it is
   added, *then* tokens are still requested only from Google's endpoint and no request reaches the
   other host. (CON-011, SEC-020)
3. **`gcloud` not signed in.** *Given* `gcloud` is installed without credentials, *when* the user
   picks the `gcloud` method, *then* FireCraft shows the command to run and stores nothing.
   (CON-020, CON-022)
4. **Emulator discovery.** *Given* the Emulator Suite is running with Firestore and Authentication,
   *when* the user opens Add connection, *then* both are offered with their ports, and the saved
   connection is tagged Local and cannot be re-tagged. (CON-030, CON-033)
5. **Read-only twin.** *Given* a Production connection, *when* the user duplicates it as read-only
   and invokes a write command through it (in M1 the test kit's write command; from M2, deleting a
   document), *then* the command is rejected before any request is sent. (CON-062, SEC-050)
6. **Revoked key.** *Given* a connection whose key Google no longer accepts (the token endpoint
   answers `invalid_grant`), *when* a request is made, *then* the connection shows "needs
   attention" with the next step, and its settings and tabs remain. (CON-052, CON-053)
7. **Web session-only credential.** *Given* the web app and a key added without "save on this
   device", *when* the tab is reloaded, *then* the connection is listed as needing its credential
   and nothing secret is found in IndexedDB. (SEC-076, LOC-014)
8. **Pasted token.** *Given* the web app, *when* the user adds a connection with a pasted token
   and the service later stops accepting it, *then* the connection asks for a new token, the open
   tab is kept, and the token is found neither in IndexedDB nor in the log. (CON-026 to CON-028)

## 12. Google sign-in and impersonation

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-080 | Desktop Google sign-in MUST use the authorization-code flow with PKCE and a loopback redirect (KC-004, SEC-012), keep the refresh token in the vault, and let the user supply their own OAuth client. Scopes are requested per service as in CON-105, and signing out revokes the grant (CON-106). | M11 | U, E |
| CON-081 | Web Google sign-in MUST state that the session lasts about one hour and cannot be renewed without the user (KC-005), and MUST NOT load a script from another origin (SEC-071): it sends the user to Google's sign-in page by redirect or popup and reads the result when the browser returns. | M11 | W, UI |
| CON-082 | One-click sign-in with a FireCraft-owned client MUST NOT ship until Google has verified the client for the scopes it requests (KC-006). | M11 | R |
| CON-083 | Service account impersonation MAY be offered for people who work with short-lived, impersonated credentials, in one of two ways that KC-202 must confirm first: as impersonation the user has set up in `gcloud` itself, so that `gcloud` prints the impersonated token; or by asking the IAM Credentials API for a short-lived token with the connection's own credential, the service account's address checked as an email address and sent only inside the request. FireCraft MUST NOT pass the service account's name or any other text supplied by the user to `gcloud` (SEC-011). | M11 | E |
| CON-105 | Google sign-in MUST ask for scopes one service at a time, when the user first opens that service on a connection, naming the account and requesting the narrowest scope that service needs, read-only where the connection is read-only (KC-174, SEC-008). If the user refuses a scope or Google later revokes it, only that service shows the missing access with an action to grant it again. | M11 | U, E |
| CON-106 | Removing the last connection of a Google sign-in, or signing it out, MUST revoke its refresh token at Google's revocation endpoint (KC-175), sending the token in the request body, before the credential is deleted from the vault. A failed revocation is reported with the link to revoke it by hand. | M11 | U, C |

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| CQ-1 | Which scopes exactly does each service need at minimum, and which have read-only forms? A knowledge check per service before CON-013 is implemented. | M1 |
| CQ-2 | Does `gcloud auth application-default print-access-token` behave the same for a user ADC and a service-account ADC, and what does it print on failure? | M1 |
| CQ-3 | Does each tier-1 browser let a page served over HTTPS call an emulator on `http://127.0.0.1` (KC-022)? | M1 |
| CQ-4 | OD-2: does the owner want to register and verify a FireCraft OAuth client? | M11 |
| CQ-5 | Knowledge check needed: which call returns a project's number for a service account connection that did not list projects, and with which scope. The Realtime Database probe of the connection test needs it. | M1 |
| CQ-6 | Knowledge check needed: which scopes `gcloud auth application-default login` grants by default, and whether the Realtime Database REST API accepts such a token in place of one with `firebase.database` (KC-060, KC-095). | M1 |

## 14. Firebase CLI sign-in (desktop)

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-124 | If the Firebase CLI offers a documented command that prints a short-lived access token for its signed-in account (KC-170), FireCraft MUST offer that sign-in as a desktop connection method that behaves like the `gcloud` method (CON-020 to CON-022, SEC-010); if it does not, FireCraft MUST detect a Firebase CLI sign-in with a documented command (KC-171) and point the user to the `gcloud` method. FireCraft MUST NOT read the Firebase CLI's files or reuse its OAuth client or refresh token (ADR-0007). | M1 | U, UI, R |
