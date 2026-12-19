# 009 · Cloud Storage

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-19 |

## 1. Purpose

Cloud Storage holds the files of a Firebase project: user uploads, generated media, exports. This
document defines how FireCraft finds buckets, browses and previews files, uploads, downloads and
manages them, and what each action costs. Jobs, plans, transfers, the activity log and undo are
defined in [Data jobs](011-data-jobs.md); this document adds only what is specific to Storage.

FireCraft talks to Cloud Storage only through the Cloud Storage JSON API at `storage.googleapis.com`
(KC-016, SEC-020), and lists Firebase-linked buckets through `firebasestorage.googleapis.com`
(KC-013). A "folder" is a name prefix ending in `/`, not an object.

## 2. Scope by milestone

| Milestone | Delivers |
| --- | --- |
| M5 | Bucket list and add-by-name; folder navigation; list and grid views; inspector with all metadata and download tokens; previews of images and text; upload, download, copy, move, rename, delete; metadata editing, single and bulk; transfer between connections; cost accounting; emulator support; bucket details; compact view; server search by name glob; editing and saving text files; uploading a new version; drag to move and copy |
| M10 | Object versions and soft-delete restore; signed URLs; previews of video, audio and PDF |
| Later | Storage Security Rules; bucket configuration |

## 3. Buckets and navigation

The navigator shows the connection's buckets, and under each bucket its folders, loaded lazily.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-001 | For a real project, FireCraft MUST list the buckets linked to Firebase with the documented list method (KC-013), following every page. | M5 | C, UI |
| ST-002 | The user MUST be able to add a bucket by name to a connection, so that buckets not linked to Firebase can be browsed (KC-013). FireCraft names the bucket, says that it may belong to another project, and asks for confirmation before it joins the connection's resource set (CON-042, SEC-027). It then checks the bucket by listing it with a page size of 1, and reports `NotFound` or `Permission` (ARC-050) if the check fails. | M5 | C, UI |
| ST-003 | Added bucket names MUST be stored per connection in the local store and MUST be removable. Removing one deletes nothing remotely and says so. | M5 | U, UI |
| ST-004 | The navigator MUST show each bucket's folders as a tree, loading one level at a time by listing with the parent's prefix and the delimiter `/` (KC-070), and rendering only visible nodes (UX-110). | M5 | C, UI, B |
| ST-005 | The workspace MUST show the current location as a breadcrumb of bucket and folder segments (UX-027). Each segment opens that location; the breadcrumb accepts a typed or pasted path (UX-026). | M5 | UI |
| ST-006 | The user MUST be able to copy an object's or folder's storage URI, its bucket name and its object name, each as a separate action. Copying writes to the clipboard only on that action (SEC-033). | M5 | U, UI |
| ST-007 | Object names MUST be shown exactly as stored, including leading, trailing and repeated `/`, whitespace and characters the fonts cannot render (UX-066). A name that cannot be placed in the folder tree (for example one with an empty segment) MUST still be listed and reachable. | M5 | U, UI |
| ST-200 | For a real project the bucket list MUST show, per bucket, its location, storage class, whether versioning is on, whether hierarchical namespace is on, and its soft-delete retention, read with the bucket get method (KC-160). On an emulator these are shown as unavailable (KC-073). | M5 | C, UI |
| ST-201 | The user MUST be able to filter the bucket list by name, reorder it, give a bucket a display name and hide a bucket. These are local settings of the connection; the interface states that nothing changes on the server. | M5 | U, UI |
| ST-202 | Opening Storage for a connection MUST reopen the bucket and folder the user last viewed on it, when they still exist. | M5 | UI |

## 4. Browsing

