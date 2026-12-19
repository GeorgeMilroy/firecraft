# Knowledge register

Every fact about the outside world that a FireCraft specification or implementation relies on is
recorded here with where it came from and how sure we are. This is the working record of the
**knowledge check** gate ([QA-010](../specs/012-quality-engineering.md)).

**Last full review:** 2026-12-19

## Rules

- Code may rely only on entries whose status is **Verified** or **Observed**.
- A specification may cite an entry that is **Inferred** or **Open**. Such an entry blocks the
  implementation of the requirements that cite it until it is settled, and names the milestone by
  which that must happen ([QA-013](../specs/012-quality-engineering.md)).
- The five statuses below are the only ones. Limits and caveats go in the notes column.
- Entries are re-verified when a vendor announces a change, when a contract test that guards the
  entry fails, and in any case at the start of the milestone that depends on them if the last check
  is more than 180 days old.
- IDs are permanent. A fact that turns out wrong is marked **Contradicted** and corrected in place,
  with the date, so the history of the mistake is kept.

| Status | Meaning |
| --- | --- |
| Verified | Stated in an official primary source, which is cited |
| Observed | Confirmed by our own experiment; not stated in documentation, so it may change without notice. Guarded by an automated test where a test can observe it, and otherwise checked again at each milestone that depends on it (QA-011) |
| Inferred | Believed true from indirect evidence; not yet confirmed |
| Open | Not known; needs investigation |
| Contradicted | An earlier assumption that was found to be wrong; the corrected fact is given |

Sources are abbreviated: **GID** = developers.google.com/identity, **FB** = firebase.google.com/docs,
**GC** = docs.cloud.google.com, **FT** = github.com/firebase/firebase-tools (source code).

## Credentials and sign-in

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-001 | A service account obtains an access token with the JWT bearer grant: `POST https://oauth2.googleapis.com/token`, `grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer`, signed JWT in `assertion`. Claims: `iss` (service account email), `scope` (space-separated), `aud` (always the token URL), `iat`, `exp` (at most 1 hour after `iat`). | Verified | GID `/protocols/oauth2/service-account` · 2026-12-19 | Signature algorithm RS256 was not quoted in this check: confirm in M1 |
| KC-002 | A self-signed JWT can be sent directly as the bearer token to *some* googleapis.com APIs (`aud` = `https://SERVICE.googleapis.com/`, `iss` = `sub` = service account email). Documented with Firestore as the example. Not documented for Identity Toolkit or Cloud Storage; not applicable to Realtime Database hosts. | Verified | GID service-account addendum; google.aip.dev/auth/4111 · 2026-12-19 | FireCraft does not depend on it; the token exchange in KC-001 is the default |
| KC-003 | The OAuth token endpoint answers cross-origin requests: `POST` and `OPTIONS` to `https://oauth2.googleapis.com/token` with an `Origin` header return `Access-Control-Allow-Origin` echoing that origin. | Observed | Experiment with unauthenticated dummy requests · 2026-12-19 | Undocumented. Guarded by the nightly cross-origin canary (QA-053) |
| KC-004 | For desktop apps Google supports the authorization-code flow with a loopback redirect (`http://127.0.0.1:PORT`) and PKCE. Desktop clients are public clients; their client secret is not confidential. The copy-and-paste (out-of-band) flow and custom URI schemes are not supported. | Verified | GID `/protocols/oauth2/native-app` · 2026-12-19 | Applies to CON requirements marked Later |
| KC-005 | A browser app with no backend has two sign-in options: the Google Identity Services token model, which requires loading a script from `accounts.google.com` that may not be bundled, or the legacy implicit redirect flow (`response_type=token`). Both give access tokens of about one hour and no refresh token. An authorization-code flow with PKCE and no client secret is not documented for the "Web application" client type. | Verified | GID `/oauth2/web/guides/use-token-model`, `/load-3p-authorization-library`, `/protocols/oauth2/javascript-implicit-flow` · 2026-12-19 | Shapes ADR-0007 |
| KC-006 | An OAuth app that requests sensitive scopes must pass Google's verification before public use. Until then it shows an "unverified app" screen and is limited to 100 new users over the project's lifetime. Verification can take months. | Verified | support.google.com/cloud/answer/7454865, /13464321, /13463073 · 2026-12-19 | Which scopes are classed sensitive is shown only in the Cloud Console: see KC-006a |
| KC-006a | `cloud-platform`, `firebase`, `datastore` and `devstorage.*` are classed as sensitive scopes; `userinfo.email` is not. | Inferred | — | Check in the Cloud Console before any work on first-party Google sign-in |
| KC-007 | Application Default Credentials created by `gcloud auth application-default login` are stored at `%APPDATA%\gcloud\application_default_credentials.json` on Windows and `$HOME/.config/gcloud/application_default_credentials.json` on macOS and Linux. The environment variable `GOOGLE_APPLICATION_CREDENTIALS` takes precedence. | Verified | GC `/docs/authentication/application-default-credentials` · 2026-12-19 | |
| KC-007a | A user ADC file is JSON with `type: "authorized_user"`, `client_id`, `client_secret`, `refresh_token` and optionally `quota_project_id`, refreshed with a standard `refresh_token` grant at the token endpoint. | Inferred | — | Confirm against Google's auth library source before CON-025 is implemented |
| KC-008 | With user credentials, client-based Google APIs need a quota project, sent in REST calls as the `x-goog-user-project` header. The caller needs `serviceusage.services.use` on that project. Google publishes no list of which APIs are client-based. | Verified | GC `/docs/quotas/quota-project`, `/docs/quotas/set-quota-project` · 2026-12-19 | FireCraft always sends the header for user credentials (CON-023) |
| KC-009 | `gcloud auth application-default print-access-token` prints an access token for the current ADC. | Verified | GC `/sdk/gcloud/reference/auth/application-default/print-access-token` · 2026-12-19 | |

