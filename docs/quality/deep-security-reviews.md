# Deep security reviews for an outside reviewer

Before 1.0, someone who did not write the credential and storage design should review it
([SEC-102](../specs/003-security-privacy.md)). Until then a change that meets a trigger of SEC-101
gets a deep security review by automated reviewers that took no part in writing it, and no second
person has checked any of them. [QA-041](../specs/012-quality-engineering.md) asks for a list of
those changes. This is it: where the outside review can begin, and what it need not take on trust.

It holds every record under [docs/reviews](../reviews/README.md) whose security checklist says that a
deep review was carried out: 71 of the 77 records up to 2027-01-01.

- **Commits** gives the hashes of up to three commits, and else their number and the first one. The
  record names all of them in full.
- **Subject** is taken from the subjects of the commits and, after a colon or where the record names
  them, the parts that the deep review was for.
- **Result** is the record's own. It is of the whole review, not of its security part alone. `fail`
  means that a finding had to be fixed first; a later record that names the same commits says what
  became of it.

## What to know before relying on it

- The list begins with 2026-12-22. Deep reviews before that day took place, but no record of them is
  in the repository ([the review of QA-041](../evidence/QA-041/2026-12-21.md), finding 1), so the
  credentials, the vault, the store and the network adapters as they were first written are in no row
  below, only later changes to them. Three records are of a late review of nine commits of 2026-12-21:
  2027-01-01-3 for the sign-in with Google and the time limits of a request that changes data,
  2027-01-01-4 for the second store format and the web app's store and keys, and 2027-01-01-5 for
  requirements. Each says which state of the code it judged.
- QA-041 asks for the threats considered. 21 of the 71 records list them, or what the reviewer
  looked at. The others answer the lines of the checklist, some with a sentence on what was looked for.
- QA-041 also asks whether the threat model needs updating. Five records say that the reviewer's report
  leaves it open (2026-12-22-4 to 2026-12-22-8), and five say nothing of it (2026-12-30-2,
  2026-12-30-3, 2026-12-31, 2026-12-31-2 and 2026-12-31-4).
- Each record ends with what was not checked. In many that includes a real Google account, the real
  keychain, a real browser, macOS or Linux.
- The records that name credentials, a sign-in, the vault, the passphrase or the saved data as what
  the deep review was for are, of 2026-12-22, numbers 2 to 6, 8 to 10, 12, 14 and 18, and
  2026-12-28-2, 2026-12-31-2, 2026-12-31-4 and 2027-01-01 to 2027-01-01-6. These say only that they
  are a deep review, and their commits change the same things: 2026-12-25-2 to 2026-12-25-6,
  2026-12-26 and 2026-12-27-2.
- QA-041 asks for the tests added as well. Most records do not name them.
- Eight records speak of a change of the threat model in
  [spec 003](../specs/003-security-privacy.md). 2026-12-23, 2026-12-23-2 and 2026-12-23-3 did so for
  T6, which names the activity log, undo and **Restore anyway** now, and 2026-12-23-10 for T4, which
  names documents that cannot be read. 2026-12-28 did so for the machine that runs the checks, and
  says that the change was reviewed. 2026-12-23-11 wants it extended before the second desktop
  program, the one on the new interface, is released. That is still open on 2027-01-01: the threat
  model does not name that program. 2026-12-23-12 repeats the point. 2027-01-01 corrects T13 and names
  a store on a network drive among the remaining risks, and 2027-01-01-2 corrects T13 and T21.

## The list