A location's contents are the folders and files whose names begin with its prefix. Listing is paged;
what is loaded is never presented as the whole folder unless it is.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-010 | Every list request MUST send `maxResults`, at most 1,000, counted across files and folder prefixes together (KC-070). The default page size is 200 and is configurable. | M5 | U, C |
| ST-011 | The workspace MUST offer a list view, a grid view and a compact view (ST-203) of the current location, switchable per tab and remembered per connection. In the Compact class the list view becomes cards (UX-043). | M5 | UI |
| ST-012 | The list view MUST offer the columns name, size, content type, updated and created, built on the shared table (UX-100, UX-101). Folders are listed before files and show no size, type or time. | M5 | UI |
| ST-013 | The grid view MUST show an icon per file type by default. Image thumbnails MUST be an explicit setting, off by default, that states it downloads each image's bytes and counts them in the cost meter (section 10), and applies only to images below a size cap (default 2 MiB). | M5 | UI, C |
| ST-014 | The view MUST show how many folders and files are loaded and whether more exist, and offer "Load more" and "Load all" (UX-161). "Load all" above 10,000 items states the count of requests it may issue and asks to continue (PRD-015). | M5 | UI, E |
| ST-015 | A **server filter** by name prefix MUST re-list from the server with that prefix (KC-070), and a **local filter** MUST match only loaded items. Each MUST be labeled as what it is, and the local filter MUST say when unloaded items exist (UX-108). | M5 | UI, C |
| ST-016 | Sorting by a column MUST sort loaded items only and say so (UX-103). | M5 | UI |
| ST-017 | Selection MUST follow UX-104: single, range, toggle, "select all loaded" and, for a folder, "select everything under this folder" as a distinct choice whose count is known only after a full listing, which the user starts explicitly. | M5 | UI |
| ST-018 | A folder appears only while at least one object has its prefix. A local folder created in the session (ST-066) MUST be shown with a marker that it does not exist on the server yet. | M5 | UI |
| ST-203 | Besides the list and grid views of ST-011, the workspace MUST offer a compact view that shows a small icon and the name of each item in dense columns. | M5 | UI |
| ST-204 | A **server search** MUST list a bucket or folder with a name glob (`matchGlob`, KC-070, KC-159), and a text search MUST be sent as a glob that matches names containing the text, with glob characters escaped. Its options MUST include prefix, delimiter, start offset, end offset and page size, and, once ST-100 exists, soft-deleted objects; results are paged and labeled as server results. | M5 | C, UI |
| ST-205 | The local filter SHOULD also accept a regular expression on the name, a size range and an updated-date range, labeled as covering loaded items only (UX-108). | M5 | U, UI |

## 5. File details

The inspector shows the selected file's metadata exactly as the API returned it, grouped for reading.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-020 | The inspector MUST show every metadata field the API returns for the object, including fields FireCraft does not recognize, in a readable group and as raw JSON (UX-111). Sizes are shown in bytes and in a rounded unit. | M5 | UI, C |
| ST-021 | The inspector MUST show generation and the checksums the object reports, and MUST label a checksum as absent rather than hide it when the API omits it. | M5 | UI, C |
| ST-022 | Custom metadata MUST be shown as a key-value list, editable under ST-067. | M5 | UI |
| ST-023 | **Download tokens** MUST be shown in their own section, labeled "Relies on undocumented behavior" with a short explanation. FireCraft reads them from the custom metadata key `firebaseStorageDownloadTokens` (KC-072). | M5 | UI |
| ST-024 | Token values MUST be masked until the user reveals them. The user MUST be able to copy the tokenized URL in the form of KC-072. FireCraft MUST NOT fetch that URL (SEC-031); copying states that anyone holding the URL can read the file. | M5 | U, UI |
| ST-025 | The user MUST be able to create a token and revoke a token. Both are metadata edits on the Storage JSON API with the precondition of ST-067. A new token's value is generated locally from a cryptographically secure source. Creating a token hands out a credential (SEC-116): on a Production connection it MUST require a confirmation stating that anyone holding the URL can read the file until the token is revoked. | M5 | C, U |
| ST-026 | A contract test MUST create, read, copy-format and revoke a token, and MUST fail if the key name or URL form of KC-072 no longer holds. When it fails, the token section is hidden behind a notice rather than shown with wrong data. | M5 | C |
| ST-027 | Log summaries and diagnostics MUST NOT show token values or any part of them (ARC-081, SEC-116); they show only that a token was created or revoked, identified by the first eight hexadecimal characters of the SHA-256 digest of its value. | M5 | U |
| ST-028 | The token section MUST be excluded from bulk metadata edits (ST-068) and from metadata copied by copy and move, unless the user explicitly includes it. | M5 | U, C |
| ST-206 | Saving an edit of one object's custom metadata MUST keep the download-token key unchanged unless the user changed it in the token section (ST-023 to ST-025). | M5 | U, C |

## 6. Preview

