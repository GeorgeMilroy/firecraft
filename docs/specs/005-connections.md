# 005 · Connections

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-20 |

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
| **Firebase CLI sign-in** | No | No | M1 | Not applicable | Not offered: no command of the CLI prints a short-lived access token (KC-170). **Add connection** says so and offers the `gcloud` method and a service account key (CON-124) |
| **Temporary access token** | Yes | Yes | M1 | About 1 hour; the user supplies the next one | The user pastes a token they obtained themselves; nothing is stored (CON-026) |
| **Emulator** | Yes | Loopback | M1 | Not applicable | Always tagged Local |
| **Google sign-in with your own OAuth client** | Yes | Limited | M1 on desktop; M11 on the web | Renewed without the user on desktop, until Google ends the grant (CON-130); one hour on the web | The user creates an OAuth client once in a Google Cloud project of their own, which needs no review by Google (KC-377), and gives FireCraft the file the console offers (CON-129). The web has no way to renew (KC-005) |
| **Google sign-in, one click** | Yes | Limited | Not before OD-2 is decided and Google has verified the client (CON-082); M11 at the earliest on the web | As above | Needs an OAuth client that FireCraft's owner registers and Google verifies (KC-006, KC-379). Google's terms on credentials in open source (KC-381) and its rule on the sign-in button (KC-383) are part of OD-2 |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-001 | **Add connection** MUST offer every method available on the current platform, say in one sentence what each needs, and explain why an unavailable method is unavailable (PRD-003). A method that this platform will get in a later release is said to arrive later, not to be impossible. | M1 | UI |
| CON-002 | Adding a connection MUST end with a **test** that sends the probe listed below for each service and reports, per service, whether it is reachable and, if not, the error category and the missing permission or disabled API when the response names one. An emulator connection is probed by the requests of the emulator probe table, whose answers are recorded in KC-177, KC-311 and KC-312. All probes exist from M1, before the services' own screens do. | M1 | U, C, UI |
| CON-003 | A connection MUST NOT be saved until the user has chosen its environment tag, with no tag preselected for a real project (SEC-051). | M1 | UI, U |
| CON-107 | **Add connection** and the user guide MUST state that FireCraft acts with the IAM permissions of the connection's credential, so Security Rules do not apply to anything it reads or writes. | M1 | UI, R |
| CON-126 | When the user opens **Add connection**, and at first run, FireCraft MUST offer as suggestions the sign-ins it finds already on the device: `gcloud` Application Default Credentials, and a service account key file named by `GOOGLE_APPLICATION_CREDENTIALS`. These suggestions are desktop only. FireCraft only lists candidates: looking for them MUST NOT run any program, contact any host or read any file's contents. It finds `gcloud` by CON-125's search without running it, and checks by path only that the Application Default Credentials file exists (KC-007) and that the file `GOOGLE_APPLICATION_CREDENTIALS` names exists. `gcloud` is confirmed (SEC-126, SEC-118) and asked for a token (CON-021), and a key file is read, only after the user selects that suggestion; the account is then shown before the user confirms (CON-020). None is used until the user confirms it and chooses its environment tag (CON-003), and a key file found this way is imported under CON-010 and SEC-006. An end-to-end test MUST show that a first run with the stand-in `gcloud` (QA-057) records no start of it and no request to a host other than loopback, where discovery may run at start (CON-117). | M1 | U, UI, E, C |
| CON-127 | The connection screens MUST show a state of their own, with the reason and a next step, when: the project listing returns no project; discovery finds no emulator; the switcher holds only connections that need attention (CON-053); **Settings → Data** shows only empty record families; and the web app has been reloaded with connections whose credentials were kept for the session only (SEC-076). | M1 | UI, U |

The connection test sends one small request per service. The answers are used only to report
whether the service can be reached; they are not shown and not kept.

| Service | Probe | Notes |
| --- | --- | --- |
| Cloud Firestore | List databases (KC-011) | |
| Authentication | List users with a page size of one (KC-050) | |
| Cloud Storage | List the buckets linked to Firebase, one page (KC-013) | |
| Realtime Database | List instances, one page (KC-012) | Needs the project number, read with `projects.get` (KC-293, CON-040) |
| Emulator connection | One request per emulator of the connection, as listed in the emulator probe table of section 6 | |

## 4. Service account key

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-010 | The user MUST be able to add a service account key by choosing a file, dropping it on the window, or pasting its text. A file dropped on the desktop window is opened from the path the system hands over, through the same file port and under the same limits as a chosen file; in the browser a dropped file arrives as its bytes, which are read under the same limits. A key file larger than 64 KiB, or JSON nested deeper than 16, MUST be refused (SEC-061). Each refusal names exactly one of: too large; too deeply nested; not JSON; `type` is not `service_account`; `project_id`, `client_email` or `private_key` missing or empty; `private_key` is not a PKCS #8 PEM RSA key of 2048 to 8192 bits, the sizes the signer accepts (KC-326, KC-324). JSON in which an object names a member twice is not JSON for this purpose, and a required field whose value is not a string is missing. A validation error names the field, and the line and column where there is one, and MUST NOT quote the file's content. After a pasted key is accepted, FireCraft MUST warn that the key is still in the clipboard and its history, and offer to clear the clipboard (SEC-033). | M1 | U, UI, C |
| CON-011 | Tokens MUST be obtained with the JWT bearer grant at Google's token endpoint (KC-001). The endpoint is a constant in the application. The `token_uri` and any other URL inside the key file MUST be ignored. | M1 | U, C |
| CON-012 | The private key MUST be handed to the `Signer` port at import and never held by other code afterwards (SEC-003, SEC-005). The key file MUST be read into a buffer that erases itself and parsed so that `private_key` is taken directly into a buffer that erases itself; a pasted key's field is cleared, with its undo history, as soon as the key is imported or the dialog closes. On desktop the `Signer` MUST open the sealed key for each signature and drop it afterwards. Copies that the JSON parser and the toolkit's text field make internally are freed but cannot be erased, which spec 003 names among the risks that remain. | M1 | U, R, C, UI |
| CON-013 | For a service account, FireCraft MUST request a separate token per service with the scope listed for it in the table below (SEC-008), and the read-only scope for a read-only connection where the table lists one. | M1 | U, C |
| CON-014 | A key whose project differs from the project the user wants MUST be usable: the user can add further project IDs that the same service account can reach. | M1 | U, C, UI |
| CON-015 | When the token endpoint answers `invalid_grant` to a service account's signed assertion (KC-262, KC-269) on desktop and the device clock differs from the `Date` header of that answer (KC-270) by more than 5 minutes, FireCraft MUST say that the clock is the cause and show both times; otherwise the connection needs attention (CON-053). On the web, where a page cannot read that header (KC-299, KC-271), and on desktop when the answer carries none, FireCraft MUST say that the device clock or the key may be the cause, show the device's time, and put the connection in "needs attention". The answer's `error_description` MAY be shown as secondary text and MUST NOT be used to decide (ARC-051). This row does not apply to a Google sign-in, whose renewal carries no time (CON-130). | M1 | U, P, C |
| CON-100 | **Add connection** MUST explain in a few steps how to create a service account key and MUST offer to open the console page where keys are created for the project the user named (KC-184), in the system browser. | M1 | UI |
| CON-101 | The user MUST be able to replace the credential of an existing connection, for example after rotating a key, keeping its settings, tabs and saved queries. If the new credential's principal differs from the old one, FireCraft MUST name both and ask for confirmation. When only one of the two principals is known (CON-021, CON-029), FireCraft MUST name it, say that the other is not known, and ask for confirmation. Supplying the next token to a pasted-token connection (CON-028) is not a replacement and asks for nothing. | M1 | U, UI, C |