## Discovery

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-010 | Firebase projects visible to the caller: `GET https://firebase.googleapis.com/v1beta1/projects`, paginated with `pageSize`, `pageToken`, `nextPageToken`. Accepts scopes `cloud-platform`, `cloud-platform.read-only`, `firebase` or `firebase.readonly`. Results are eventually consistent. | Verified | FB `/reference/firebase-management/rest/v1beta1/projects/list` · 2026-12-19 | |
| KC-011 | Firestore databases of a project: `GET https://firestore.googleapis.com/v1/projects/{project}/databases`. Scopes `datastore` or `cloud-platform`. | Verified | FB `/firestore/reference/rest/v1/projects.databases/list` · 2026-12-19 | |
| KC-012 | Realtime Database instances: `GET https://firebasedatabase.googleapis.com/v1beta/projects/{project-number}/locations/-/instances`. Permission `firebasedatabase.instances.list`. The documentation writes the parent with the project *number*. | Verified | FB `/reference/rest/database/database-management/rest/v1beta/projects.locations.instances/list` · 2026-12-19 | Whether a project ID is accepted in place of the number is Inferred: use the number |
| KC-013 | Cloud Storage buckets linked to Firebase: `GET https://firebasestorage.googleapis.com/v1beta/projects/{project}/buckets`. Scopes `cloud-platform` or `firebase`. Default buckets created after September 2024 are named `PROJECT_ID.firebasestorage.app`; older ones keep `PROJECT_ID.appspot.com`. | Verified | FB `/reference/rest/storage/rest/v1beta/projects.buckets/list`, `/storage/faqs-storage-changes-announced-sept-2024` · 2026-12-19 | Unlinked buckets are not listed; ST lets the user add a bucket by name |

## Browser access (CORS)

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-014 | Google states that its APIs support CORS by default. Preflight requests that ask for the `authorization` header succeed, echoing the origin, for: Firestore REST; Identity Toolkit; Firebase Management; the Realtime Database management API; the Firebase Storage management API; the Cloud Storage JSON API (list, `alt=media` with `Range`, resumable upload); and Realtime Database REST on both `*.firebaseio.com` and `*.firebasedatabase.app`. | Observed | GID `/oauth2/web/guides/use-token-model`; experiment with unauthenticated preflights · 2026-12-19 | Web smoke test per service (QA-053) |
| KC-015 | Response headers the app must read are exposed to cross-origin scripts: `ETag` on Realtime Database REST, and `Location` on a Cloud Storage resumable-upload session. | Open | — | Test before RT conditional writes (M6) and ST resumable uploads (M5) are built for the web |
| KC-016 | A bucket's CORS configuration applies to the Cloud Storage XML API only. JSON API endpoints always allow CORS requests regardless of bucket configuration. `storage.cloud.google.com` does not allow CORS. | Verified | GC `/storage/docs/cross-origin` · 2026-12-19 | FireCraft uses only the JSON API |