Previews are decoded on the device from bytes fetched through the Storage API, never from a public URL.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-030 | Preview MUST fetch object bytes only through the JSON API on the connection's credential, and MUST NOT open any public, tokenized or signed URL (SEC-031). | M5 | U, R |
| ST-031 | Images in PNG, JPEG, GIF and WebP MUST be previewed when their size is at most the image cap (default 20 MiB), decoded by a bounded decoder that rejects images above a pixel limit (default 50 megapixels) as `InvalidInput`. | M5 | U, P, UI |
| ST-032 | Text-like files MUST be previewed as inert text (SEC-030) up to the text cap (default 1 MiB). Larger files show the first part, labeled as truncated, when ranged reads are available (KC-071 note), and otherwise offer download only. | M5 | U, UI |
| ST-033 | A file is text-like if its content type is `text/*`, JSON or XML, or if its first bytes decode as UTF-8 without control characters other than whitespace. SVG MUST be shown as text, never rendered. | M5 | U, P |
| ST-034 | The type used for preview MUST be detected from the bytes as well as the stored content type. When they disagree the preview says so. | M5 | U |
| ST-035 | Preview MUST be an explicit action or follow selection, at the user's choice (default: follow selection for files below the caps). Fetched bytes stay in memory only (SEC-091) and are released when the preview closes. | M5 | U, UI |
| ST-036 | Other types MUST offer download and, on desktop, **Open with default app** after an explicit action (ST-057). | M5 | UI |
| ST-207 | The user MUST be able to edit a text-like file below the text cap in an editor with syntax coloring by file type, and save it as new content conditional on the generation that was read (ST-044), keeping the content type and custom metadata. The previous content is kept as the before-image, so the save is undoable while the object is unchanged (JOB-130). | M5 | C, UI |
| ST-208 | Saving an edited text file MUST show the difference from the stored content first (UX-114). The editor SHOULD offer an overview of the whole file beside the text. | M5 | UI |

## 7. Upload

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-040 | The user MUST be able to upload files and whole folders into the current location, by picker and by drag and drop onto the workspace or a navigator folder. A folder upload keeps its relative structure as name prefixes. | M5 | E, UI |
| ST-041 | Each file's content type MUST be detected from its bytes and extension, shown in the plan, and changeable per file and for all files of one extension before the upload starts. | M5 | U, UI |
| ST-042 | The user MUST be able to set custom metadata and the other writable metadata fields at upload, for all files of the upload. | M5 | C, UI |
| ST-043 | Before uploading, FireCraft MUST check which target names already exist and require a conflict rule: **skip**, **overwrite** or **keep both** (the new file gets a free name with a numeric suffix before its extension). There is no default (SEC-058, JOB-073). | M5 | UI, C |
| ST-044 | Every upload MUST carry a server-side precondition: "create only if absent" for new names and keep-both, and "replace only the generation seen in the plan" for overwrite, so that a file created or changed in the meantime is never overwritten by race. A failed precondition is a `Conflict` for that file (ARC-050). | M5 | C, P |
| ST-045 | Upload MUST run as a job (JOB-001) when it holds more than one file or more than 32 MiB, with progress in files and bytes (JOB-002), pause and cancel (JOB-003). | M5 | E |
| ST-046 | Files above the resumable threshold (default 8 MiB) MUST use the resumable upload type (KC-071) so that an interrupted upload continues from what the server confirmed. The session address is kept in the job checkpoint, encrypted, and never logged. | M5 | C, E |
| ST-047 | Upload MUST validate names and sizes locally before sending (ARC-054); the maximum object size is 5 TiB (KC-071). | M5 | U |
| ST-048 | After each upload, FireCraft MUST compare the size and a checksum computed while reading the local file with what the server reports, and mark the file failed when they differ. | M5 | C, E |
| ST-049 | Overwriting an existing file MUST NOT be undoable, except a text save under ST-207, and the confirmation MUST say that the previous content cannot be restored by FireCraft (JOB-137). When the bucket keeps versions, ST-213 applies from M10 and the confirmation says the content is restorable. | M5 | UI, E |
| ST-209 | **Upload new version** MUST replace one file's content with a local file the user picks, at the same name, conditional on the generation shown (ST-044), keeping custom metadata and download tokens unless the user changes them. When the bucket keeps versions, the confirmation says that the previous content remains as an older version. | M5 | C, UI |

