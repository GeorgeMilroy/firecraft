# 005 · Connections

| | |
| --- | --- |
| Status | Draft |
| Version | 0.1 |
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
| **Temporary access token** | Yes | Yes | M1 | About 1 hour; the user supplies the next one | The user pastes a token they obtained themselves; nothing is stored (CON-026) |
| **Emulator** | Yes | Loopback | M1 | Not applicable | Always tagged Local |
| **Google sign-in with your own OAuth client** | Yes | Limited | Later | Refreshable on desktop; one hour on the web | For teams that register their own client (KC-004, KC-005) |
| **Google sign-in, one click** | Yes | Limited | Later | As above | Needs a FireCraft-owned client verified by Google (KC-006, OD-2) |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-001 | **Add connection** MUST offer every method available on the current platform, say in one sentence what each needs, and explain why an unavailable method is unavailable (PRD-003). | M1 | UI |
| CON-002 | Adding a connection MUST end with a **test** that sends the probe listed below for each service and reports, per service, whether it is reachable and, if not, the error category and the missing permission or disabled API when the response names one. All probes exist from M1, before the services' own screens do. | M1 | C, UI |
| CON-003 | A connection MUST NOT be saved until the user has chosen its environment tag, with no tag preselected for a real project (SEC-051). | M1 | UI |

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

## 5. `gcloud` sign-in (desktop)

People who already use the Google Cloud CLI can connect without creating or storing any secret.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-020 | FireCraft MUST detect whether `gcloud` is installed and whether Application Default Credentials exist (KC-007), and show which Google account they belong to before the user confirms. | M1 | U, UI |
| CON-021 | Tokens MUST be obtained by running `gcloud auth application-default print-access-token` (KC-009) through the `Process` port (SEC-011), held in memory only, and requested again shortly before they expire. | M1 | U, E |
| CON-022 | If `gcloud` is missing or not signed in, FireCraft MUST show the exact command for the user to run in their own terminal. FireCraft never starts a sign-in on the user's behalf. | M1 | UI |
| CON-023 | Requests made with user credentials MUST carry the `x-goog-user-project` header (KC-008). It defaults to the connection's project and can be changed per connection. A quota-project failure MUST be explained with the fix. | M1 | U, C |
| CON-024 | With user credentials FireCraft MUST list the Firebase projects the account can reach (KC-010), with search and paging, and let the user add any number of them as connections. | M1 | C, UI |
| CON-025 | Reading the Application Default Credentials file directly instead of running `gcloud` MAY be offered once its format is verified (KC-007a). Even then the refresh token is never copied into FireCraft's store. | Later | U, R |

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

## 6. Emulators

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-030 | FireCraft MUST find running emulators by asking the Emulator Hub on the loopback address at its default port (KC-018) and, on desktop, by reading the hub locator files (KC-019). Discovery runs when the user opens **Add connection** or asks for it, not continuously. | M1 | C, E |
| CON-031 | The user MUST be able to add an emulator by hand: a project ID and a host and port per service, prefilled with the default ports (KC-017). | M1 | UI |
| CON-032 | Requests to an emulator MUST use the emulator's admin token (KC-020) and MUST NOT carry any real credential. | M1 | U, C |
| CON-033 | An emulator connection MUST always be tagged Local, MUST NOT be re-taggable, and MUST NOT be able to reach a Google host (SEC-051, SEC-054). | M1 | U |
| CON-034 | The interface MUST show whether each emulator of a connection is currently running, re-check when the user returns to it, and explain how to start it when it is not. | M1 | UI |
| CON-035 | An emulator on a host other than loopback MUST be added explicitly, with a warning that the traffic is not encrypted (SEC-022). This is available on desktop only: the web build's security policy is fixed when it is built (SEC-070), and the web app says so. | M1 | UI, W |
| CON-036 | Where a real project is connected and an emulator for the same project ID is running, FireCraft SHOULD offer to pair them, enabling "copy to the emulator" (JOB-083). | M3 | UI |

## 7. Finding what is in a project

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-040 | Each service's resources MUST be discovered the first time the user opens that service for a connection, not when the connection is added: Firestore databases (KC-011), Realtime Database instances (KC-012), Storage buckets (KC-013). The connection records the project *number* as well as the project ID once it is known, because instance listing needs it (KC-012, CQ-5). | M2 | C |
| CON-041 | A failure to discover one service (disabled API, missing permission) MUST be shown in that service's place, with the cause, and MUST NOT affect the others. | M2 | C, UI |
| CON-042 | Where discovery is impossible or incomplete (an emulator without a listing API, a bucket not linked to Firebase, an instance in another region), the user MUST be able to add the resource by name or URL. Before it joins the connection's resource set (SEC-027), FireCraft MUST name the host or bucket, say that it may belong to another project, and ask for confirmation. | M2 | UI |
| CON-043 | The user guide MUST list, per feature, the IAM permissions it needs, and suggest a least-privilege custom role for read-only use. | M7 | R |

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
| `connections.set_credential` | local | call | — Supplies a missing credential or a new pasted token (CON-028, LOC-041) |
| `connections.update` | local | call | Restore previous settings |
| `connections.duplicate` | local | call | Remove the copy |
| `connections.arrange` | local | call | Restore the previous order and groups (CON-061) |
| `connections.remove` | local, confirm required | call | Not undoable: the credential is destroyed (SEC-007). The confirmation says so |
| `connections.test` | read | call | — |
| `projects.list` | read | call | — |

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

## 12. Later

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-080 | Desktop Google sign-in MUST use the authorization-code flow with PKCE and a loopback redirect (KC-004, SEC-012), keep the refresh token in the vault, and let the user supply their own OAuth client. | Later | U, E |
| CON-081 | Web Google sign-in MUST state that the session lasts about one hour and cannot be renewed without the user (KC-005), and MUST NOT load a script from another origin unless the user has chosen that method and been told (SEC-071). | Later | W, UI |
| CON-082 | One-click sign-in with a FireCraft-owned client MUST NOT ship until Google has verified the client for the scopes it requests (KC-006). | Later | R |
| CON-083 | Service account impersonation through `gcloud` MAY be offered for people who work with short-lived, impersonated credentials. | Later | E |

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| CQ-1 | Which scopes exactly does each service need at minimum, and which have read-only forms? A knowledge check per service before CON-013 is implemented. | M1 |
| CQ-2 | Does `gcloud auth application-default print-access-token` behave the same for a user ADC and a service-account ADC, and what does it print on failure? | M1 |
| CQ-3 | Does each tier-1 browser let a page served over HTTPS call an emulator on `http://127.0.0.1` (KC-022)? | M1 |
| CQ-4 | OD-2: does the owner want to register and verify a FireCraft OAuth client? | Before Later work starts |
| CQ-5 | Knowledge check needed: which call returns a project's number for a service account connection that did not list projects, and with which scope. The Realtime Database probe of the connection test needs it. | M1 |
| CQ-6 | Knowledge check needed: which scopes `gcloud auth application-default login` grants by default, and whether the Realtime Database REST API accepts such a token in place of one with `firebase.database` (KC-060, KC-095). | M1 |