## Firebase Local Emulator Suite

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-017 | Default ports: Authentication 9099, Firestore 8080, Realtime Database 9000, Storage 9199, Emulator UI 4000, Functions 5001, Hosting 5000, Pub/Sub 8085. The Emulator Hub uses 4400. | Verified | FB `/emulator-suite/install_and_configure` · 2026-12-19 | Hub port appears in examples, not the port table |
| KC-018 | The hub lists running emulators: `GET http://localhost:4400/emulators` returns an object keyed by emulator name, each with `name`, `host` and `port`. | Verified | FB `/emulator-suite/install_and_configure`; FT `src/emulator/hub.ts` · 2026-12-19 | |
| KC-019 | The CLI writes a hub locator file to the operating system's temporary directory, named `hub-{projectId}.json`, containing `version`, `origins` (URL prefixes) and `pid`. | Observed | FT `src/emulator/hub.ts` · 2026-12-19 | Implementation detail of firebase-tools; discovery MUST fall back to probing the hub port |
| KC-020 | The Firestore and Realtime Database emulators accept the string `owner` as an admin token (`Authorization: Bearer owner`), bypassing Security Rules. The Authentication emulator treats `Bearer owner` as admin. | Verified | FB `/emulator-suite/connect_firestore`; FT `src/emulator/auth/server.ts` · 2026-12-19 | |
| KC-020a | The Storage emulator grants admin access to `Authorization: Bearer owner` on its Cloud Storage JSON surface. | Inferred | — | Confirm against the emulator in M5 |
| KC-021 | Emulator-only endpoints: clear Firestore data with `DELETE /emulator/v1/projects/{project}/databases/(default)/documents`; clear Authentication accounts with `DELETE /emulator/v1/projects/{project}/accounts`. | Verified | FB `/emulator-suite/connect_firestore`, `/reference/rest/auth` · 2026-12-19 | Used by the test harness only, never offered against a real project |
| KC-022 | The emulators answer cross-origin requests from any origin and send `access-control-allow-private-network: true`. | Observed | FT `src/emulator/ExpressBasedEmulator.ts` · 2026-12-19 | Whether each browser lets an HTTPS page call `http://127.0.0.1` is Inferred: test in M1 (W) |