**Scopes.** The scope FireCraft asks for, per service and for the project and resource listings,
and whether the API offers a read-only scope. Where it offers none, a read-only connection is
enforced by the engine (SEC-050), not by the scope. With a `gcloud` sign-in or a pasted token
FireCraft asks for no scope: the token carries those of the user's sign-in, by default including
`cloud-platform` (KC-285), and read-only is enforced by the engine alone (SEC-008). With Google
sign-in FireCraft asks for the scopes of this table for the services the user chooses among those
that exist at the release, in one grant for the account (CON-105); that grant belongs to the account and not to a connection, so
there too read-only is enforced by the engine alone.

| Service or listing | Scope requested | Read-only scope | Source |
| --- | --- | --- | --- |
| Firebase projects: listing and `projects.get` | `firebase.readonly` | Yes: `firebase.readonly`, `cloud-platform.read-only` | KC-010, KC-293 |
| Cloud Firestore: databases and data | `datastore` | None; the engine enforces read-only | KC-011 |
| Authentication: `accounts:batchGet` and `accounts:query` | `firebase` | None; the engine enforces read-only. `accounts:lookup` does not accept `firebase` and is not used with this scope | KC-294 |
| Realtime Database: instance listing | `firebase.readonly` | Yes: `firebase.readonly`, `cloud-platform.read-only` | KC-296 |
| Realtime Database: data | `userinfo.email` and `firebase.database` | None documented; the engine enforces read-only | KC-060, KC-296 |
| Cloud Storage: buckets linked to Firebase | `firebase` | None listed | KC-013 |
| Cloud Storage: objects (JSON API) | `devstorage.read_write`; `devstorage.read_only` on a read-only connection | Yes: `devstorage.read_only` | KC-295 |

## 5. `gcloud` sign-in (desktop)

People who already use the Google Cloud CLI can connect without creating or storing any secret.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-020 | FireCraft MUST detect whether `gcloud` is installed (CON-125) and whether Application Default Credentials exist (KC-007), without running `gcloud` (CON-126). After the user has chosen the `gcloud` method, and before the connection is created, FireCraft MUST show which Google account the credentials belong to. The account is the one Google's token-information endpoint names for a token `gcloud` printed (CON-021); no `gcloud` command prints it (KC-289). | M1 | U, UI, C, E |
| CON-021 | Tokens MUST be obtained by running `gcloud auth application-default print-access-token` (KC-009, KC-281) through the `Process` port (SEC-011, SEC-126), and held in memory only. After `gcloud` prints a token, FireCraft MUST make one `POST` to `https://oauth2.googleapis.com/tokeninfo` with the token only in the `Authorization` header (SEC-024), a form content type and no body (KC-352, KC-353), and read the seconds left (`expires_in`) and the account's e-mail address (`email`) from the answer (KC-352, KC-287). When the call fails or the answer names no e-mail address (KC-288), the account is unknown. A connection may be created while the account is unknown: its principal is then "Unknown" and it is labelled so, its tokens are used, a token whose expiry was not learned is treated as expiring 45 minutes after it was printed, and the first e-mail address a later answer names becomes its principal only after the user confirms it. For a connection whose principal is known, a token whose account is unknown MUST NOT be used: the connection needs attention and says that the account could not be confirmed. When the e-mail address the answer names differs from the connection's principal, the token MUST NOT be used; the connection needs attention and names both accounts, as CON-101 does. The privacy statement names this call (SEC-093). | M1 | U, P, E, C |
| CON-022 | If `gcloud` is not found (CON-125) or prints no token, FireCraft MUST show the exact command for the user to run in their own terminal, chosen by exit status and the patterns recorded in KC-282, never by showing what `gcloud` wrote (SEC-121). The message names the command itself, for example `gcloud auth login`. FireCraft never starts a sign-in on the user's behalf. | M1 | U, P, UI, C |
| CON-023 | Requests made with user credentials MUST carry the `x-goog-user-project` header (KC-008). It defaults to the connection's project and can be changed per connection. A refusal on that project is recognised by the `ErrorInfo` reason `USER_PROJECT_DENIED` (KC-273), and the remedy shown names the role Service Usage Consumer (`roles/serviceusage.serviceUsageConsumer`), which grants the permission the header needs (KC-272). For a `gcloud` connection, whether the credentials are a user's is decided by the e-mail address the token-information answer names (CON-021): an address ending in `.gserviceaccount.com` is a service account, and the header is not sent. While the account is unknown (CON-021), the header is sent. A listing made before any project is chosen carries no such header (CON-024). For a Google sign-in connection the user MAY also choose to send none; FireCraft then reports the API and the project that a refusal names (CON-103), whichever project Google counted the request against. When a request of such a connection is refused with `USER_PROJECT_DENIED`, FireCraft offers first to send no header for that connection, and only then names the role. | M1 | U, C |
| CON-024 | With user credentials FireCraft MUST list the Firebase projects the account can reach (KC-010), with search and paging, and let the user add any number of them as connections. It follows the listing's page token until there is none, shows a project's display name, ID and state, and reads no other member of the answer (KC-391). A listing made before any project is chosen carries no `x-goog-user-project` header; when Google refuses it, CON-103 reports the API and the project the answer names, and the user can type a project ID (CON-102). The listing stops after 100 pages and says that it is incomplete. | M1 | C, UI, U, P |
| CON-025 | A service account key named by `GOOGLE_APPLICATION_CREDENTIALS` is offered under CON-126. A user Application Default Credentials file (`authorized_user`, KC-007a) MUST NOT be used without running `gcloud` unless the owner decides otherwise (OD-13), because refreshing it uses `gcloud`'s OAuth client, which ADR-0007 rejects; FireCraft runs `gcloud` instead (CON-021). | M11 | U, R |