## 8. Download

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-050 | The user MUST be able to download selected files and whole folders to a local destination they choose, keeping folder structure for folders. | M5 | E |
| ST-051 | Local file names MUST be derived from object names under SEC-064: no path traversal, reserved device names or over-long paths, with every change listed in the plan. An existing local file is never overwritten without confirmation. | M5 | U, P |
| ST-052 | Two object names that map to the same local name (by sanitizing or by case-insensitive file systems) MUST be detected in the plan and resolved by the user, never by overwriting. | M5 | U, P |
| ST-053 | After each download FireCraft MUST compare size and checksum with the object's metadata, delete the partial local file when they differ, and report the file as failed. | M5 | C, E |
| ST-054 | Downloads MUST run as jobs under the rules of ST-045 and MUST resume a partial file with ranged reads (KC-071 note), conditional on the object's generation being unchanged; if it changed, the file restarts. | M5 | C, E |
| ST-055 | Before a download whose total exceeds a configurable size (default 1 GiB), the plan MUST show the total bytes and file count and ask to continue (PRD-015). | M5 | UI, E |
| ST-056 | On the web, downloads MUST follow the capability matrix (ARC-046): streamed to disk where the browser offers file system access, otherwise built in memory up to a size limit (default 512 MiB) above which the download is refused as `Unsupported` with the reason. Folder downloads on the web need directory access and are otherwise `Unsupported`. | M5 | W |
| ST-057 | On desktop, **Open with default app** MUST download the file to a FireCraft temporary folder, open it with the operating system, and remove the folder's contents on exit and on next start (the exception SEC-091 allows). It MUST refuse file types the operating system would execute, offering download only. | M5 | E, M |

## 9. Managing files

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-060 | **Rename** and **move** MUST be copy, verify (size and checksum), then delete the source with a precondition on its generation (JOB-084). A failed verify leaves the source in place. | M5 | C, E |
| ST-061 | Renaming or moving a folder MUST move every object under its prefix as a job, with a plan that states the count after a full listing. | M5 | E |
| ST-062 | The user MUST be able to copy files and folders within a bucket and between buckets of one connection, using the API's server-side copy, with the conflict rule and preconditions of ST-043 and ST-044. | M5 | C, E |
| ST-063 | Copy and move between connections (projects, or a project and an emulator) MUST be a transfer (JOB-080 to JOB-082) that streams each file through FireCraft, with bounded memory (ARC-066), verifies each copy, and counts downloaded and uploaded bytes on the respective connections. | M5 | E, B |
| ST-064 | Deleting files MUST be `destructive`, not undoable, and its confirmation MUST say the content cannot be restored by FireCraft (JOB-137). Above the JOB-094 threshold FireCraft offers to download the files first. When the bucket keeps versions, ST-213 applies from M10 and the confirmation says the content is restorable. | M5 | UI, E |
| ST-065 | Deleting a folder MUST state how many objects lie under it, found by a full listing, and require the user to choose recursive deletion explicitly (JOB-093, SEC-058). Each object is deleted with a precondition on the generation listed. | M5 | UI, C |
| ST-066 | **Create folder** MUST create a local folder in the session only, write nothing, and say that it will exist on the server once a file is uploaded into it. | M5 | UI |
| ST-067 | Editing an object's metadata MUST be conditional on its metadata being unchanged since it was read (SEC-057). A conflict shows both versions (UX-114). | M5 | C, UI |
| ST-068 | Bulk metadata edit MUST set or remove custom metadata keys and set writable fields on a selection, with the preview and per-item conditions of JOB-091 and JOB-092. | M5 | E, C |
| ST-069 | Exporting a listing MUST write one record per object (name, bucket, size, content type, times, generation, checksums, custom metadata) in the formats of JOB-060 to JOB-064. Token values are left out unless the user includes them. | M5 | U, E |
| ST-210 | Dragging selected files or folders onto a folder or bucket in the navigator or workspace MUST move them, and dragging with Alt (Option on macOS) MUST copy them. The plan of ST-060 to ST-063 is shown before anything is written, and a drop onto another connection's bucket is a transfer. | M5 | UI, E |
| ST-211 | The user SHOULD be able to download selected files and folders as one ZIP archive, written as the files arrive, with the checks of ST-051 to ST-053 applied to the names inside it. | M5 | U, E |