## Cloud Firestore

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-030 | The REST API v1 under `https://firestore.googleapis.com/v1/projects/{p}/databases/{d}/documents` offers get, list, createDocument, patch (with `updateMask` and `currentDocument` preconditions), delete, batchGet, runQuery, runAggregationQuery, listCollectionIds, batchWrite, commit, beginTransaction, rollback and partitionQuery. | Verified | FB `/firestore/reference/rest` · 2026-12-19 | Contract tests per method |
| KC-031 | `commit` is atomic and applies writes in order. `batchWrite` is **not** atomic, may apply writes out of order and may not write the same document twice. Neither documents a maximum number of writes. The documented limits are request size (10 MiB on Standard edition, 18 MiB on Enterprise) and 500 field transformations per document. | Contradicted → corrected | FB `/firestore/reference/rest/v1/projects.databases.documents/batchWrite`, `/firestore/manage-data/transactions`, `/firestore/quotas` · 2026-12-19 | Earlier assumption "at most 500 writes per batch" was wrong. Batches are sized by bytes (JOB-031) |
| KC-032 | Real-time `Listen` and streaming `Write` are available only over gRPC or WebChannel, not REST. No non-SDK browser transport for real-time updates is documented. | Verified | GC `/firestore/docs/reference/rpc/google.firestore.v1` · 2026-12-19 | Firestore live updates are desktop-only and post-1.0; the web polls |
| KC-033 | `runQuery`, `runAggregationQuery` and `executePipeline` return a stream of response messages, delivered over REST as a JSON array. | Verified | FB REST reference · 2026-12-19 | The client parses the array incrementally |
| KC-034 | StructuredQuery supports: field operators `<`, `<=`, `>`, `>=`, `==`, `!=`, `array-contains`, `in`, `array-contains-any`, `not-in`; unary operators IS_NAN, IS_NULL, IS_NOT_NAN, IS_NOT_NULL; composite AND and OR; orderBy; startAt and endAt cursors; offset; limit; select; collection-group queries (`allDescendants`); `findNearest`. Limits: `in` and `array-contains-any` take up to 30 values; `not-in` up to **10**; an OR query may have at most 30 disjunctions in disjunctive normal form; `not-in` cannot be combined with `!=`, `in`, `array-contains-any` or `or`. `findNearest`: limit at most 1000, vectors at most 2048 dimensions. | Verified | FB `/firestore/reference/rest/v1/StructuredQuery`, `/firestore/query-data/queries` · 2026-12-19 | The query builder enforces these before sending (FS) |
| KC-035 | REST `Value` variants: `nullValue`, `booleanValue`, `integerValue` (64-bit, encoded as a string), `doubleValue`, `timestampValue` (RFC 3339, microsecond precision), `stringValue`, `bytesValue` (base64), `referenceValue`, `geoPointValue`, `arrayValue` (may not directly contain an array), `mapValue`. | Verified | FB `/firestore/reference/rest/v1/Value` · 2026-12-19 | Property tests on the codec |
| KC-035a | A vector value is encoded over REST as a map with `__type__: "__vector__"` and a `value` array of doubles. | Inferred | — | Not in official REST docs. Confirm against the emulator and a real database before FS vector support (Later) |
| KC-036 | Limits: document size 1 MiB (16 MiB on Enterprise edition); map and array nesting depth 20; subcollection depth 100; field name 1,500 bytes; document ID at most 1,500 bytes, no `/`, not `.` or `..`, not matching `__.*__`. | Verified | FB `/firestore/quotas` · 2026-12-19 | Validated before writes |
| KC-037 | `readTime` is accepted by runQuery, list, listCollectionIds and runAggregationQuery. It may be any microsecond-precision time in the past hour, or, with point-in-time recovery enabled, a whole-minute time in the past 7 days. For aggregations only the one-hour window is documented. | Verified | FB runQuery reference, `/firestore/pitr` · 2026-12-19 | `readTime` on get and batchGet is Inferred |
| KC-038 | Query explain: `explainOptions` on runQuery and runAggregationQuery returns `explainMetrics` with `planSummary.indexesUsed` and, when execution is requested, `executionStats` (results returned, duration, read operations). | Verified | FB `/firestore/reference/rest/v1/ExplainMetrics` · 2026-12-19 | Exact option field name (`analyze`) is Inferred |
| KC-039 | Index administration: composite indexes at `…/collectionGroups/{c}/indexes` (create, list, get, delete); field configuration, including single-field exemptions and TTL, at `…/collectionGroups/{c}/fields` (get, list, patch). | Verified | FB `/firestore/reference/rest/v1/projects.databases.collectionGroups.fields` · 2026-12-19 | Later |
| KC-040 | A database resource reports `type` (FIRESTORE_NATIVE or DATASTORE_MODE), `databaseEdition` (STANDARD or ENTERPRISE), `pointInTimeRecoveryEnablement`, `versionRetentionPeriod`, `earliestVersionTime`, `locationId`, `deleteProtectionState`, `concurrencyMode`, `firestoreDataAccessMode`, `mongodbCompatibleDataAccessMode` and `realtimeUpdatesMode`. An Enterprise database may have the Firestore API disabled. | Verified | FB `/firestore/reference/rest/v1/projects.databases` · 2026-12-19 | FireCraft shows why a database cannot be opened (FS) |
| KC-041 | Pipeline queries: `POST …/documents:executePipeline`, Enterprise edition only, generally available since 2026-04-20; the update and delete stages are in preview. MongoDB compatibility is an access mode of an Enterprise database, not a separate database type. | Verified | GC executePipeline reference, `/firestore/docs/release-notes` · 2026-12-19 | Later |
| KC-042 | Managed operations: `:exportDocuments` and `:importDocuments` (to and from Cloud Storage), `:bulkDeleteDocuments`, and the long-running operations API. | Verified | FB `/firestore/reference/rest/v1/projects.databases/exportDocuments`, `/bulkDeleteDocuments` · 2026-12-19 | Later |
| KC-043 | Google's guidance on ramping up write traffic to a new collection or key range (a starting rate and a rate of increase). | Open | — | Needed for JOB-032 before M3 |