### Temporary access token (desktop and web)

Anyone who can obtain an OAuth access token for their Google account can use it directly, for about
an hour, without creating a service account key. It is the way to use the web app in an
organization that does not allow such keys.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-026 | The user MUST be able to connect by pasting an OAuth access token they obtained themselves, for example from `gcloud auth application-default print-access-token` (KC-009), together with the project ID. This MUST work on desktop and on the web. | M1 | U, UI, W, P, E |
| CON-027 | A pasted token MUST be held in memory only (SEC-005). It MUST NOT be written to the store, to logs or to a settings export. The connection's settings are saved; the token is asked for again when it is missing or no longer accepted. | M1 | U, C, R, UI |
| CON-028 | FireCraft MUST NOT send a pasted token anywhere to inspect it. It learns that the token is no longer accepted from the service's answer (CON-052), then puts the connection into the "needs attention" state and asks for a new token, keeping the connection's tabs and the checkpoints of its jobs. | M1 | U, E, UI |
| CON-029 | A pasted token MUST be treated as a user credential: CON-023 applies to it, and its scopes are whatever the user's sign-in granted, so a read-only connection is enforced by the engine alone and says so (SEC-008). The principal of a pasted-token connection is shown as "Unknown (pasted token)" unless the user types a label for it; CON-101 treats that principal as not known, whatever the label says, and CON-108 groups such connections under "Pasted tokens". In the connection test, for a pasted or a `gcloud` token, the Realtime Database result reports the instance listing and says that reading data with this token is not known until KC-095 is settled, never that it is denied. | M1 | U, C, UI |
| CON-125 | FireCraft MUST look for `gcloud` by searching `PATH` for `gcloud.cmd` on Windows (KC-088) and for `gcloud` elsewhere, skipping empty and relative entries of `PATH` and every entry that SEC-126 refuses as not on a local drive (`\\server\share`, `\\?\` and `\\.\` forms, and elsewhere a path that begins with `//`). Such an entry is skipped before anything is asked about it, so that looking for `gcloud` contacts no host (CON-126), and it never hides a later entry. On Windows a drive letter is taken by its text: an entry on a mapped network drive is still asked whether it holds `gcloud.cmd`, which reaches the share, and a location found there is examined as SEC-126 says before it can be confirmed. On macOS, where an app started from Finder, the Dock or `open` does not get the `PATH` of the user's shell (KC-356), it MUST also look in the Homebrew locations `/opt/homebrew/bin` and `/opt/homebrew/share/google-cloud-sdk/bin` (KC-347), `/usr/local/bin` and `/usr/local/share/google-cloud-sdk/bin` (KC-355), and in `~/google-cloud-sdk/bin` (KC-348). Otherwise the user MUST be able to choose its location by hand. Detection never depends on a fixed Windows install folder (KC-349) or on message text. A location, found or chosen, is confirmed as SEC-126, SEC-117 and SEC-118 say before it is used, and the confirmed location is remembered (SEC-011). The confirmed location is device-local: it is never written to a settings export, and an import never sets it. | M1 | U, P, UI, C, E |

## 6. Emulators

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-030 | FireCraft MUST find running emulators by asking the Emulator Hub on the loopback address at its default port (KC-018) and, on desktop, by reading the hub locator files (KC-019). A locator file is used only when the hub at one of its `origins` answers `GET /` with the file's `pid`, because a file can outlive its hub (KC-309, KC-310). Every discovery request carries the destination class emulator (SEC-054). A host named in a hub answer, a locator file or an Emulator UI answer is used only when it is a loopback address or, on desktop, an emulator host the user already added; discovery never adds a host. On desktop, discovery runs when the user opens the emulators method of **Add connection**, when the user asks for it, and once at start when CON-117 is on; never continuously. On the web, discovery MUST NOT run at start. It runs only when the user opens that method or asks for it, and the web app says beforehand that the browser may ask for permission to reach devices on the local network (KC-302, KC-304). Requests to loopback are made with the fetch option `targetAddressSpace: 'loopback'` for the browsers that need it (KC-303). In a browser that cannot reach loopback from an HTTPS page, which the register names Safari (KC-305), the web app says so and offers the desktop app. What each browser does with a loopback request from the HTTPS-hosted web build is KC-306. The hub, the Emulator UI and the Realtime Database emulator do not grant the private network on a preflight (KC-022, KC-318); in a browser that requires that grant, the web app says that it cannot reach them from this page and offers the desktop app. | M1 | U, C, E, W, UI |
| CON-031 | The user MUST be able to add an emulator by hand: a project ID and a host and port per service, prefilled with the default ports (KC-017). | M1 | UI |
| CON-032 | Requests to an emulator MUST use the emulator's admin token (KC-020 for the database emulators, KC-315 for Authentication, KC-020a for Storage) and MUST NOT carry any real credential, which the Authentication emulator would write to its log (KC-316). | M1 | U, C |
| CON-033 | An emulator connection MUST always be tagged Local, MUST NOT be re-taggable, and MUST NOT be able to reach a Google host (SEC-051, SEC-054). | M1 | U |
| CON-034 | The interface MUST show whether each emulator of a connection is currently running, re-check when the user returns to it, and explain how to start it when it is not. | M1 | UI |
| CON-035 | An emulator on a host other than loopback MUST be added explicitly, with a warning that the traffic is not encrypted (SEC-022). This is available on desktop only: the web build's security policy is fixed when it is built (SEC-070), and the web app says so. | M1 | UI, W |
| CON-036 | Where a real project is connected and an emulator for the same project ID is running, FireCraft MUST offer to pair them, enabling "copy to the emulator" (JOB-083). | M3 | UI |
| CON-117 | On desktop, a setting **Find emulators at start**, on by default, MUST run emulator discovery (CON-030) once when the app starts, on loopback only, and list what it finds without adding any connection. The web app has no such setting and never discovers at start (CON-030). | M1 | U, E |
| CON-118 | The Emulator Hub port and the Emulator UI port used for discovery MUST be settings, defaulting to the ports in KC-017. | M1 | U, UI |
| CON-119 | When no Emulator Hub answers, discovery MUST send each service's probe from the emulator probe table below to that service's default port on loopback (KC-017), and offer only the ports whose answer identifies the expected emulator (KC-177, KC-311, KC-312). | M1 | U, C, E |
| CON-120 | When an emulator is added by host and port, FireCraft MUST read the project ID from the Emulator UI's configuration at that host where it answers (KC-176), or, on desktop, from the name of a locator file whose hub answers as CON-030 requires (KC-019), and otherwise ask the user for it. When the user gives a project ID that differs from the one found, the connection is not saved and FireCraft says which project the emulators run for. The hub's own answers carry no project ID (KC-310). | M1 | U, C, UI |
| CON-121 | An emulator host MUST accept a host name, an IPv4 address or an IPv6 address in brackets, so that emulators on another machine or in a container can be reached (CON-035). | M1 | U, P |
| CON-122 | An emulator address MAY use `https`, for an emulator behind a TLS proxy; the certificate MUST then be validated as in SEC-021, with no exception for the emulator. This is desktop only, like CON-035. | M1 | U, UI |
| CON-123 | Emulators found by discovery but not saved MUST leave the list when a discovery run or a re-check (CON-034) finds them not answering, and return when a later one finds them answering; FireCraft does not poll for them (CON-030). A saved emulator connection MUST stay, be marked stopped (CON-034) and work again without user action once its emulator answers. A saved address is the same emulator as a found one when the scheme, the port and the host are equal, where the host `localhost` equals either loopback address. | M1 | U, E, UI |
| CON-128 | FireCraft MUST NOT call these emulator-only endpoints at all (KC-021): on the hub `POST /_admin/export`, `PUT /functions/disableBackgroundTriggers`, `PUT /functions/enableBackgroundTriggers` and `POST /dataconnect/clearData` (KC-317); on the Firestore emulator `DELETE /emulator/v1/projects/{p}/databases/(default)/documents`, `POST /emulator/v1/projects/{p}:export` and `PUT /emulator/v1/projects/{p}:securityRules`; on the Authentication emulator `DELETE /emulator/v1/projects/{p}/accounts`, `DELETE /emulator/v1/projects/{p}/tenants/{t}/accounts`, `PATCH /emulator/v1/projects/{p}/config`, and the `oobCodes` and `verificationCodes` listings, which return codes; on the Storage emulator `POST /internal/reset`, `POST /internal/export` and `PUT /internal/setRules`. Discovery and the connection test MUST, in addition, send only the requests of the emulator probe table below: never `GET /emulator/v1/projects/{p}/config` to the Authentication emulator (KC-314), a request that names a Storage bucket (KC-313), a write to the Realtime Database emulator, `PUT /.settings/rules.json`, `GET /.json?format=export`, or a request with an `ns` the user did not name (KC-319). | M1 | U, C |

**Emulator probes.** Discovery (CON-030, CON-119, CON-120) and the connection test of an emulator
connection (CON-002) send only the requests below, each to the port that the hub, the user or the
defaults of KC-017 and CON-118 give. A request MUST change nothing on the emulator. A probe names
only the connection's own Firestore database or `(default)` (KC-321) and only the connection's
Realtime Database namespace (KC-319), and never names a Storage bucket, because naming one creates
it (KC-312, KC-313).

| Target | Request | Answer that identifies it | Changes nothing |
| --- | --- | --- | --- |
| Emulator Hub | `GET /emulators`; `GET /` to check a locator file (CON-030) | An object keyed by emulator name, each entry with `name`, `host` and `port` (KC-018, KC-308); for `GET /`, `version`, `origins` and `pid` (KC-310) | Not among the hub's endpoints that change state (KC-021); the Firebase CLI uses `GET /` as its own status check (KC-310) |
| Emulator UI | `GET /api/config` | `projectId`, and the running emulators by name, each with `name`, `host`, `port` and `listen` (KC-176) | Yes: the handler builds its answer and changes nothing (KC-176) |
| Authentication | `GET /` | `{"authEmulator": {"ready": true, …}}` (KC-311) | Yes (KC-311) |
| Cloud Storage | `GET /v0`; in the connection test also `GET /b`, which lists buckets | `{"emulator": "storage"}` for `GET /v0`; `{"kind": "storage#buckets", …}` for `GET /b` (KC-312) | Yes (KC-312) |
| Cloud Firestore | `GET /` | Status 200 with the body `Ok` (KC-177) | Yes: the request names no project and no database (KC-177) |
| Realtime Database | `GET /`, without an `ns` | Status 400 with the text `Append .json to your URL to use the REST API.` (KC-177) | Yes: the request names no namespace, so it creates none (KC-177, KC-319) |

## 7. Finding what is in a project

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-040 | Each service's resources MUST be discovered the first time the user opens that service for a connection, not when the connection is added: Firestore databases (KC-011), Realtime Database instances (KC-012), Storage buckets (KC-013). The connection records the project *number* as well as the project ID once it is known, because instance listing needs it (KC-012). The number is read from the Firebase Management `projects.get` answer, with the read-only scope `firebase.readonly` (KC-293). | M2 | C |
| CON-041 | A failure to discover one service (disabled API, missing permission) MUST be shown in that service's place, with the cause, and MUST NOT affect the others. | M2 | C, UI |
| CON-042 | Where discovery is impossible or incomplete (an emulator without a listing API, a bucket not linked to Firebase, an instance in another region), the user MUST be able to add the resource by name or URL. Before it joins the connection's resource set (SEC-027), FireCraft MUST name the host or bucket, say that it may belong to another project, and ask for confirmation. | M2 | UI |
| CON-043 | The user guide MUST list, per feature, the IAM permissions it needs, and suggest a least-privilege custom role for read-only use. | M13 | R |
| CON-102 | With any credential, the user MUST be able to type a project ID by hand when project listing is refused or the project is not listed, including a Google Cloud project that is not a Firebase project. The connection test (CON-002) then checks it before it is saved. | M1 | UI, C |
| CON-103 | When a request or the connection test fails for a missing permission or a disabled API, FireCraft MUST branch on the error's `ErrorInfo` reason and metadata (KC-274): for `SERVICE_DISABLED` it names the service from the metadata and offers the enable link that the error carries (KC-182, KC-279), only when it is exactly `https://console.developers.google.com/apis/api/<service>/overview?project=<project>`, with the service the error names and the project it names, by ID or by number; any other link is dropped and the `gcloud` command alone is offered; a missing permission is read from `metadata.permission`, which `IAM_PERMISSION_DENIED` carries (KC-275) and Cloud Storage sends under the reason `forbidden` (KC-276). A missing scope (`ACCESS_TOKEN_SCOPE_INSUFFICIENT`) is not reported as a missing role (KC-277), and when the error names no permission FireCraft names the request instead. FireCraft MUST name the permission or API, the principal, the smallest predefined role that grants it (KC-173), the steps in the console, and a copyable `gcloud` command that would grant the role or enable the API. FireCraft MUST NOT run that command itself. | M1 | U, UI, P |
| CON-104 | A Firestore database ID, Realtime Database instance or bucket the user added by hand (FS-004, CON-042) MUST be saved with the connection, listed beside discovered ones with a mark saying it was added by hand, and removable. This applies to emulator connections as well. | M2 | U, UI |
| CON-110 | The user MUST be able to refresh the list of projects that a user credential can reach (CON-024) at any time. Projects that have disappeared are marked on their connections, never removed. | M1 | C, UI, U |
| CON-111 | The user MUST be able to refresh a connection's discovered resources (Firestore databases, Realtime Database instances, buckets) and its known collection names at any time. New ones appear at once; ones that have gone are marked, and their open tabs show the `NotFound` state. | M2 | C, UI |
| CON-114 | A **database picker** MUST be reachable beside the connection in the switcher and by shortcut. It lists the connection's Firestore databases with their edition, mode and location, and its Realtime Database instances once M6 exists, filters as the user types, and works fully by keyboard. | M2 | UI |
| CON-115 | A project with no Firestore database (KC-181) MUST be addable. Its Firestore view MUST say that no database exists and offer refresh, opening the console in the system browser, and creating a database once that command exists (M7). | M2 | UI, C |

## 8. Tokens

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-050 | Access tokens MUST be cached in memory per connection and scope set, and requested again five minutes before they expire, and on the first 401 (CON-052). The expiry of a token that `gcloud` printed is the one CON-021 establishes. A renewal that returns a token with less than the margin left is used until it expires or is refused; FireCraft runs `gcloud` for a connection at most once a minute, except after a 401 (CON-052). A request that needs a token within that minute waits for the minute to end when at most ten seconds of it remain, and is otherwise refused at once with the time after which to try again; cancelling the request ends the wait. FireCraft MUST NOT treat a token as usable for longer than twelve hours after it received it, whatever lifetime an answer names. | M1 | U, P, C |
| CON-051 | When several requests need a token at once, exactly one renewal MUST be performed and shared. After a renewal fails for a reason other than the credential being refused (CON-053), FireCraft MUST NOT start another for that connection and scope set for ten seconds, unless the user asks for one with a retry action or the connection test; a request that needs the token in that time fails with the same error. Only a test the user runs, from the interface or the CLI, ends the pause: a test asked by a script or an automation client waits as any request does. | M1 | U, P, C |
| CON-052 | When a request is rejected as unauthenticated, FireCraft MUST renew the token and retry once. A rejection forces at most one renewal a minute for a connection and scope set (CON-050), so that a token the service keeps rejecting cannot cause a loop of renewals. A second rejection is an `Auth` error that tells the user what to reconnect. | M1 | U, P, C |
| CON-053 | A credential that stops working (revoked key, deleted service account, signed-out `gcloud`) MUST put its connections into a visible "needs attention" state without losing their settings, saved queries or tabs. Every `invalid_grant` and `disabled_client` answer of the token endpoint (KC-263), other than a clock fault (CON-015), puts the connection in that state. | M1 | U, P, E, UI, C |
| CON-054 | Removing a connection MUST discard its cached tokens at once. Removing the last connection that uses a credential deletes the credential (SEC-007), except a Google sign-in, which stays until the user signs the account out (CON-132). Replacing a connection's credential (CON-101) ends its use of the old one: a service account key that no other connection uses is deleted in the same write that saves the new credential. | M1 | U, E, C |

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
| CON-061 | Connections MUST be groupable and reorderable by the user, and searchable by name, project ID and tag. Groups are one level deep; a connection is in at most one group. | M1 | U, UI |
| CON-062 | Duplicating a connection (for example to keep a read-only twin of a production connection) MUST be one action. A duplicate shares the original's credential (CON-054). | M1 | UI |
| CON-108 | The connection switcher MUST be able to group connections by credential, showing the principal as the group heading, as an alternative to the user's own groups (CON-061). | M1 | UI |
| CON-109 | The user MUST be able to remove a credential together with every connection that uses it in one confirmed action. The confirmation lists those connections and says the credential is destroyed (SEC-007). A pasted token that several connections hold (another project, a duplicate) is one credential: removing it removes every connection that holds it. | M1 | E, UI, C, U |
| CON-112 | Each connection MUST have an optional colour chosen from a fixed palette that meets the contrast rules of UX-064. The colour is shown in the switcher and on the connection's tabs beside the environment tag and never replaces it (SEC-051). The palette has eight colours, each a token of the design system (UX-062). | M1 | UI |
| CON-113 | The user MUST be able to assign a keyboard shortcut to a connection that opens it, with conflicts detected as in UX-143. | M11 | UI |
| CON-116 | Once pairing exists (CON-036), changing a tab's connection (UX-309) MUST offer the paired connection of the same project first, such as its paired emulator, keep the open path where it exists there, and announce the switch. | M3 | UI |

## 10. Commands

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `connections.list` | local | call | — |
| `connections.detect_gcloud` | local | call | — |
| `connections.add_service_account` | local | call | Remove the connection |
| `connections.add_gcloud` | local | call | Remove the connection. Examines the program found or the location typed and waits for the user to confirm its full path; nothing is run before (CON-020, SEC-126). `interactive_only` (ARC-039) |
| `connections.confirm_gcloud_location` | local, confirm required | call | Remove the connection. The confirmation is the program's full path (SEC-124). Runs `gcloud`, shows the account, and waits for the user to keep it; also confirms again a program that changed (SEC-126). `interactive_only` |
| `connections.answer_gcloud` | local | call | Remove the connection. Keeps the account `gcloud` showed, with a project and an environment tag, or declines it (CON-020, CON-003). `interactive_only` |
| `connections.confirm_principal` | local | call | — Records the address the user confirms for a connection whose account became known later (CON-021). `interactive_only` |
| `connections.add_access_token` | local | call | Remove the connection |
| `connections.add_emulator` | local | call | Remove the connection. Saves an emulator connection with an address per service, always tagged Local, and tests it; a stopped emulator is saved too (CON-031, CON-033, CON-120). `interactive_only` |
| `connections.add_project` | local | call | Remove the connection. Adds another project reached with a credential already held (CON-014) |
| `connections.discover_emulators` | read | call | — Finds the emulators that run (CON-030, CON-119), adds nothing and can be cancelled; asked at start, it runs only on desktop, on loopback, when the setting of CON-117 is on |
| `connections.set_credential` | local | call | — Supplies a missing credential, a new pasted token, or a replacement credential (CON-028, CON-101, LOC-041) |
| `connections.update` | local | call | Restore previous settings |
| `connections.duplicate` | local | call | Remove the copy |
| `connections.arrange` | local | call | Restore the previous order and groups (CON-061) |
| `connections.remove` | local, confirm required | call | Not undoable: the credential is destroyed with its last connection (SEC-007), except a Google sign-in, which stays until the account is signed out (CON-132). The confirmation says which |
| `connections.test` | read | call | — |
| `projects.list` | read | call | — Also the refresh of CON-110. Lists for a connection, for a signed-in Google account, or for the account a waiting `gcloud` decision shows |
| `connections.add_google` | local | call | Sign the account out. Opens Google's page in the system browser, waits on the loopback listener and, once the user has kept the account, saves it, or signs an account in again when it names one (CON-080, CON-130 to CON-132, CON-135, SEC-127). The account's projects are then added with `connections.add_project` |
| `connections.grant_scopes` | local | call | — Asks Google again for the scopes already granted and the ones the user adds, and replaces the refresh token (CON-105) |
| `connections.google_client.set` | local | call | Remove the client, while no credential uses it. Saves an OAuth client the user supplies (CON-129, CON-133) |
| `connections.google_client.remove` | local, confirm required | call | Not undoable: the client's secret is destroyed. Refused while a credential uses the client (CON-133) |
| `connections.google_client.list` | local | call | — The saved clients, never their secrets (CON-133) |
| `connections.google_client.check` | local | call | — Reads a client file or a typed client and answers its client ID with every refusal saving would give; saves and sends nothing (CON-129) |
| `connections.google_account.list` | local | call | — The signed-in accounts that Home shows (CON-132, UX-363) |
| `connections.answer_sign_in` | local | call | Sign the account out. Keeps or declines the account a sign-in returned, or, when another account answered than the one asked for, replaces the held one or keeps it (CON-132, CON-130). `interactive_only` |
| `connections.remove_credential` | local, confirm required | call | Not undoable: the credential is destroyed with every connection that uses it (CON-109). For a Google sign-in this is **Sign out**, and the grant is revoked (CON-106). The confirmation says so |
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
7. **Web session-only credential.** *Given* the web app and a key added with **Save on this
   device** off, *when* the tab is reloaded, *then* the connection is listed as needing its credential
   and nothing secret is found in IndexedDB. (SEC-076, LOC-014)
8. **Pasted token.** *Given* the web app, *when* the user adds a connection with a pasted token
   and the service later stops accepting it, *then* the connection asks for a new token, the open
   tab is kept, and the token is found neither in IndexedDB nor in the log. (CON-026 to CON-028)
9. **Google sign-in, end to end.** *Given* the desktop app, an OAuth client file of the
   `installed` kind and the stand-ins for Google's sign-in, *when* the user gives the file, chooses
   the services, signs in, keeps the account when asked, and selects two of the account's projects
   on Home, giving each a tag,
   *then* both are saved as connections whose principal is the account's address, the refresh token
   and the client secret are found only encrypted in the store, and the egress record shows requests only to
   `oauth2.googleapis.com`, `firebase.googleapis.com` and the hosts of the connection test. *When*
   the user then signs the account out, *then* the stand-in has received one revocation, and the
   account and both connections are gone. (CON-080, CON-129, CON-131, CON-132, CON-135, CON-024,
   CON-106, SEC-001, SEC-012, SEC-127, UX-363)
10. **Google sign-in that is refused or interrupted.** *Given* the same, *when* the user refuses
    on Google's page, or the page never comes back (the wait is driven by the test's clock), or
    the answer to the exchange lacks a refresh token, or the user declines to keep the account,
    *then* nothing is saved, the listener is closed, and **Add connection** says which happened;
    in the first two cases no code is exchanged. *When* a request with another `state` reaches
    the listener before Google's answer, *then* it gets the failure page and the sign-in goes
    on, and after the matching answer the account is signed in and **Add connection** says that
    one unexpected request arrived. (CON-080, CON-131, CON-132, SEC-127)