## 10. Cost accounting

Storage charges for operations and for bytes leaving the cloud. FireCraft counts what it causes; it
does not price it.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-070 | The session cost meter (PRD-016, UX-005) MUST count, per connection, Storage requests issued by method (list, get, insert, patch, copy, rewrite, delete), bytes downloaded and bytes uploaded. | M5 | U, UI |
| ST-071 | Bytes fetched for previews and thumbnails MUST be counted as downloads. Server-side copies MUST count requests only. | M5 | U, C |
| ST-072 | The plan of every Storage job MUST state the expected requests and bytes in each direction, or say which part cannot be known before listing. | M5 | UI |

## 11. Commands

Every action is a command (ARC-030). "Logged" means an activity-log entry (JOB-120).

| Command | Effect | Runs as | Undo |
| --- | --- | --- | --- |
| `storage.buckets.list` | read | call | — |
| `storage.buckets.add` | read | call | Not logged; removing the bucket reverses it (ST-002 checks the bucket with one listing request) |
| `storage.buckets.remove` | local | call | Not logged; adding it again reverses it |
| `storage.objects.list` | read | call | — |
| `storage.objects.get` | read | call | — |
| `storage.objects.preview` | read | call | — |
| `storage.objects.upload` | write; destructive when it overwrites | call or job | New files: deleted if unchanged (JOB-133). Overwritten files: not undoable, content not captured |
| `storage.objects.download` | read | call or job | — (local files are the user's) |
| `storage.objects.open` | read | call | — (desktop only) |
| `storage.objects.copy` | write; destructive when it overwrites | call or job | Copies to new names: deleted if unchanged. Copies that overwrote: not undoable |
| `storage.objects.move` | destructive | call or job | Moved back by the same copy-verify-delete, if the destination is unchanged and the source name is free |
| `storage.objects.transfer` | write; destructive when it moves or overwrites | job | As copy or move, on the destination connection |
| `storage.objects.delete` | destructive | call or job | Not undoable: content not captured. From M10, restores the previous generation if the bucket keeps versions (ST-213) |
| `storage.folders.create` | local | call | Not logged; nothing written |
| `storage.folders.delete` | destructive | job | Not undoable: content not captured |
| `storage.metadata.update` | write; destructive when it removes a key | call or job | Previous metadata restored if unchanged since (JOB-132) |
| `storage.tokens.create` | write | call | Token revoked if metadata unchanged since |
| `storage.tokens.revoke` | destructive | call | Token restored if metadata unchanged since |
| `storage.buckets.get` | read | call | — |
| `storage.buckets.customize` | local | call | Not logged; changes only the local display name, order and visibility |
| `storage.objects.search` | read | call, or job for "Load all" | — |
| `storage.objects.save_text` | destructive | call | Previous content restored if the object is unchanged since (ST-207) |
| `storage.objects.upload_version` | destructive | call | Not undoable before M10; then the previous generation is restored where the bucket keeps versions (ST-213) |
| `storage.objects.download_zip` | read | job | — (local files are the user's) |
| `storage.versions.list` / `storage.versions.get` | read | call | — |
| `storage.versions.restore` | write; destructive when it replaces a live object | call | The replaced generation restored if unchanged since |
| `storage.signed_urls.create` | read | call | — (logged without the URL; a signed URL cannot be withdrawn, it expires) |

Where two effects are listed, the command declares the stronger (ARC-032). Rename and move are
`destructive` because the file stops being reachable at its old name: one file asks for a
confirmation that names it, and a folder asks for the project ID on Production (SEC-052). Copying
a URI, name or tokenized URL to the clipboard is interface-only (ARC-030) and has no command.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-080 | The commands above MUST be registered with the stated effect and run mode, and the parity table (ARC-034) MUST list each interface action against them. | M5 | U |
| ST-081 | Undo of Storage commands MUST behave as the Undo column states, with preconditions on generation or metadata (JOB-132), and each log entry MUST state why it is not undoable where it is not (JOB-131). | M5 | C, E |

## 12. Platform and emulator differences

| Capability | Desktop | Web | Emulator connection |
| --- | --- | --- | --- |
| Bucket list | Firebase-linked list and added names | Same | Entered or derived; no bucket APIs (KC-073) |
| Resumable upload | Yes | Only if KC-015 holds; otherwise up to the single-request limit | Yes (insert, KC-073) |
| Download of large files and folders | Streamed | ST-056 | As desktop or web |
| Open with default app | Yes | No | Yes on desktop |
| Download tokens | Yes | Yes | Only if the contract test passes against the emulator |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-090 | For an emulator connection, FireCraft MUST NOT call any bucket API (KC-073). It MUST offer the bucket names derived from the project ID in both default forms of KC-013, and accept any other name typed by the user. | M5 | C, UI |
| ST-091 | Against an emulator, FireCraft MUST use only the object methods the emulator implements (KC-073) and authenticate with the emulator admin access of KC-020a. An action needing anything else is disabled with the reason (ARC-022, UX-083). | M5 | C, UI |
| ST-092 | On the web, resumable upload MUST stay disabled until a web smoke test proves KC-015 for the upload session header. Until then, uploads above the single-request limit are `Unsupported` on the web with the reason. | M5 | W |
| ST-093 | The capabilities above MUST be reported by the adapters as the Storage rows of the matrix of ARC-046, and the interface MUST read them from there (ARC-022). | M5 | U |

## 13. Advanced, and after 1.0

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-100 | The user MUST be able to list object versions and soft-deleted objects (KC-070 `versions`, `softDeleted`) and restore one (KC-160), where the bucket keeps them. Delete confirmations then state whether the bucket retains deleted content. | M10 | C, E |
| ST-101 | The user MUST be able to create a signed URL with a chosen expiry, without FireCraft fetching it (KC-161, ST-214 to ST-216). | M10 | C |
| ST-102 | The user SHOULD be able to view, edit, test and deploy Storage Security Rules. | Later | E |
| ST-103 | The user SHOULD be able to view and edit bucket configuration (lifecycle, CORS, retention) on real projects. | Later | C |
| ST-104 | Preview MUST cover audio, PDF and video (KC-169): audio and PDF decoded locally from bytes read under ST-030, and video by the route that KC-169 selects. Where no route can play a file, the preview MUST show the file's details, say why it cannot be played, and on desktop offer **Open with default app** (ST-057). | M10 | UI |

## 14. Acceptance scenarios

End-to-end tests run these against the Storage emulator (QA, Verify code E).

1. **Find and browse.** *Given* an emulator connection for project `demo` with files under
   `images/2026/`, *when* the user picks the derived bucket `demo.firebasestorage.app` and opens
   `images/`, *then* the tree and breadcrumb show `images › 2026`, the list sends `maxResults`, and
   "N loaded, more exist" appears when the folder exceeds one page. (ST-004, ST-005, ST-010, ST-014, ST-090)
2. **Upload with conflict.** *Given* `docs/a.txt` exists, *when* the user drops `a.txt` and `b.txt`
   onto `docs/` and chooses keep both, *then* `docs/a (1).txt` and `docs/b.txt` are created,
   `docs/a.txt` is unchanged, and checksums match. (ST-040, ST-043, ST-044, ST-048)
3. **Overwrite race.** *Given* an upload planned to overwrite `docs/a.txt`, *when* another client
   replaces `docs/a.txt` before the upload is sent, *then* that file fails as `Conflict` and the
   other client's content remains. (ST-044, ST-049)
4. **Interrupted upload resumes.** *Given* a 64 MiB upload, *when* the job is cancelled midway and
   resumed, *then* it continues from the confirmed offset and the result verifies. (ST-045, ST-046, ST-048)
5. **Preview safely.** *Given* a PNG, a JSON file and an SVG, *when* each is selected, *then* the PNG
   is shown as an image, the JSON and the SVG as inert text, no request goes to a non-allowed host,
   and the cost meter counts the bytes. (ST-030, ST-031, ST-033, ST-071)
6. **Rename and undo.** *Given* `docs/a.txt`, *when* the user renames it to `docs/old/a.txt` and then
   undoes, *then* the file is back at `docs/a.txt` with the same checksum and `docs/old/a.txt` is
   gone. (ST-060, ST-081)
7. **Recursive delete.** *Given* folder `tmp/` with 30 objects, *when* the user deletes it, *then* the
   confirmation states 30 objects, requires recursive deletion to be chosen, says content cannot be
   restored, and the log entry is marked not undoable. (ST-064, ST-065, ST-081)
8. **Metadata conflict.** *Given* the inspector shows `docs/b.txt`, *when* its custom metadata is
   changed elsewhere and the user then saves an edit, *then* FireCraft shows both versions and
   writes nothing until the user chooses. (ST-067)
9. **Download tokens.** *Given* a file, *when* the user creates a token, copies the URL and revokes
   the token, *then* the copied URL has the KC-072 form, no request goes to it, and the key no
   longer holds the token. (ST-024, ST-025, ST-026)

## 15. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| SQ-1 | Knowledge check needed: object-name rules (length, forbidden characters, reserved names) for ARC-054 validation (ST-047). | M5 |
| SQ-2 | Knowledge check needed: which checksums an object reports (and whether composite objects lack some), and whether a checksum can be sent with an upload for server-side validation (ST-021, ST-048, ST-053). | M5 |
| SQ-3 | Knowledge check needed: names and semantics of the generation and metageneration precondition parameters, including "create only if absent" (ST-044, ST-060, ST-065, ST-067). | M5 |
| SQ-4 | Knowledge check needed: resumable-upload chunk size rules, how to query the confirmed offset, and session lifetime (ST-046). | M5 |
| SQ-5 | Knowledge check needed: `alt=media` with `Range`, patch, copy and rewrite as noted in KC-071, including when copy between buckets must use rewrite (ST-032, ST-054, ST-062). | M5 |
| SQ-6 | Knowledge check needed: the storage URI form (`gs://bucket/name`) used by ST-006. | M5 |
| SQ-7 | Knowledge check needed: which metadata fields are writable by patch (ST-042, ST-068). | M5 |
| SQ-8 | Knowledge check needed: whether `firebaseStorageDownloadTokens` may hold several tokens and with which separator, what token format is accepted, and whether the emulator honors tokens (ST-025, ST-026). | M5 |
| SQ-9 | Knowledge check needed: how the emulator answers a list on a bucket that does not exist versus an empty one, for checking an entered bucket name (ST-002, ST-090). | M5 |
| SQ-10 | Knowledge check needed: whether `matchGlob` (KC-070) works on the emulator, and the glob syntax and the listing parameters `startOffset` and `endOffset` (KC-159). The server search of ST-204 depends on it; where the emulator lacks it, the search is disabled there with the reason. | M5 |
| SQ-11 | Knowledge check needed: the single-request upload size limit that applies on the web when resumable upload is unavailable (ST-092). | M5 |
| SQ-12 | Objects whose names end in `/` (placeholders created by other tools): how should they be shown and deleted? | M5 |
| SQ-13 | Knowledge check needed: the bucket fields read by ST-200 (location, storage class, versioning, hierarchical namespace, soft-delete retention) (KC-160). | M5 |
| SQ-14 | Knowledge check needed: reading and restoring older and soft-deleted generations (KC-160), V4 signed URLs and their longest expiry (KC-161), and the libraries for PDF, audio and video previews (KC-169). | M10 |

## 16. Versions, soft-deleted objects and signed URLs

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| ST-212 | The user MUST be able to preview and download an older version of an object by its generation, under the preview and download rules of sections 6 and 8 (KC-160). | M10 | C, UI |
| ST-213 | When the bucket keeps versions, undo of an overwrite or a delete MUST restore the previous generation if the object is unchanged since, and the confirmations of ST-049 and ST-064 MUST say that the content is restorable. | M10 | C, E |
| ST-214 | A signed URL MUST be offered with an expiry of 15 minutes, 1 hour, 1 day, 7 days or a custom time up to the maximum of KC-161. For several selected files FireCraft creates one URL each and offers **Copy all** (one per line) and **Copy as JSON** (name to URL). | M10 | U, UI |
| ST-215 | A signed URL MUST be signed locally with the connection's service account key, or, by the user's explicit choice, through IAM signing as a service account the user names (KC-161). The dialog names the signing account. | M10 | C, UI |
| ST-216 | A signed URL MUST be handled as a secret: masked until revealed, copied only on an explicit action, never fetched (SEC-031), stored or logged. Its log entry records the object, the expiry and the signing account, and on Production creating one needs a confirmation stating that anyone holding the URL can read the file until it expires. | M10 | U, UI, R |