| Date | Record | Commits | Subject | Result |
| --- | --- | --- | --- | --- |
| 2026-12-22 | [2026-12-22](../reviews/2026-12-22.md) | `1c25a69f`, `1ef0aa8b` | Firestore queries, aggregations and reads: parsers of outside input | fail |
| 2026-12-22 | [2026-12-22-2](../reviews/2026-12-22-2.md) | `f692d8e3`, `9c9245c1`, `e40b4934` | Firestore reads through commands, the record families of the second stage, a connection's resource scope: the HTTP scope, parsers and the store | fail |
| 2026-12-22 | [2026-12-22-3](../reviews/2026-12-22-3.md) | 9, from `24b451e9` | Firestore queries on many targets, saved names, usage and session, confirmations of weakening changes: the store, the HTTP scope and parsers of answers | pass with findings |
| 2026-12-22 | [2026-12-22-4](../reviews/2026-12-22-4.md) | `4b2d6e69`, `458ec0f7` | The passphrase of the web app and the confirmation of a change that weakens a protection: the vault and the store | pass with findings |
| 2026-12-22 | [2026-12-22-5](../reviews/2026-12-22-5.md) | `3f6210c3`, `aef911af`, `911316e2` | Saved queries and their history, the GPUI theme and components: a parser of an imported file and the store | fail |
| 2026-12-22 | [2026-12-22-6](../reviews/2026-12-22-6.md) | 8, from `90cd2b8a` | Where a confirmation is judged, the copy before a migration, a credential kept inside its project: the vault, the store, the HTTP scope and parsers | pass with findings |
| 2026-12-22 | [2026-12-22-7](../reviews/2026-12-22-7.md) | 6, from `9b3167dd` | Confirmation of large reads, saved queries and the GPUI components: a parser of a file | pass |
| 2026-12-22 | [2026-12-22-8](../reviews/2026-12-22-8.md) | `b4ce5915` | The GPUI shell, Home, adding a connection and its overview: credentials, sign-in, links and files | fail |
| 2026-12-22 | [2026-12-22-9](../reviews/2026-12-22-9.md) | `c4dde5f7`, `a70c2257`, `5a320cd1` | Values that are edited, a sign-in nobody answers, the compact layout: sign-in, its tokens and a parser | fail |
| 2026-12-22 | [2026-12-22-10](../reviews/2026-12-22-10.md) | 6, from `b4ce5915` | The screens of record 8 with their corrections: the decisions of a sign-in | pass with findings |
| 2026-12-22 | [2026-12-22-12](../reviews/2026-12-22-12.md) | `3216f140`, `1bb0f305` | The erasure of the stack that the derivation of the web vault's key used, and tests of refusals and debug forms: the vault and a parser of outside input | pass with findings |
| 2026-12-22 | [2026-12-22-13](../reviews/2026-12-22-13.md) | `520a456b` | Browsing Firestore in the GPUI interface: data of the service parsed for display | fail |
| 2026-12-22 | [2026-12-22-14](../reviews/2026-12-22-14.md) | `8ce0db9a` | Settings, unlocking, the first start and the palette: the vault screens and the reading of a settings file | fail |
| 2026-12-22 | [2026-12-22-15](../reviews/2026-12-22-15.md) | `520a456b`, `f5df4a33` | Browsing Firestore, with the corrections of record 13: the display of the service's data | pass with findings |
| 2026-12-22 | [2026-12-22-16](../reviews/2026-12-22-16.md) | 7, from `ef72ea70` | Firestore, Settings and unlocking joined in the GPUI interface, and what is said before data is deleted | pass with findings |
| 2026-12-22 | [2026-12-22-17](../reviews/2026-12-22-17.md) | `cce2fbfd`, `dd8f7ff2`, `1adacaa9` | Keys of a Mac, the time limit of the required checks, a large read asked about after an open dialog: the workflow and the confirmations | pass with findings |
| 2026-12-22 | [2026-12-22-18](../reviews/2026-12-22-18.md) | 5, from `b8981b0e` | Reading a normalized passphrase, and the scan for addresses in the built site: the passphrase and the scan | pass with findings |
| 2026-12-22 | [2026-12-22-19](../reviews/2026-12-22-19.md) | `a9c32b15` | The query builder: the reading of pasted text | fail |
| 2026-12-22 | [2026-12-22-20](../reviews/2026-12-22-20.md) | `a9c32b15`, `87f44eec`, `c77d72e9` | The query builder's corrections, and hosts before a packed text: the scan of the built site | pass with findings |
| 2026-12-22 | [2026-12-22-23](../reviews/2026-12-22-23.md) | `c9c76fd6`, `c0d7bd4d` | Saved queries and their history in the GPUI interface: the way from a saved query to the connection it runs on | pass with findings |
| 2026-12-23 | [2026-12-23](../reviews/2026-12-23.md) | `8746524d` | Changing Firestore documents, the log of each change and undo, in the engine | fail |
| 2026-12-23 | [2026-12-23-2](../reviews/2026-12-23-2.md) | `834202cc`, `c9926493`, `6b13a28e` | What cannot be undone is asked about first, and undo restores only what was shown | pass with findings |
| 2026-12-23 | [2026-12-23-3](../reviews/2026-12-23-3.md) | `08b0f7ef`, `87f7dfcf` | Undo of an overwrite field by field, and the question before large reads | pass with findings |
| 2026-12-23 | [2026-12-23-4](../reviews/2026-12-23-4.md) | `8746524d`, `c1077f64`, `c119f6b9` | The change of documents again, with the answer to a large read kept apart from that to the change | pass with findings |
| 2026-12-23 | [2026-12-23-5](../reviews/2026-12-23-5.md) | `9f874b5a` | The texts that confirm a large read, in any order | pass with findings |
| 2026-12-23 | [2026-12-23-6](../reviews/2026-12-23-6.md) | `7e7128b6` | Editing, creating, duplicating, deleting and undoing documents in the GPUI interface | fail |
| 2026-12-23 | [2026-12-23-7](../reviews/2026-12-23-7.md) | `05eb4268` | The corrections of record 6: decide once, and on what was shown | pass with findings |
| 2026-12-23 | [2026-12-23-8](../reviews/2026-12-23-8.md) | `820cbcd2` | Decisions that are kept, and naming what is undone and what is left | pass with findings |
| 2026-12-23 | [2026-12-23-9](../reviews/2026-12-23-9.md) | `7e7128b6`, `9e34bd40`, `4cd33a4d` | The editing screens as a whole, with the undo of the change that was named | pass with findings |
| 2026-12-23 | [2026-12-23-10](../reviews/2026-12-23-10.md) | `899a0dea` | Documents shown beside one that cannot be read | pass with findings |
| 2026-12-23 | [2026-12-23-11](../reviews/2026-12-23-11.md) | `e3cd9e9b`, `3d349594` | The new interface started as a second desktop program | pass with findings |
| 2026-12-23 | [2026-12-23-12](../reviews/2026-12-23-12.md) | `6ac50c53` | The self-test of the desktop program passes only on a frame that was read back | pass |
| 2026-12-23 | [2026-12-23-13](../reviews/2026-12-23-13.md) | `899a0dea`, `bdb41982` | Documents beside an unreadable one again, and an action on everything judged again before it is sent | pass with findings |
| 2026-12-23 | [2026-12-23-14](../reviews/2026-12-23-14.md) | 7, from `bce37859` | The Activity view, changing a field in several documents, settings for Undo and for changes on Production | pass with findings |
| 2026-12-23 | [2026-12-23-15](../reviews/2026-12-23-15.md) | 4, from `703dee68` | Looking up what became of a change by its entry in the log | pass with findings |
| 2026-12-23 | [2026-12-23-16](../reviews/2026-12-23-16.md) | `f141aef9`, `9e955dcb`, `1a500199` | Telling a change by the documents as read, also when the log cannot | pass with findings |
| 2026-12-23 | [2026-12-23-17](../reviews/2026-12-23-17.md) | `118bda63`, `627b8d04`, `9f51e754` | The required checks run in parts side by side, in `xtask` and the workflows | pass with findings |
| 2026-12-23 | [2026-12-23-18](../reviews/2026-12-23-18.md) | `21d4175a`, `38afd8f3` | Artifacts and text downloaded from another job, in `xtask` and the workflows | pass with findings |
| 2026-12-23 | [2026-12-23-19](../reviews/2026-12-23-19.md) | `70076545` | What became of a change where others came between | pass with findings |
| 2026-12-24 | [2026-12-24](../reviews/2026-12-24.md) | `ba3a7135`, `cad36b4a` | Names of a downloaded test report printed escaped, and the look-up of a change that others wrote over | pass with findings |
| 2026-12-24 | [2026-12-24-2](../reviews/2026-12-24-2.md) | `a8f27920`, `8575baa0`, `2695f4ce` | Going to a path, sorting on the server, arranging columns and Find | pass with findings |
| 2026-12-24 | [2026-12-24-3](../reviews/2026-12-24-3.md) | 12, from `e929babe` | The work of record 2 with its corrections: paths, pasted text, saves without an answer | fail |
| 2026-12-24 | [2026-12-24-4](../reviews/2026-12-24-4.md) | 19, from `e929babe` | The same package as a whole, with the corrections of record 3 | pass with findings |
| 2026-12-24 | [2026-12-24-5](../reviews/2026-12-24-5.md) | 20, from `2ddabfbc` | Tabs, panes and the saved session, peeking at a document, closing with unsaved edits | pass with findings |
| 2026-12-24 | [2026-12-24-6](../reviews/2026-12-24-6.md) | 20, from `4c56fc82` | Queries on several targets, query files, saved queries in the settings file | pass with findings |
| 2026-12-25 | [2026-12-25](../reviews/2026-12-25.md) | 4, from `a71c1ff2` | Never acting in one project on what was read of another, and results after a broken refresh | pass with findings |
| 2026-12-25 | [2026-12-25-2](../reviews/2026-12-25-2.md) | 24, from `fee5aad0` | Look-up and undo only where a change was sent, limits of the log, read-only marks, a service account key saved in the browser under the passphrase | pass with findings |
| 2026-12-25 | [2026-12-25-3](../reviews/2026-12-25-3.md) | 15, from `06b285bf` | Sign-out of the named connections only, the web page's start, the lock and the store between browser tabs | pass with findings |
| 2026-12-25 | [2026-12-25-4](../reviews/2026-12-25-4.md) | `afdee487`, `f7c6bea7`, `56744c63` | Changes stopped when the lock does not come back, and what Google answered when a sign-out fails after it | pass with findings |
| 2026-12-25 | [2026-12-25-5](../reviews/2026-12-25-5.md) | 10, from `0765318e` | Openings of the store that are dropped or cancelled, late keychain writes, erasing after Ctrl+C | pass with findings |
| 2026-12-25 | [2026-12-25-6](../reviews/2026-12-25-6.md) | 24, from `0690ae70` | Late answers of the keychain, copying and pasting blocks of cells | pass with findings |
| 2026-12-26 | [2026-12-26](../reviews/2026-12-26.md) | 43, from `4dd5b992` | The usage history, waiting requests, showing the open window on a second start, taking the saved data over from another tab | pass with findings |
| 2026-12-27 | [2026-12-27-2](../reviews/2026-12-27-2.md) | 32, from `f2d31a9a` | Questions asked anew when a connection changes, what signing out removes, paging back | pass with findings |
| 2026-12-27 | [2026-12-27-3](../reviews/2026-12-27-3.md) | 47, from `d4963137` | Opening a web address, documents and values saved to and loaded from files, how values are shown | pass with findings |
| 2026-12-28 | [2026-12-28](../reviews/2026-12-28.md) | 115, from `a5471f8b` | Editing and selecting in the tree view, and what a deletion leaves out | pass with findings |
| 2026-12-28 | [2026-12-28-2](../reviews/2026-12-28-2.md) | 66, from `afd65221` | Tokens and who is told of their state, answers of a server, writes and undo from the panels, and the checks: `auth`, `xtask`, `deny.toml` and `Cargo.toml` | pass with findings |
| 2026-12-28 | [2026-12-28-3](../reviews/2026-12-28-3.md) | 22, from `ca572264` | When the trace calls a requirement verified, and editing in the panels: the reading of test reports and `xtask` | pass with findings |
| 2026-12-29 | [2026-12-29](../reviews/2026-12-29.md) | 38, from `d85265ce` | Panels of a collection, and the timing tests and time limits: `.config/` and `xtask` | pass with findings |
| 2026-12-29 | [2026-12-29-2](../reviews/2026-12-29-2.md) | 66, from `a9e475e9` | Pasting in panels, and what the full check keeps from its programs: `.config/` and `xtask` | pass with findings |
| 2026-12-30 | [2026-12-30](../reviews/2026-12-30.md) | 96, from `091dd61c` | The Google Cloud CLI for an imported connection, the texts of a settings file, the new interface in the web page: also `xtask`, `deny.toml` and the manifests | pass with findings |
| 2026-12-30 | [2026-12-30-2](../reviews/2026-12-30-2.md) | 31, from `6c20af69` | The texts and resources of a settings file, and `xtask` | pass with findings |
| 2026-12-30 | [2026-12-30-3](../reviews/2026-12-30-3.md) | 24, from `dd3b651d` | Read-only marks and names of a settings file | pass with findings |
| 2026-12-31 | [2026-12-31](../reviews/2026-12-31.md) | 9, from `19c00666` | A blank or odd default database in a settings file | pass with findings |
| 2026-12-31 | [2026-12-31-2](../reviews/2026-12-31-2.md) | 10, from `ed26c060` | What a clean-up of saved data leaves out when a kind of it is refused | pass with findings |
| 2026-12-31 | [2026-12-31-4](../reviews/2026-12-31-4.md) | 10, from `e0718b41` | Removing a connection and signing an account out while saved data cannot be read, and changes without an undo | pass with findings |
| 2027-01-01 | [2027-01-01](../reviews/2027-01-01.md) | 43, from `3bcfde62` | What the CLI writes to standard error, the question for the canonical origin, the count of seals, a link at FireCraft's own folder, and the checks: `xtask` and `Cargo.toml` | pass with findings |
| 2027-01-01 | [2027-01-01-2](../reviews/2027-01-01-2.md) | 28, from `9ac5e214` | Corrections after the late reviews below: a sign-out beside a sign-in, redirects of a change, a store that the browser closed, the erasure of plaintext; also `Cargo.lock` and `xtask` | pass with findings |
| 2027-01-01 | [2027-01-01-3](../reviews/2027-01-01-3.md) | `7d7f58bb`, `1956fcf4` | Late review: the sign-in with a Google account, signing out, and the time limits of a request that changes data | pass with findings |
| 2027-01-01 | [2027-01-01-4](../reviews/2027-01-01-4.md) | `95d458d4`, `f2444f9e`, `0ed35aa7` | Late review: the second store format with its migration, the settings file, the web app's store and its keys | pass with findings |
| 2027-01-01 | [2027-01-01-5](../reviews/2027-01-01-5.md) | 4, from `1ca97f56` | Late review: requirements on storage, the web vault, jobs and undo | pass with findings |
| 2027-01-01 | [2027-01-01-6](../reviews/2027-01-01-6.md) | 13, from `c02e4c00` | What is read of a stored record that is malformed, the macros of GPUI, the CLI's networking and the browser's answer on keeping the data: also `xtask` and `Cargo.toml` | pass with findings |

## Records that are not in it

- Five say that no deep review was needed: 2026-12-22-11, 2026-12-22-21, 2026-12-22-24, 2026-12-27
  and 2026-12-31-3.
- 2026-12-22-22 leaves the deep review to the record after it, which is in the list.

A new record of a deep review adds its row here in the same change.