11. **A grant that Google ended.** *Given* a signed-in account with two connections, *when* a
    renewal is answered with `invalid_grant`, *then* both connections show "needs attention" with
    **Sign in again**, and after signing in again as the same account both work and keep their
    settings and tabs; signing in as another account, which the `sub` shows, is refused.
    (CON-130, CON-101)

## 12. Google sign-in and impersonation

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-080 | On desktop the user MUST be able to sign in with a Google account. FireCraft uses the authorization-code flow with PKCE and a loopback redirect (KC-004, KC-364, SEC-012, SEC-127), with an OAuth client the user supplies (CON-129). It opens Google's page in the system browser (SEC-011) and never shows it in a view of its own (KC-385): no library that renders web pages is among FireCraft's dependencies. The endpoints are constants in the application, and the request carries only parameters Google lists for installed apps (KC-360): the client, the redirect address, `response_type=code`, the scopes (`openid`, `email` and those of CON-105), the challenge, `state`, and, when the user signs in again or grants one more scope for an account FireCraft knows, `login_hint` with that account's `sub`. One sign-in waits at a time: starting another, or cancelling, closes the listener. When the browser cannot be opened FireCraft says so, closes the listener and does not show the address. When the user refuses, or nothing comes back within five minutes, or Google answers with an error, nothing is saved and **Add connection** says which of these happened, as far as Google tells FireCraft (KC-367). A decision that waits for the user says how long it waits, in whole minutes rounded up. From the redirect FireCraft uses `error` only to tell `access_denied` from other codes, and shows such a code cleaned as SEC-128 says; `error_description` and `error_uri` are never shown or opened. | M1 | U, E, R, C, UI |
| CON-081 | Web Google sign-in MUST state that the session lasts about one hour and cannot be renewed without the user (KC-005), and MUST NOT load a script from another origin (SEC-071): it sends the user to Google's sign-in page by redirect or popup and reads the result when the browser returns. | M11 | W, UI |
| CON-082 | One-click sign-in with a FireCraft-owned client MUST NOT ship until the owner has decided OD-2 and Google has verified the client for the scopes it requests (KC-006, KC-379). The ID and the secret of such a client MUST NOT be committed to the repository (KC-381, KC-382). | M11 | R |
| CON-083 | Service account impersonation MAY be offered for people who work with short-lived, impersonated credentials, in one of two ways that KC-202 must confirm first: as impersonation the user has set up in `gcloud` itself, so that `gcloud` prints the impersonated token; or by asking the IAM Credentials API for a short-lived token with the connection's own credential, the service account's address checked as an email address and sent only inside the request. FireCraft MUST NOT pass the service account's name or any other text supplied by the user to `gcloud` (SEC-011). | M11 | E |
| CON-105 | Google sign-in MUST ask only for the scopes of the services the user chooses (SEC-008, KC-384). The services offered are those whose probe (CON-002) or screen exists at the release: in M1 they need `firebase.readonly`, `datastore` and `firebase` (section 4), and no scope for Cloud Storage objects. Before the browser opens, FireCraft lists them, each with its scope by name and FireCraft's own one-line description of what it allows. A service whose screen exists at the release is selected to begin with; a service that only the connection test uses is not, with the note that it can be granted at any time (`connections.grant_scopes`). The scope that lists the account's projects is always asked for, and in M1, where no service has a screen yet, it is the only one asked for unless the user selects more. It MUST say there that the grant belongs to the account and not to a connection, and that a read-only connection is enforced by FireCraft and not by Google (SEC-008). Where a service has a read-only scope the user MAY choose it for the account. Google's page lets the user refuse any scope (KC-390), so FireCraft MUST read the scopes that were granted from the answer and never assume one. When `firebase.readonly` was not granted the account's projects are not listed: FireCraft says so and offers to type a project ID (CON-102) or to grant the scope. A service whose scope is missing shows that on its connections, and in the connection test as "not granted" and never as failing, with an action to grant it; FireCraft asks again only on that action. Google adds no scope to the grant of a desktop app (KC-174): granting one more means asking again for every scope already granted together with the new one. The `sub` of that answer MUST be the credential's, or the answer is refused as CON-130 says. The stored refresh token is then replaced by the new one; if the answer carries none, the stored one is kept and the scope is reported as not granted. | M1 | U, E, UI, P, C |
| CON-106 | Signing a Google account out (`connections.remove_credential`, CON-109) MUST revoke its refresh token at Google's revocation endpoint, sending the token in the request body (KC-175), before the credential is deleted from the vault. Revoking ends every sign-in of that account with any client of the same Google Cloud project, on any device (KC-388), and the confirmation says so. FireCraft MUST NOT revoke at any other time: not when a connection is removed, not when it replaces a refresh token to add a scope (CON-105), where the earlier token is only deleted, and not when the last renewal was answered `invalid_grant`, where it says instead that Google had already ended the grant. The revocation is given ten seconds, and the credential is deleted whatever happened. Any answer other than success, and no answer, is reported as a revocation that could not be confirmed (KC-389), with the page of the Google Account where the user removes the access by hand (KC-387). The confirmation also names the other credentials of the same account that FireCraft holds, and says that they end too if their client belongs to the same Google Cloud project. Clearing the Credentials family and **Erase all data** delete Google sign-ins without revoking them (LOC-002, SEC-092). | M1 | U, C, UI |
| CON-129 | The OAuth client for Google sign-in MUST be supplied by the user: as the file Google's console offers for download (KC-374, KC-394), chosen, dropped or pasted, or as a client ID and secret typed by hand. The limits of CON-010 apply to the file (SEC-061). FireCraft reads the client ID and the secret from the file's `installed` object, ignores every URL in the file as CON-011 does for a key file, and refuses every other shape with the reason, never quoting the file: a `web` client; a file whose `type` is `service_account`, with the offer to add it as a key (CON-010); and a client without a secret, which Google has not been seen to accept (KC-365). A client ID MUST consist of letters, digits, `-`, `_` and `.` and be at most 256 bytes; a secret MUST be printable ASCII without spaces and at most 256 bytes; both are percent-encoded wherever they are sent. Before a client is saved FireCraft shows its ID in full and says that a client should come from a Google Cloud project the user controls, because whoever controls that project controls the client. A secret is typed or pasted into a masked field, marked as a password for assistive technology, whose value is never shown. The secret is kept in the vault like a refresh token (SEC-001), although Google does not treat a desktop client's secret as one (KC-004); a pasted or typed secret is cleared from its field as CON-012 says, and the clipboard offer of CON-010 applies (SEC-033). A client is never written to a settings export: a connection imported from one needs its client and a sign-in again (LOC-041). | M1 | U, UI, E, P |
| CON-130 | A Google sign-in whose renewal Google refuses MUST put its connections into the "needs attention" state (CON-053) with **Sign in again** as the action, keeping the connections, their settings, tabs and saved queries. `invalid_grant` means that the grant has ended: the user removed the access, the token went unused for six months, the account passed the limit of grants for this client, a client in "Testing" reached its seven days, or an administrator's session length ran out (KC-368 to KC-372). The state names a cause only where a documented field names it: the `error_subtype` `invalid_rapt` means that the organization requires a new sign-in. `invalid_client` and `unauthorized_client` mean that Google refused the client (KC-268), and the state offers supplying it again (CON-133). Any other error code in a refusal is shown as that code. A failure that is not a refusal is an ordinary error that may be tried again (CON-051). CON-015 does not apply. The text of `error_description` MUST NOT be used to decide (ARC-051). Signing in again as another account than the credential's, compared by `sub`, is refused, and both addresses are named (CON-101). | M1 | U, E, UI, P, C |
| CON-131 | The exchange and every renewal are `POST` requests to the token endpoint with a form-encoded body (KC-365) that carries the code, the verifier, the refresh token and the client secret; none of them is ever placed in a URL or a header (SEC-024). The answer to the exchange MUST carry a refresh token, an access token of the type `Bearer`, and an ID token whose payload names a `sub` of 1 to 255 printable ASCII characters without a space (KC-375); otherwise it is refused, nothing is saved, the access token is dropped, and **Add connection** says which part was missing (KC-366). A `refresh_token` that is present, not empty and not of a refresh token's shape makes the answer malformed, for a first sign-in and for one more scope alike; it is not read as a missing one. An empty or `null` `refresh_token` is read as none. Where the refresh token is missing it says that Google may be keeping an earlier grant, and that removing FireCraft's access in the Google Account (KC-387) and signing in again gives a new one. The account is identified by `sub` and shown by `email`, which can change (KC-375). The payload is read from the answer under the limits of SEC-061 and its signature is not checked, which KC-375 allows for a token received directly from Google, and these two values are used for nothing but naming and recognising the account. Nothing more is sent anywhere to learn who signed in. | M1 | U, E, P, C, UI |
| CON-132 | A signed-in Google account MUST be shown on Home (UX-363) from the moment the user keeps it until the user signs it out, whether or not a project of it has been added, with its address, the name of its client and **Sign out**. When a sign-in ends with an account FireCraft does not hold yet, FireCraft MUST show its address and the client's name and ask the user whether to keep it, before anything is listed or saved; if the user declines, the refresh token is deleted without revoking, because revoking would end the account's other grants to the same Google Cloud project (KC-388), and FireCraft names the page where the access can be removed (KC-387). Several accounts can be signed in at once (CON-108). After signing in, FireCraft lists the account's Firebase projects (CON-024), and the user adds any number of them, each as a connection that uses the account's credential (CON-014) and gets its own environment tag (CON-003). Removing a connection of the account, the last one included, does not sign the account out; only **Sign out** deletes its credential (CON-106, SEC-007). | M1 | UI, E, U, C |
| CON-133 | FireCraft MAY hold several OAuth clients, each with a name the user gives it. Each credential records the client it was issued to and always renews and revokes with that client. A client MUST NOT be replaced or removed while a credential uses it: FireCraft names the accounts that do, and the user signs them out first (CON-106). Supplying the same client again (the same client ID, with a new secret or name), after Google refused it or its record was lost, is not a replacement: the accounts keep their grant and renew with the new secret. A client whose record cannot be read is supplied again only after the user deleted that record (LOC-015). When more than one client is saved, signing in asks which to use and shows each one's name and the start of its ID, up to the first `.`, which is the part that differs between clients. | M1 | U, UI |
| CON-134 | **Add connection** MUST explain in a few steps how to create an OAuth client and offer to open, in the system browser (SEC-011), the console pages Google names for it (KC-392). It MUST say: that a client in Google's "Personal mode" needs no review and shows no warning but admits only the Google account that created it, so that each further account needs a client of its own (KC-377); that a client of an app in "Testing" warns before consent and makes the user sign in again every seven days (KC-371, KC-378); and that the Firebase Management API, and the API of each service the user chooses, may have to be enabled in a project that Google's answer then names (CON-103). It MUST also say that FireCraft has no client of its own, so that a consent page naming FireCraft shows a client that someone created. | M1 | UI |
| CON-135 | The refresh token of a Google sign-in MUST be kept in the vault and nowhere else (SEC-001), one for each account and client (KC-370), with the client it was issued to, the `sub`, the address and the scopes granted (spec 004, Credentials). It and the client secret are opened from the vault for each request that needs them and dropped when it has been sent (SEC-005), as the `Signer` does for a key (CON-012). Access tokens are obtained from it as CON-050 to CON-052 say and are never stored. A renewal answer that carries a refresh token replaces the stored one before the access token is used; a renewal answer whose `refresh_token` is present, not empty and not of a refresh token's shape is not used: its access token is dropped and the renewal fails as an ordinary error that may be tried again (CON-051), the stored grant unchanged; the write is conditional on the stored credential still being the one the renewal read, so that a renewal that ends after the connection was removed or the account signed out writes nothing, and its access token is dropped. A sign-in whose `sub` and client are those of a credential FireCraft already holds does not make a second credential. When the new grant covers every scope that credential has, it replaces the credential's refresh token and scopes, as CON-105 does, and keeps its connections. When it does not, FireCraft says that the account is already signed in, names the services that would lose their scope, and asks whether to replace the grant or to keep the one it has; keeping it deletes the new refresh token without revoking (KC-388). **Sign in again** and **Grant access** start with the services of the credential's scopes selected (CON-105). | M1 | U, P, E, C |

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| CQ-1 | Answered 2026-12-20: the scope of each service and listing, and which have a read-only form, are in the scope table of section 4 (KC-010, KC-011, KC-013, KC-060, KC-293, KC-294, KC-295, KC-296). | M1 |
| CQ-2 | Does `gcloud auth application-default print-access-token` behave the same for a user ADC and a service-account ADC, and what does it print on failure? Settled in M1 by KC-282 and KC-283; FireCraft does not depend on the first part, because it asks tokeninfo for each printed token (CON-021). | M1 |
| CQ-3 | Does each tier-1 browser let a page served over HTTPS call an emulator on `http://127.0.0.1`? Partly answered by KC-301 to KC-305. KC-318 settles what the emulators answer: the Firestore, Authentication and Storage emulators grant the private network on a preflight; the hub, the Emulator UI and the Realtime Database emulator do not (KC-022, KC-318). What a browser does with that remains with KC-305 and KC-306, settled in M1; until then the web app says when it cannot reach an emulator and offers the desktop app (CON-030). | M1 |
| CQ-4 | OD-2: does the owner want to register and verify a FireCraft OAuth client, given Google's terms on credentials in open source (KC-381) and its rule on the sign-in button (KC-383)? Sign-in with a client the user supplies does not wait for the answer (CON-080). | M11 |
| CQ-5 | Answered 2026-12-20: Firebase Management `projects.get` returns `projectNumber` and accepts `firebase.readonly` (KC-293); CON-040 uses it. | M1 |
| CQ-6 | Which scopes `gcloud auth application-default login` grants by default is answered (KC-285). Whether the Realtime Database REST API accepts such a token in place of one with `firebase.database` (KC-060) is settled in M1 by KC-095; until then the connection test reports Realtime Database data as "not known" (CON-029). | M1 |

## 14. Firebase CLI sign-in

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| CON-124 | FireCraft does not use the Firebase CLI's sign-in: no command of the CLI prints a short-lived access token (KC-170), and FireCraft MUST NOT read the CLI's files, run its commands or reuse its OAuth client or refresh token (ADR-0007). **Add connection** says so in one sentence and offers the `gcloud` method and a service account key. Decision needed: drafted as not offered, because the `gcloud` method serves the same users (OD-15). | M1 | UI, R |
