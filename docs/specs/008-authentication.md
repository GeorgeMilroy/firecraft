# 008 · Authentication

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

Firebase Authentication holds a project's user accounts. This document defines how FireCraft lists,
finds, inspects, creates, edits, disables and deletes users, and how it moves them in and out of
files. It builds on the jobs, formats, activity log and undo of [Data jobs](011-data-jobs.md), the
shared table and JSON views of [App shell](006-app-shell-design-system.md#8-shared-data-views), and
the safety policy of [Security and privacy](003-security-privacy.md#7-protecting-the-users-data-from-mistakes),
and adds only what is specific to Authentication.

User records are personal data. Three rules follow and apply to every section below:

- A user record is held in memory only. It is written to the local store only as an activity-log
  before-image (SEC-091) and leaves the device only in a file the user exports.
- A user's photo URL, and any URL in a provider's data, is shown as text and never fetched on its
  own (SEC-031).
- A password is write-only. FireCraft can set a new one; it never displays one, and no command can
  bring back a previous password.

The server API differs from Firestore in ways the interface must not hide: a listing page holds at
most 1000 users (KC-050), lookups match exact values only (KC-051, KC-052), and a total count is
available only through the count-only query of KC-150, once verified.

## 2. Scope by milestone

| Milestone | Included |
| --- | --- |
| M4 | User table with paging; exact lookup by user ID, email, phone and federated ID; local filter over loaded users; user inspector; create, edit, set password, remove attribute, unlink provider, custom claims, revoke sessions, disable, enable, delete; bulk actions; export to CSV and JSON Lines; import without passwords; activity log and undo for every write; link provider; copy actions; password generator; JSON and YAML user files; column mapping on import |
| M10 | Multi-tenancy; viewing sign-in provider configuration; import with password hashes; transfer between projects with password hashes; second-factor management; custom tokens, ID tokens and action links |
| Later | Server-side sort |

## 3. Listing users

The **Users** tab is the default view of the Authentication service. It uses the shared table
(UX-100 to UX-108).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-001 | The user table MUST offer these columns: user ID, email, phone, display name, photo URL, providers, created, last sign-in, disabled, email verified, has custom claims, has second factors. The column chooser (UX-101) lists all of them; user ID is pinned. A column whose value the listing does not return is shown as unavailable, never as empty. | M4 | UI |
| AU-002 | The table MUST load users one page at a time with the listing call (KC-050). The page size is chosen by the user from 1 to 1000, default 100, and a **Load more** action fetches the next page. | M4 | C, UI |
| AU-003 | The table footer MUST state the number of users loaded and whether more exist ("300 loaded · more available" or "All 1,204 users loaded"). FireCraft MUST NOT show an estimated or assumed total; a total counted by the server is shown only under AU-202. | M4 | UI |
| AU-004 | Sorting by a column header MUST sort only the loaded users and say so in the header and footer while more users exist (UX-103). | M4 | UI |
| AU-005 | **Load all users** MUST be a separate, explicit action that runs as a job (JOB-001). Its confirmation states that it reads every account in pages of 1000, that the count is unknown until it finishes, and that all loaded records are held in memory. | M4 | UI, E |
| AU-006 | The loaded users of one tab MUST be held in memory only and released when the tab closes or the connection changes. Reopening the tab lists again. | M4 | U, R |
| AU-007 | A **Refresh** action MUST discard the loaded users and list again from the first page, keeping the column layout and the filter text. | M4 | UI |
| AU-008 | Avatars MUST NOT be shown in the table. The photo URL is a text column (SEC-031). | M4 | UI, R |
| AU-200 | Besides the columns of AU-001, the column chooser MUST offer password set (yes or no only, never the hash), password updated, last active (last token refresh) and sessions valid since, each shown as unavailable when the listing does not return it (AQ-1). | M4 | UI |
| AU-201 | The user table MUST offer **Restore default columns**, and SHOULD offer to apply the current column layout to every connection instead of the per-connection layout of UX-101. The user ID column stays first in every layout. | M4 | UI |
| AU-202 | When KC-150 confirms a count-only query, the footer SHOULD show the total number of accounts in the project or tenant, labeled as counted by the server with the time of the count, and refreshed only on request. Without it, AU-003 applies unchanged. | M4 | C, UI |
| AU-203 | The user SHOULD be able to filter the loaded users by provider, email verified, disabled, has custom claims, and created or last sign-in date ranges, combined with AND, labeled as covering loaded users only (UX-108). | M4 | UI |
| AU-204 | The user SHOULD be able to save a filter of AU-203 under a name per connection and apply it again from the filter menu and the command palette (UX-025). | M4 | UI |

## 4. Finding a user

One search box serves both server lookup and the local filter, and says which one it is doing.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-020 | The search box MUST classify its input as an email (it contains `@`), a phone number (it begins with `+` followed by digits, E.164 per KC-051) or otherwise a user ID, show the classification as a chip, and let the user change it before searching. | M4 | U, UI |
| AU-021 | Pressing Enter MUST perform an exact server lookup by the classified kind (KC-051) and open the user in the inspector, or report that no user has that exact value. The result states "exact match". | M4 | C, UI |
| AU-022 | A phone number entered in a common local format MUST NOT be converted silently. FireCraft MAY suggest an E.164 form, applied only when the user accepts it. | M4 | U, UI |
| AU-023 | Lookup by federated ID MUST be offered as an explicit choice that takes a provider ID and the user's identifier at that provider (KC-051). | M4 | C, UI |
| AU-024 | Typing without pressing Enter MUST filter the loaded users by substring across the visible text columns, labeled "Filtering N loaded users. The server cannot search by part of a value." (UX-108). When more users exist the label offers Load all users (AU-005). | M4 | UI |
| AU-025 | **Look up a list** MUST accept pasted text with one value per line or separated by commas, classify each value as in AU-020, look them up in batches of at most 100 identifiers per call (KC-051), and show found users in a result table with a separate list of values not found. | M4 | C, E |
| AU-026 | Server lookups MUST be case-insensitive for email as the server defines it (KC-052) and MUST NOT be emulated locally with a substring match. | M4 | C |
| AU-205 | The search MUST accept several conditions, each of kind user ID, email, phone or provider plus provider user ID, combined with OR and sent as one lookup call (KC-051) or as batches of AU-025. The result states "matches any condition" and lists the conditions that matched no user. | M4 | C, UI |
| AU-206 | Clearing the search box, by its clear button or by Escape, MUST return the table to the listing with the users already loaded, without listing again. | M4 | UI |

## 5. User detail

Selecting a user opens it in the inspector; opening it in a tab gives the same content full width.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-030 | The inspector MUST show every field the API returns for the user, grouped as identity (user ID, email, email verified, phone, display name, photo URL), status (disabled), timestamps (created, last sign-in, sessions valid since, when returned), providers, second factors and custom claims. | M4 | UI |
| AU-031 | Each linked provider MUST be shown as its own block with the provider ID and the identifier, email, display name, phone and photo URL recorded for that provider, when present. | M4 | UI |
| AU-032 | Second factors MUST be listed read-only with their kind, display name, enrollment time and a masked hint where the API returns one. | M4 | UI |
| AU-033 | Custom claims MUST be shown in the JSON view (UX-111) with the number of bytes used of the 1000-byte limit (KC-053). | M4 | UI |
| AU-034 | A **Raw** view MUST show the record exactly as received, in the JSON view. Fields that hold password hashes or salts MUST be masked in it unless the user reveals them per field. | M4 | UI, R |
| AU-035 | Timestamps MUST be shown in the user's chosen time zone with the UTC value on hover or focus. | M4 | UI |
| AU-036 | URLs in the record, the photo URL included, MUST be inert text with an explicit "Open" action that follows SEC-032. FireCraft never fetches them (SEC-031). | M4 | UI, U |
| AU-207 | The user MUST be able to copy a user's ID, email, any single field value, and the whole record as JSON. The JSON copy leaves out password hashes and salts unless the user revealed them (AU-034), and the clipboard is written only on that action (SEC-033). | M4 | U, UI |

## 6. Creating and editing

All edits use the update call (KC-053); creation uses the create call, whose path is to be confirmed
(see open questions). The Identity Toolkit API offers no documented precondition for updates in the
knowledge register, so FireCraft checks for intervening changes itself, as stated in AU-050.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-040 | **Create user** MUST accept an optional custom user ID, email, phone, display name, photo URL, password, email-verified flag and disabled flag, and MUST validate locally before sending: the phone is E.164 (KC-051) and the password has at least 6 characters (KC-053). | M4 | U, C, UI |
| AU-041 | The inspector MUST allow editing email, phone, display name, photo URL, the email-verified flag and the disabled flag, saving only the fields the user changed. | M4 | C, UI |
| AU-042 | **Set password** MUST take a new password in a masked field with a reveal toggle, validate its length (KC-053), and never prefill, log, copy or display a stored password. The confirmation states that the previous password cannot be restored. | M4 | U, UI, R |
| AU-043 | **Remove attribute** MUST clear a chosen attribute (KC-053 `deleteAttribute`) as a distinct action from setting it to an empty value. | M4 | C, UI |
| AU-044 | **Unlink provider** MUST remove one linked provider (KC-053 `deleteProvider`) after a confirmation that names the provider and warns when it is the user's only way to sign in. | M4 | C, UI |
| AU-045 | The custom-claims editor MUST accept only a JSON object, validate as the user types (UX-112), show the bytes used out of 1000 as measured on the compact serialization FireCraft sends, and refuse to save above the limit (KC-053, ARC-054). | M4 | U, P, UI |
| AU-046 | **Revoke sessions** MUST set the user's sessions-valid-since time to now (KC-053 `validSince`) after a confirmation stating that existing refresh tokens stop working and that this cannot be undone. | M4 | C, UI |
| AU-047 | **Delete user** MUST be a `destructive` command. When the user is enabled the confirmation states it; when it is disabled it says so too. | M4 | C, UI |
| AU-048 | Every create, edit and delete MUST pass the safety policy (ARC-033): rejected on a read-only connection (SEC-050), the confirmations of SEC-052 (naming the user for a single delete, typing the project ID for a bulk delete on Production), and an activity-log entry before the first request (SEC-055). | M4 | U, E |
| AU-049 | An edit MUST send only the changed fields and MUST NOT send claims, password or provider changes that the user did not make. | M4 | C |
| AU-050 | Before saving an edit, FireCraft MUST re-read the user and compare the fields being changed with the values it showed. If any differ, it shows both versions (UX-114) and the user chooses, as SEC-057 requires. The interface states that this check narrows but does not close the window for a concurrent change. | M4 | C, UI |
| AU-208 | **Create user** and **Set password** MUST offer to generate a password locally from a cryptographically secure source, with a length the user chooses (default 20). The generated password appears once in the masked field with the reveal toggle and an explicit copy action, and is never stored or logged. | M4 | U, UI, R |
| AU-209 | **Create user** MUST also accept custom claims and linked providers. When they are given, FireCraft creates the user with the bulk import call for one record (KC-055, KC-156), but first MUST look up the user ID, email and phone number given (KC-051) and refuse the creation with a `Conflict` if any of them belongs to an existing account, so that the import call cannot replace an existing user (AQ-10). If KC-156 does not hold, it creates then updates, and states that the second step can fail on its own. | M4 | C, UI |
| AU-210 | **Link provider** MUST add a linked provider to a user from a provider ID, the user's identifier at that provider and optional email, display name, photo URL and phone (KC-156). It is a `write` command, undone by unlinking if the provider is unchanged. | M4 | C, UI |
| AU-211 | The custom-claims editor MUST offer a form of typed rows (string, number, boolean, object, array, null) with nesting, kept in step with the JSON editor of AU-045. It MUST mark the reserved claim names of KC-157 and refuse to save them. | M4 | U, UI |
| AU-212 | When the server refuses an edit because the email, phone number or provider identifier belongs to another account, FireCraft MUST report a `Conflict` (ARC-050) that names the field, and MUST state that no part of the edit was applied. | M4 | C, UI |

## 7. Bulk actions

Bulk actions apply to a selection or to all loaded users (UX-104); "all users in the project"
requires Load all users first (AU-005). They run as jobs (JOB-001) and preview per JOB-091.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-060 | The user MUST be able to disable, enable, delete, set one claim, remove one claim and revoke sessions for the selected users or for all loaded users, with the count stated in the action (UX-104). | M4 | E, UI |
| AU-061 | The preview MUST show the number of users affected, how many are already in the target state and will be skipped, and the before and after of at least 20 users (JOB-091, UX-114). | M4 | UI, E |
| AU-062 | **Set claim** and **remove claim** MUST change one key in each user's claims object and keep the other keys. Users whose claims would exceed 1000 bytes (KC-053) MUST be listed in the preview, before the run. | M4 | U, C, E |
| AU-063 | Bulk delete MUST use the batch delete call with at most 1000 users per call and at most one call per second (KC-054). | M4 | U, C |
| AU-064 | Bulk delete MUST state how many selected users are enabled and require a choice with no default between "delete only disabled users" and "also delete enabled users" (`force`, KC-054, SEC-058). The choice is made per operation and never remembered. | M4 | U, UI, E |
| AU-065 | When "delete only disabled users" is chosen, enabled users MUST be reported as skipped in the job outcome, not as failures. | M4 | C, E |
| AU-066 | Bulk actions other than delete MUST update users one at a time within the connection's request bound (ARC-044) and back off on rate-limit responses (ARC-052). | M4 | U |
| AU-067 | Before a bulk delete above the capture limit (JOB-130) or the export threshold (JOB-094), FireCraft MUST offer to export the users first in JSON Lines. | M4 | UI |

## 8. Import, export and transfer

Authentication records use the formats of JOB section 4. Typed values do not apply: every field is a
string, boolean, number or JSON object, so plain JSON is lossless for users.

The FireCraft user record, one per line in JSON Lines after the header:

```json
{"uid": "k3Jd9", "email": "ana@example.com", "emailVerified": true, "phoneNumber": "+15551234567",
 "displayName": "Ana", "photoUrl": null, "disabled": false,
 "createdAt": "2026-03-01T09:00:00.000Z", "lastSignInAt": "2026-12-18T16:20:11.000Z",
 "customClaims": {"role": "admin"},
 "providers": [{"providerId": "google.com", "uid": "1049…", "email": "ana@example.com"}],
 "secondFactors": [], "passwordHash": null, "passwordSalt": null}
```

```json
{"firecraft": "export", "formatVersion": 1, "service": "auth", "exportedAt": "2026-12-19T10:15:30Z", "includesPasswordHashes": false}
```

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-070 | FireCraft MUST read and write user records in the shape above, with field names that are FireCraft's own and a documented mapping to the API fields. A field the source did not return is absent; a field known to be empty is `null`. | M4 | U, P |
| AU-071 | Export MUST be offered for the selection, the loaded users, and all users (which lists every page as a job), to CSV (JOB-045) and JSON Lines, with a field chooser (JOB-062). In CSV, claims, providers and second factors are JSON text in one cell each. | M4 | E, UI |
| AU-072 | Every export dialog MUST state that the file will contain personal data and that FireCraft does not protect it once written. | M4 | UI |
| AU-073 | Password hashes and salts MUST be excluded from every export unless the user ticks a separate option for that export, which is never remembered; the header then records `includesPasswordHashes: true`. When the API did not return them, the option is disabled with the reason, including when the API returns hashes only to callers with a particular permission (KC-152). | M4 | U, UI |
| AU-074 | Import MUST create users without passwords from JSON Lines, JSON or CSV using the bulk import call with at most 1000 users per call (KC-055), under the import flow of JOB-070 to JOB-075. | M4 | C, E |
| AU-075 | Import MUST validate every record in the dry run (JOB-074): E.164 phone numbers, claims as a JSON object within 1000 bytes, duplicate user IDs and duplicate emails within the file. | M4 | U, E |
| AU-076 | When a user ID in the file already exists, the user MUST choose skip, overwrite the listed fields, or stop (JOB-073). Overwrite is never a default (SEC-058). | M4 | UI, C |
| AU-077 | A file whose records contain password hashes MUST be refused for import in M4 with a message that this arrives later, rather than imported with the hashes dropped silently. The user MAY choose to import it without passwords. | M4 | U, UI |
| AU-078 | Transfer of users between connections (JOB-080) MUST be offered without passwords in M4, with the plan stating that transferred users will have no password. | M4 | E |
| AU-213 | User export MUST also offer JSON as one array and JSON as an object keyed by user ID, and MUST offer YAML once Data jobs defines a YAML format (section 4 of 011). | M4 | U, E |
| AU-214 | User export MUST let the user include or leave out metadata (created, last sign-in, last active), custom claims, providers and second factors; write claims in CSV as JSON in one cell or flattened to dotted columns such as `customClaims.role`; choose the timestamp format (ISO 8601 UTC, Unix milliseconds or local time); and choose field names, FireCraft's own or the Admin SDK's, with the mapping documented (AU-070). | M4 | U, UI |
| AU-215 | User import MUST accept JSON as an array, as an object keyed by user ID, or as a single user object, as well as JSON Lines and CSV, and YAML once Data jobs defines it. The detected shape is shown and can be corrected (JOB-070). | M4 | U, E |
| AU-216 | User import MUST let the user map each source column or field to a user field or skip it. A mapping suggested from the names is shown, never applied silently, and the user ID source is chosen as in JOB-072. | M4 | U, UI |
| AU-217 | User import MUST import linked providers and metadata (created, last sign-in) when the file holds them and the bulk import call accepts them (KC-156, AQ-9), and MUST let the user set a default claims object for records that have none. | M4 | C, E |

## 9. Commands

Every action above is one of these commands (ARC-030). Undo follows JOB-130 to JOB-137; "re-read
check" means the comparison of AU-050, which SEC-056 allows where the service offers no server
precondition (AQ-7). Where two effects are listed, the command declares the stronger (ARC-032).

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `auth.users.list` | read | call | — |
| `auth.users.list_all` | read | job | — |
| `auth.users.lookup` | read | call | — |
| `auth.users.lookup_many` | read | call, job above 500 values | — |
| `auth.users.create` | write | call | Deletes the user if unchanged since creation (re-read check) |
| `auth.users.update` | write | call | Restores the previous values of the changed fields (re-read check) |
| `auth.users.set_password` | write | call | Not undoable: a previous password is never known to FireCraft |
| `auth.users.remove_attribute` | destructive | call | Restores the removed value (re-read check) |
| `auth.users.unlink_provider` | destructive | call | Not undoable: relinking needs the provider's credentials (see open questions) |
| `auth.users.set_claims` | write; destructive when it removes a claim | call | Restores the previous claims object (re-read check) |
| `auth.users.revoke_sessions` | write | call, job for bulk | Not undoable: revoked sessions cannot be reinstated |
| `auth.users.disable` / `enable` | write | call, job for bulk | Restores the previous disabled flag (re-read check) |
| `auth.users.delete` | destructive | call, job for bulk | Recreates the user with the same user ID and captured fields; not restored: password, linked providers and second factors unless captured and re-creatable, sessions |
| `auth.users.bulk_set_claim` / `bulk_remove_claim` | write (set) or destructive (remove) | job | Restores each user's previous claims object |
| `auth.users.export` | read | job | — (writes only a local file) |
| `auth.users.import` | write; destructive when it overwrites | job | Deletes each created user if unchanged; overwritten users restored as for `update` |
| `auth.users.transfer` | write; destructive when it overwrites | job | As for `import`, on the destination |
| `auth.users.count` | read | call | — |
| `auth.users.link_provider` | write | call | Unlinks the provider if unchanged since linking (re-read check) |
| `auth.config.get` | read | call | — |
| `auth.tenants.list` | read | call | — |
| `auth.tokens.create_custom` | write | call | Not undoable: a minted token cannot be withdrawn; it expires |
| `auth.tokens.create_id_token` | write | call | Not undoable: a minted token cannot be withdrawn; it expires |
| `auth.links.create` | write | call | Not undoable: a generated link cannot be withdrawn; it expires |
| `auth.filters.list` / `auth.filters.save` | local | call | Not logged; a saved filter can be edited or deleted (AU-204) |
| `auth.filters.delete` | local, confirm required | call | Not restorable |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-090 | Each command MUST be registered with the effect, runs-as and undo behavior in the table above, and the headless-parity table (ARC-034) MUST map every interface action of this document to one of them. | M4 | U |
| AU-091 | The confirmation of `delete`, `set_password`, `unlink_provider` and `revoke_sessions` MUST state what undo cannot restore, as written in the table (JOB-137). | M4 | UI, R |
| AU-092 | A before-image of a user MUST NOT include password hashes or salts in M4. Undo of a delete therefore recreates the user without a password, and the confirmation says so. | M4 | U, R |
| AU-093 | Undo MUST report as a conflict any user whose changed fields no longer match what the logged operation wrote, and leave it alone unless the user decides otherwise (JOB-132). | M4 | C, E |
| AU-094 | In the CLI, `delete` and bulk delete MUST require the flags that carry the confirmations of SEC-052 (SEC-059), and an explicit `--force-enabled` flag to delete enabled users. | M4 | E |

## 10. Platform and emulator differences

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-100 | Every Authentication feature of M4 MUST work the same on desktop and web, except that export follows the capability matrix (ARC-046): on a browser without streaming file writes, an export larger than the in-memory limit is refused before it starts. | M4 | W, E |
| AU-101 | On the web, Load all users and bulk jobs MUST state that they run only while the tab is open (JOB-011). | M4 | W |
| AU-102 | Against the Authentication emulator (KC-057), FireCraft MUST send the same requests to the emulator host and MUST NOT offer the emulator's clear-all endpoint as a user command (SEC-060). | M4 | C, U |
| AU-103 | Because the emulator reproduces no rate limits or IAM (KC-057), the one-call-per-second delete pacing (AU-063) MUST be verified with a simulated clock, and permission errors MUST be verified against a stub, not inferred from emulator success. | M4 | U |
| AU-104 | On an emulator connection the interface MUST NOT claim that a rate limit or permission applies; the pacing of AU-063 MAY be lifted there as a setting that is off by default. | M4 | UI |

## 11. Advanced, and after 1.0

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-110 | FireCraft MUST support multi-tenancy: list tenants and run every user command against a chosen tenant's accounts (KC-056), including import, export and transfer into a chosen tenant, with the tenant shown wherever the connection is. | M10 | C, UI |
| AU-111 | FireCraft SHOULD show, read-only, the project's sign-in provider configuration (KC-056). | M10 | C, UI |
| AU-112 | FireCraft MUST import users with password hashes (KC-055), with the hash algorithm chosen from SCRYPT, STANDARD_SCRYPT, BCRYPT, SHA1, SHA256, SHA512, MD5, PBKDF_SHA1, PBKDF2_SHA256, HMAC_MD5, HMAC_SHA1, HMAC_SHA256 and HMAC_SHA512, its parameters entered or read from the file header (AU-225), and every parameter validated in the dry run (KC-151). | M10 | C, E |
| AU-113 | FireCraft MUST transfer users between projects with their password hashes, when both projects' hash parameters are known, read per KC-152 or entered by the user. | M10 | E |
| AU-114 | The user MUST be able to add, edit and remove a user's phone second factors (KC-053 `mfa`, KC-158). When the user has a factor of another kind, second factors are read-only and the reason is stated. | M10 | C, UI |
| AU-115 | FireCraft SHOULD offer server-side sort of listings once the accepted sort values are verified (KC-052). | Later | C |

## 12. Acceptance scenarios

These journeys run against the Authentication emulator as end-to-end tests (verify code E).

1. **Paging and honest count.** *Given* an emulator project with 2,500 users and page size 1000,
   *when* the user opens Users and presses Load more once, *then* the footer reads "2,000 loaded ·
   more available", a header sort is labeled "loaded users only", and Load all users finishes with
   "All 2,500 users loaded". Proves AU-002, AU-003, AU-004, AU-005.
2. **Exact lookup versus local filter.** *Given* users `ana@example.com` and `anabel@example.com`,
   none loaded, *when* the user types `ana@example.com` and presses Enter, *then* exactly one user
   opens marked "exact match"; *when* they then type `ana` without Enter, *then* the label says the
   filter covers loaded users only. Proves AU-020, AU-021, AU-024.
3. **Look up a list.** *Given* three existing emails and one unknown, *when* the user pastes all
   four, *then* three users are shown and the unknown value is listed as not found. Proves AU-025.
4. **Claims limit.** *Given* a user, *when* the user edits claims to an object of 1001 bytes,
   *then* the byte count turns to an error and Save is refused; at 1000 bytes Save succeeds and the
   inspector shows the new claims. Proves AU-033, AU-045.
5. **Edit and undo with conflict.** *Given* a user named "Ana", *when* the user renames them to
   "Ana B.", another client renames them to "Ana C.", and the user presses Undo, *then* undo reports
   a conflict showing both versions and leaves "Ana C." in place. Proves AU-041, AU-050, AU-093.
6. **Bulk delete with the force choice.** *Given* 30 selected users of which 10 are disabled on a
   Development connection, *when* the user chooses bulk delete, *then* no option is preselected;
   choosing "delete only disabled users" deletes 10 and reports 20 skipped. Proves AU-063, AU-064,
   AU-065.
7. **Delete and restore.** *Given* a user with claims and an email, *when* the user deletes them and
   then undoes the delete, *then* the user exists again with the same user ID, email and claims and
   no password, as the confirmation stated. Proves AU-047, AU-091, AU-092.
8. **Export and re-import.** *Given* 50 users, *when* the user exports them to JSON Lines without
   password hashes, clears the emulator through the test harness and imports the file, *then* the
   users match the originals in every exported field and the header records
   `includesPasswordHashes: false`. Proves AU-070, AU-071, AU-073, AU-074.
9. **Read-only connection.** *Given* a read-only connection, *when* the user selects users, *then*
   create, edit, bulk and import actions are disabled with the reason, and the CLI rejects
   `auth.users.delete` before any request. Proves AU-048, AU-094.

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| AQ-1 | Knowledge check needed: which fields the listing call (KC-050) and lookup call (KC-051) return, including last sign-in, last active, password updated, sessions valid since, providers, second factors, and under which scopes or permissions password hashes and salts are returned (KC-152). AU-001, AU-030, AU-073 and AU-200 depend on it. | M4 |
| AQ-2 | Knowledge check needed: the path and request shape of the create call (KC-053 marks it Inferred). | M4 |
| AQ-3 | Knowledge check needed: confirm the list of reserved claim names that custom claims must not use, drafted as KC-157, so the editor can reject them before sending (AU-211). | M4 |
| AQ-4 | Knowledge check needed: whether the 1000-byte claims limit (KC-053) is measured on the JSON string exactly as sent. | M4 |
| AQ-5 | Knowledge check needed: the accepted values of `deleteAttribute` and `deleteProvider`, and whether removing a phone number is an attribute or a provider removal. | M4 |
| AQ-6 | Knowledge check needed: the unit and accepted range of `validSince`. | M4 |
| AQ-7 | Knowledge check needed: whether the update call supports any precondition (an ETag or version). If it does, AU-050 and undo use it instead of the re-read check. | M4 |
| AQ-8 | Knowledge check needed: how batch delete without `force` reports enabled users (per-user errors or silent skip), needed for AU-065. | M4 |
| AQ-9 | Knowledge check needed: whether the bulk import call accepts linked-provider data, custom claims and a creation time, and whether the update call can link a provider (KC-156). This decides what undo of a delete and import can restore, and how AU-209, AU-210 and AU-217 are built. | M4 |
| AQ-10 | Knowledge check needed: how the bulk import call reports a user ID or email that already exists, needed for AU-076. | M4 |
| AQ-11 | Knowledge check needed: documented rate limits for the update and lookup calls, beyond the batch delete limit of KC-054. | M4 |
| AQ-12 | Knowledge check needed: confirm the 100-identifier limit per lookup call for the REST API (KC-051 note). | M4 |
| AQ-13 | Should before-images capture password hashes (encrypted, per SEC-091) so that undo of a delete restores the password? AU-092 assumes not, to keep hashes off the device. | M4 |
| AQ-14 | Undo here relies on the non-atomic re-read check that SEC-056 allows when no server precondition exists. If AQ-7 finds no precondition, should bulk undo for Authentication stay, or be limited to a confirmed per-user restore? | M4 |
| AQ-15 | Knowledge check needed: whether a count-only query returns the number of accounts in a project or tenant (KC-150), needed by AU-202 and AU-224. | M4 |
| AQ-16 | Knowledge check needed: the hash algorithms and parameters of the bulk import call (KC-151), the project's hash configuration (KC-152), action links without email (KC-153), custom token signing (KC-154), the ID token exchange and the web API key (KC-155), and admin changes to second factors (KC-158). | M10 |

## 14. Tokens and action links

A custom token, an ID token, a refresh token and an action link each let their holder act as a
user. FireCraft treats each one as a credential from the moment it is created.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-218 | The user MUST be able to create a custom token for a user ID with optional developer claims, validated as in AU-045 and AU-211. FireCraft signs it locally with the connection's service account key, or, for other credentials, through IAM signing as a service account the user names (KC-154). | M10 | U, C, UI |
| AU-219 | The user MUST be able to obtain an ID token for a user by exchanging a custom token (KC-155), using the project's web API key read through the Firebase Management API or entered by the user. FireCraft shows the token's expiry and decoded claims; the refresh token is returned to the user only if they ask for it. | M10 | C, UI |
| AU-220 | The user MUST be able to generate a password-reset, email-verification or email sign-in link for a user's email without an email being sent (KC-153), with an optional continue URL (a `localhost` URL included, when the project authorizes it) and the open-in-app flag. | M10 | C, UI |
| AU-221 | A minted token or action link MUST be shown masked in a dialog that states its lifetime and what it lets the holder do, revealed only on request, and copied only by an explicit action that offers to clear the clipboard afterwards. It MUST NOT be written to the local store, the activity log, a job checkpoint, diagnostics or an export, and closing the dialog discards it. | M10 | U, UI, R |
| AU-222 | Creating a token or an action link MUST be a `write` command, rejected on a read-only connection (SEC-050) and logged (JOB-120) with the user ID, the kind, the claims and the lifetime, and never the token, the link or any part of them. It is not undoable, and the log entry says so (JOB-131). | M10 | U, E |
| AU-223 | On a Production connection, creating a token or an action link MUST require a confirmation that names the user, states that the result lets its holder act as that user, and states until when (SEC-116). | M10 | UI, E |

## 15. Tenants, second factors and password hashes

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AU-224 | FireCraft SHOULD show the number of accounts in each tenant, counted on request by the count-only query of KC-150 and labeled with the time of the count. | M10 | C, UI |
| AU-225 | An export that includes password hashes MUST offer to record the project's hash parameters (KC-152) in the file header. The signer key is a secret: it is masked in the interface, written only by a separate explicit choice that is never remembered, and never logged. | M10 | U, UI, R |
| AU-226 | When the user creates a user with a password, or sets one, while the project's email and password sign-in is turned off (AU-111), FireCraft MUST say that the password cannot be used to sign in until that provider is turned on. | M10 | C, UI |