## Firebase Authentication (Identity Toolkit)

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-050 | List users: `GET https://identitytoolkit.googleapis.com/v1/projects/{p}/accounts:batchGet` with `maxResults` (1 to 1000, default 20) and `nextPageToken`. Scopes: `identitytoolkit`, `firebase` or `cloud-platform`. | Verified | GC `/identity-platform/docs/reference/rest/v1/projects.accounts/batchGet` · 2026-12-19 | |
| KC-051 | Look up users: `POST …/accounts:lookup` by `localId[]`, `email[]`, `phoneNumber[]` (E.164) or `federatedUserId[]`. | Verified | GC Identity Platform REST reference · 2026-12-19 | Up to 100 identifiers per call is the Admin SDK's limit; treat as the REST limit until tested |
| KC-052 | Query users: `POST …/accounts:query` with `limit` (maximum and default 500), `offset`, `expression[]`, `sortBy`, `order`. An expression matches an exact email (case-insensitive), user ID or phone number. There is **no prefix or free-text search**. | Verified | GC `…/projects.accounts/query` · 2026-12-19 | Enum values of `sortBy` and `order` are Open. Substring search is therefore local (AU) |
| KC-053 | Update a user: `POST …/accounts:update` with `localId` and any of `email`, `password` (at least 6 characters), `displayName`, `photoUrl`, `phoneNumber`, `disableUser`, `emailVerified`, `customAttributes` (custom claims as a JSON string, at most 1,000 bytes), `deleteAttribute`, `deleteProvider`, `validSince` (revokes refresh tokens), `mfa`. | Verified | GC `…/projects.accounts/update`; FB `/auth/admin/custom-claims` · 2026-12-19 | Create is `POST …/accounts`: path Inferred, confirm in M4 |
| KC-054 | Batch delete: `POST …/accounts:batchDelete` with `localIds[]` and `force`. Without `force`, only disabled accounts are deleted. At most 1,000 per call; rate-limited to one request per second. | Verified | GC `…/projects.accounts/batchDelete`; FB `/auth/limits` · 2026-12-19 | The 1,000 figure comes from the Admin SDK reference |
| KC-055 | Bulk import: `POST …/accounts:batchCreate`, up to 1,000 users per call, with password-hash parameters (`hashAlgorithm` and its options). | Verified | GC `…/projects.accounts/batchCreate`; FB `/auth/admin/import-users` · 2026-12-19 | |
| KC-056 | Tenants: `/v2/projects/{p}/tenants`; tenant-scoped accounts at `/v1/projects/{p}/tenants/{t}/accounts:*`. Project configuration: `/admin/v2/projects/{p}/config`. | Verified | GC Identity Platform REST reference · 2026-12-19 | Later |
| KC-057 | The Authentication emulator serves the same API under `http://HOST:9099/identitytoolkit.googleapis.com/v1/…`. It does not reproduce rate limits or IAM. | Observed | FT `src/emulator/auth/server.ts` · 2026-12-19 | |

