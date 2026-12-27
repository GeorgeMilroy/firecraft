# 017 · Browser companion

| | |
| --- | --- |
| Status | Outline |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

Developers building a web app on Firebase want to see which Firebase calls a page makes and what
they cost, and people who work in the Firebase console want small helpers there and a quick way
to open the same item in FireCraft. The **browser companion** is a browser extension, separate
from the app, that does these things. It has no account, no telemetry and no server, and it makes
no network request of its own.

## 2. Scope

| Milestone | Delivers |
| --- | --- |
| M12 | Everything in this document |

The companion is a separate deliverable with its own release artifacts. It is not needed to use
FireCraft, and FireCraft never depends on it.

**Tools that run inside the console.** Some tools add export, import, editing, document history,
scripts and usage counts inside the Firebase console page. FireCraft offers those capabilities in
its own app, which also runs standalone in the browser (the web build), with the safety policy,
activity log and undo that a console add-on cannot give. The companion does not repeat them; its
console helpers (section 8) are limited to copying, reading and handing over to FireCraft.

## 3. Construction

Browsers require extensions to have JavaScript entry points (a background worker, a developer-tools
page, content scripts), so the companion cannot be pure Rust end to end (KC-195). ARC-001 forbids
handwritten JavaScript in the repository.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-001 | A decision record MUST be written when M12 starts, before any companion code, that fixes how the companion is built. Its aim: all logic in Rust compiled to WebAssembly, reusing the `model` crate (typed values, ID decoding, the typed JSON codec) and, where it fits, the `ui` crate; the JavaScript limited to the entry points the browser requires, generated where possible, kept in the companion's own directory, and named in an exception to ARC-001 that applies to that directory only. | M12 | R |
| EXT-002 | The companion MUST support current Chrome, Edge and Firefox (KC-195). Other Chromium-based browsers MAY work and are listed as untested. Safari is an open question (EQ-2). | M12 | W, M |
| EXT-003 | The companion MUST request only the permissions its features need, list each one with its reason in its store listing and its user guide page, and ask for access to a site only when the user turns a feature on for it, where the browser allows optional permissions. | M12 | R |
| EXT-004 | The companion MUST NOT make any network request of its own. Everything it shows comes from the page, the browser's developer tools, or data bundled in it. | M12 | U, R |
| EXT-005 | The companion MUST NOT collect telemetry, require an account, or contact any server, including FireCraft's, on install, update or uninstall. | M12 | R |
| EXT-006 | Recordings and page data MUST be kept in memory while the panel or popup is open. The only things the companion stores are its settings and the per-project cost settings of EXT-041. | M12 | U, R |
| EXT-007 | The companion's interface MUST follow FireCraft's design system and translation catalogs (UX-347), in the browser's language. | M12 | UI |
| EXT-008 | Releases of the companion MUST be built by continuous integration from a tagged commit, with checksums and provenance like the app's (SEC-084), so that the store package can be compared with the source. How that is built is open with SEC-084 (ADR-0020). | M12 | U, M |

## 4. Recorder

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-020 | A developer-tools panel MUST record the Firebase calls the inspected page makes: Cloud Firestore listeners, queries, document reads, writes, batches, transactions, aggregations and pipeline queries; Realtime Database reads, writes and listeners; Cloud Storage requests; and Firebase Authentication calls. The capture method is fixed by EXT-001 and KC-196. | M12 | E, M |
| EXT-021 | The user MUST be able to start, pause, clear and keep a recording across page reloads, and filter it by product, kind, path and text. | M12 | UI |
| EXT-022 | Each recorded call MUST open to its detail: kind, path or query, timing, size, status, the documents or values returned, and for a listener the number of updates and documents delivered. | M12 | UI |
| EXT-023 | A kind of call the companion cannot decode MUST be shown as recorded but not decoded, with its size and time, never dropped. | M12 | U, UI |
| EXT-024 | The recorder MUST show values with FireCraft's typed rendering (FS-024) and offer to copy a recorded document as typed JSON. | M12 | U, UI |
| EXT-025 | The user MUST be able to copy a recorded query as code in the languages that Firestore analysis generates. | M12 | UI |

## 5. Cost estimate

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-040 | The panel MUST estimate the cost of a recording in US dollars from prices bundled in the companion, with the date of those prices shown (KC-198), broken down by product and kind of call, with a chart. | M12 | U, UI |
| EXT-041 | The user MUST be able to set, per project, the database location and edition and whether the free daily allowance is deducted. | M12 | UI |
| EXT-042 | The estimate MUST be marked "at least" wherever the true cost can be higher, and MUST state what it cannot see: reads made by Security Rules, index entries read by aggregations beyond what the response shows, results served from the SDK's cache, network egress, and operations on the server side. | M12 | U, UI |
| EXT-043 | The panel MUST extrapolate the recording to a cost per 1,000 page visits, labeled as an extrapolation from one recording. | M12 | U, UI |
| EXT-044 | A recording made against the Firebase Local Emulator Suite MUST be estimable as if it ran in production, so that the cost of a page can be checked before deploying. | M12 | U, UI |