## Realtime Database

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-060 | REST URLs are `https://{db}.firebaseio.com/{path}.json` (us-central1) and `https://{db}.{region}.firebasedatabase.app/{path}.json` (other regions). OAuth access tokens need scopes `userinfo.email` and `firebase.database` and are sent as `Authorization: Bearer` or `access_token=`. Methods: GET, PUT, PATCH, POST, DELETE. Parameters: `shallow`, `orderBy`, `limitToFirst`, `limitToLast`, `startAt`, `endAt`, `equalTo`, `print`, `timeout` (up to 15 minutes), `writeSizeLimit`, `format`. | Verified | FB `/reference/rest/database`, `/database/rest/auth`, `/database/locations` · 2026-12-19 | |
| KC-061 | Conditional writes: send `X-Firebase-ETag: true` to receive an `ETag`, then `if-match` on the write. | Verified | FB `/reference/rest/database` · 2026-12-19 | Web depends on KC-015 |
| KC-062 | Streaming: `Accept: text/event-stream` yields events `put`, `patch`, `keep-alive`, `cancel` and `auth_revoked`. | Verified | FB `/reference/rest/database` · 2026-12-19 | |
| KC-063 | Security rules are read and written at `/.settings/rules.json`. | Verified | FB `/reference/rest/database` · 2026-12-19 | Later |
| KC-064 | Limits: a single read response under 256 MB; a REST write up to 256 MB; tree depth 32; key length 768 bytes; string value 10 MB. | Verified | FB `/database/usage/limits` · 2026-12-19 | |
| KC-065 | The `auth_variable_override` parameter lets an admin request act as a given user. | Open | — | Not on the current REST auth page. "Read as a user" stays out of scope until verified |
| KC-066 | The Realtime Database emulator selects the database with the `ns` query parameter. | Verified | FB `/emulator-suite/connect_rtdb` · 2026-12-19 | |

## Cloud Storage

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-070 | List objects: `GET https://storage.googleapis.com/storage/v1/b/{bucket}/o` with `prefix`, `delimiter`, `pageToken`, `maxResults`, `versions`, `softDeleted`, `matchGlob`. Folder-like prefixes come back in `prefixes[]`. `maxResults` has no documented default; the recommended maximum is 1,000, counted across `items[]` and `prefixes[]` together. | Verified | GC `/storage/docs/json_api/v1/objects/list` · 2026-12-19 | FireCraft always sends `maxResults` |
| KC-071 | Uploads go to `POST https://storage.googleapis.com/upload/storage/v1/b/{bucket}/o` with `uploadType` of `media`, `multipart` or `resumable`. Maximum object size is 5 TiB. | Verified | GC `/storage/docs/json_api/v1/objects/insert` · 2026-12-19 | get, `alt=media` with `Range`, patch, delete, copy and rewrite are standard methods not re-read in this check: confirm in M5 |
| KC-072 | Firebase download tokens are held in the object's custom metadata key `firebaseStorageDownloadTokens`, and the tokenized URL has the form `https://firebasestorage.googleapis.com/v0/b/{bucket}/o/{url-encoded path}?alt=media&token=…`. | Inferred | — | Widely used but not in official documentation. ST marks the feature as relying on undocumented behavior and guards it with a contract test |
| KC-073 | The Storage emulator implements only these Cloud Storage JSON object methods: copy, delete, get, insert, list, patch, rewrite, update. It has no bucket APIs, bucket configuration or IAM. | Verified | FB `/emulator-suite/connect_storage` · 2026-12-19 | Bucket listing against an emulator is synthesized by FireCraft (ST) |

## Rust ecosystem

Versions are the latest on crates.io when checked and are a starting point, not a pin; the lockfile
is the pin.

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-080 | Current releases: `eframe`, `egui`, `egui_extras`, `egui_kittest` 0.38.1; `egui_tiles` 0.19.0; `reqwest` 0.13.5; `tokio` 1.54; `keyring` 4.2.0; `redb` 5.0.1; `rsa` 0.10.0; `jsonwebtoken` 12.0.0; `rfd` 0.18.0; `clap` 4.6; `schemars` 1.2; `trunk` 0.22.2; `wasm-bindgen` 0.2.130; `cargo-deny` 0.22.3; `cargo-nextest` 0.9; `cargo-packager` 0.11.8. Stable Rust is 1.100. | Observed | `cargo search`, `rustc --version` · 2026-12-19 | |
| KC-081 | `egui_tiles` 0.19 is compatible with `egui` 0.38. | Inferred | — | Verify when the workspace is created (M0) |
| KC-082 | Which RSA signer is safe for signing service account JWTs on desktop: whether `rsa` 0.10 resolves the timing side-channel advisory RUSTSEC-2023-0071, or another pure-Rust implementation should be used. | Open | — | Decide in M1 before CON-010 is implemented; record as a decision |
| KC-083 | Windows Credential Manager limits a stored secret to roughly 2.5 KB, which a service account key can exceed. | Inferred | — | The design avoids relying on it either way: the keychain holds only a 32-byte key (ADR-0005). Verify in M1 |
| KC-084 | A non-extractable WebCrypto `CryptoKey` can be stored in IndexedDB and used after a page reload without its raw bytes ever being readable by script. | Inferred | — | Standard platform behavior; prove with a web test in M1 (W) |
| KC-085 | Size of an `eframe` + `wgpu` WebAssembly build of an application of this scale. | Open | — | Measure at M0; set ARC-065 from the measurement |
| KC-086 | Whether `eframe` on the web exposes an accessibility tree that browser assistive technology can read. | Open | — | Decides UX-132; investigate at M0 |
| KC-087 | How well `egui` 0.38 shapes complex scripts (Arabic, Indic) and lays out right-to-left text. | Open | — | Bounds UX-066; investigate before M2 |

## Platforms and hosting

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-088 | On Windows the Google Cloud CLI is started through `gcloud.cmd`, a batch file, which sits beside `gcloud.ps1` and a POSIX shell script. There is no `gcloud.exe`. | Observed | Inspection of an installed Cloud CLI on Windows 11 · 2026-12-19 | Bounds SEC-011: a batch file can only be run through the command interpreter. Check again in M1, together with the macOS layout |
| KC-089 | An IndexedDB transaction finishes as soon as it has no pending request when control returns to the event loop, so it cannot be kept open across an awaited WebCrypto call. | Inferred | — | Shapes ARC-024 and LOC-021. Confirm against the IndexedDB specification and by web test in M1 |
| KC-091 | WebCrypto: `wrapKey` works only on an extractable key; `unwrapKey` can produce a key that is not extractable; `deriveKey` takes only key-derivation or key-agreement keys as its base, and HKDF and PBKDF2 base keys can be imported from bytes but not generated. | Inferred | — | Shapes ADR-0005, LOC-010 and SEC-078. Confirm against the Web Cryptography specification and by the M1 prototype |
| KC-092 | How the `keyring` crate stores a credential on Windows: with local-machine persistence, or with the "enterprise" persistence that roams with the user profile, and whether the caller can choose. | Open | — | Decides how LOC-017 is met. Settle in M1 |
| KC-093 | macOS keychain behavior for builds that are unsigned or signed ad hoc: whether an item stays usable without a prompt after the app is updated, whether a separate CLI binary can use the app's item, and what keeping an item out of cloud synchronization requires. | Open | — | Decides how LOC-017 and REL-012 are met before signing exists (OD-3). Settle in M1 |
| KC-094 | A Content Security Policy must allow `'wasm-unsafe-eval'` in `script-src` for a page to compile WebAssembly, and a policy delivered in a `meta` element cannot set `frame-ancestors`. | Inferred | — | Shapes SEC-070 and SEC-075. Confirm with the M0 web smoke test |
| KC-095 | Which OAuth scopes `gcloud auth application-default login` grants by default, whether `print-access-token` can narrow them, and whether the Realtime Database REST API accepts a token that has `cloud-platform` but not `firebase.database`. | Open | — | Bounds SEC-008 and the `gcloud` and pasted-token methods on Realtime Database. Settle in M1 |
| KC-096 | A GitHub Pages project site is served under a path of its account's `github.io` origin, which it shares with that account's other Pages sites. A user or organization site, or a custom domain, has an origin of its own. | Inferred | — | Shapes REL-030 and OD-4. Confirm against GitHub's documentation before the web build is first deployed |

## Reference projects

| ID | Fact | Status | Source · checked | Guards / notes |
| --- | --- | --- | --- | --- |
| KC-090 | Craft Anything is dual-licensed MIT OR Apache-2.0. It is a pure-Rust application built on egui 0.37 with a layered Cargo workspace, one engine behind a desktop app, a CLI and a browser viewer, and a token-based design system. Its name, wordmark and logos are trademarks not covered by the code license. | Observed | github.com/storytold/craft-anything at commit `7a7c401` (2026-12-18) · 2026-12-19 | Basis of ADR-0002. No code, assets or wording are copied |