## 6. Export

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-050 | The user MUST be able to export a recording as a JSON file with a published, versioned schema, with or without document contents, choosing each time. Without contents the file keeps paths, kinds, timing, sizes and counts. | M12 | U |
| EXT-051 | An export with document contents MUST state that it may contain personal data. | M12 | UI |

## 7. Popup

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-060 | The popup MUST show, for the current page, the Firebase project it uses, the SDK version and the Firebase products in use, and MUST offer to copy the page's Firebase configuration. | M12 | UI, M |
| EXT-061 | The popup MUST show the page's signed-in Firebase user and the claims of their ID token. The token itself MUST appear only when the user asks, with a warning that it lets anyone act as that user until it expires. | M12 | UI |
| EXT-062 | The popup MUST offer converters that work on the device: between the REST API's typed values and FireCraft's typed JSON, between timestamp forms, from a Realtime Database push ID to its time, and from an ID token to its decoded header and claims (without verifying it, which it states). | M12 | U, UI |
| EXT-063 | The popup MUST list links to the Firebase console pages of the page's project, and MAY show a badge on the toolbar icon when the page uses Firebase, which the user can turn off. | M12 | UI |

## 8. Console helpers

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-070 | On Firebase console pages, the companion MUST offer to copy the path of the item shown, its FireCraft link (UX-333), and a document's exact JSON with full type information, and SHOULD show timestamps as readable dates on hover. | M12 | M |
| EXT-071 | The companion MUST offer to export the rows the console page has already loaded, as CSV or JSON, labeled "rows loaded in the console only", with the count. It MUST NOT issue reads of its own (EXT-004). | M12 | M |
| EXT-072 | On Authentication pages the companion MUST offer to copy a user as JSON without password hashes; on Realtime Database pages, to copy a node's value, path and REST URL; on Cloud Storage pages, to copy an object's path. | M12 | M |
| EXT-073 | The user MUST be able to choose where the helpers' buttons appear, and turn each helper off. | M12 | UI |
| EXT-074 | Because the console's page structure is not documented and changes without notice (KC-188), a helper that cannot find what it needs MUST hide itself, and the popup MUST list which helpers are unavailable on the page and why. | M12 | U, M |

## 9. Open in FireCraft

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-080 | From the popup, the console helpers and the recorder, the user MUST be able to open the current item in FireCraft: in the desktop app through native messaging when its host is installed (KC-197), otherwise by a `firecraft://` link (UX-335), or in the web app by a link to the origin the user set (UX-336). | M12 | E, M |
| EXT-081 | The desktop installers MUST offer, off by default, to register the native messaging host for each supported browser, and the app's settings MUST let the user remove it. | M12 | M |
| EXT-082 | What the companion hands to FireCraft MUST be a link as defined in UX-333: no credential, token or document data. FireCraft resolves it with `links.resolve` (UX-338) and opens it under UX-337. | M12 | U, R |
| EXT-083 | When the page's project has no connection in FireCraft, opening it MUST lead to adding a connection for that project, with the credential supplied by the user in the app. | M12 | E |
| EXT-084 | The popup MUST show whether FireCraft was reached: opened, desktop app not running, native host not installed, or link handed to the browser. | M12 | UI |

## 10. Distribution

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| EXT-090 | The companion MUST be published in the Chrome Web Store, Microsoft Edge Add-ons and Firefox Browser Add-ons, under accounts the project owner holds (OA-11), and offered as a release archive for manual installation. | M12 | M |
| EXT-091 | The companion's store listings and user guide page MUST state what it reads, that it sends nothing anywhere, and how it differs from the app. | M12 | R |

## 11. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| EQ-1 | How does the recorder see the calls: through the developer tools' network interface, which shows HTTP requests but may not expose WebSocket frames (used by the Realtime Database SDK) or decode Firestore's streaming channel; or by observing the SDK from inside the page, which needs broader permissions (KC-196)? | M12 |
| EQ-2 | Should a Safari version be built, which needs an Apple developer account and a native wrapper? | M12 |
| EQ-3 | How are the bundled prices kept current without a network request? A companion release per price change, with the price date shown, is the default assumed. | M12 |
| EQ-4 | Can the `ui` crate render inside a developer-tools panel and a popup within the size budgets a store accepts and a popup's start-up time allows? | M12 |
