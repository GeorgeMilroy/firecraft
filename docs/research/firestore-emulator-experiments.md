# Firestore emulator experiments

**Written:** 2026-12-21 · **Status:** E1 to E29 run on 2026-12-21 against Firebase CLI 15.26.0 and
its Firestore emulator 1.22.0, as the tests
`firestore_facts::a_second_database_in_firebase_json_at_startup` (E1) and
`firestore_facts::the_firestore_emulator_answers_as_the_register_records` (E2 to E29) of the
`emulators` test binary of `firecraft-testkit`

Some entries of the [knowledge register](knowledge-register.md) cannot be settled by reading
documentation: Google does not document the behaviour, or two of its pages disagree. This document
lists the experiments that settle them. An entry that names an experiment here stays **Inferred**,
**Open** or **Contradicted** until the experiment has run, and then becomes **Observed** with the
test that guards it ([QA-011](../specs/012-quality-engineering.md)).

Each experiment is one or a few requests against a Firestore emulator started by the project's own
emulator tests, with a project whose ID begins with `demo-` and the header
`Authorization: Bearer owner` unless the experiment says otherwise. Each becomes an automated test
that records the status, the headers that matter and the body, so the register can quote what was
seen. An experiment never runs against a real project.

## Experiments

- **E1 (KC-321, KC-525): named databases at startup.** Start a suite whose `firebase.json` has two
  `firestore` entries, `(default)` and `named-db`, the second with a rules file. Before any other
  request, call `GET /v1/projects/{p}/databases/named-db/documents`, then
  `GET /emulator/v1/projects/{p}:ruleCoverage`. Record whether `named-db` existed, whether its rules
  were loaded, and the warning the Firebase CLI printed.
  **Seen:** the CLI printed "Cloud Firestore Emulator does not support multiple databases yet.",
  "Did not find a Cloud Firestore rules file specified in a firebase.json config file." and "The
  emulator will default to allowing all reads and writes."; the rule coverage report holds one file,
  `OPEN_RULES`, and writes without a token succeed on both databases, so neither rules file was
  loaded (KC-525). `GET …/databases/named-db/documents` answers 404 `Not Found`, as the same path of
  `(default)` does, so it cannot show whether `named-db` exists; a collection of `named-db` lists as
  `{}` (KC-321). Test `firestore_facts::a_second_database_in_firebase_json_at_startup`.
- **E2 (KC-321): rules of an implicitly created database.** Without a token, call
  `POST /v1/projects/{p}/databases/fresh-db/documents/c?documentId=d` with the body `{"fields":{}}`
  against a database never named before. Record status 200 (open rules) or 403 (closed rules).
  Repeat on `(default)` with no rules file configured.
  **Seen:** 403 PERMISSION_DENIED "false for 'create' @ L5" on `fresh-db`, the same as on
  `(default)`: the closed rules loaded for the project apply to every database (KC-321). `(default)`
  without a rules file could not be set up with one `firestore` entry, since the harness always
  writes rules; E1's suite, in which the CLI loads no rules, shows it open (KC-525). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E3 (KC-321): database IDs the emulator accepts.** Call
  `GET /v1/projects/{p}/databases/Not_A_Valid_ID/documents`. Record whether the emulator refuses an
  ID that production would refuse (KC-522) or creates the database.
  **Seen:** the path as written answers 404 `Not Found`, as it does for `(default)`, so a collection
  of the database was listed (200, `{}`) and a document written to it (200) and read back: the
  emulator accepts and creates `Not_A_Valid_ID` (KC-321). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E4 (KC-526): the Admin API.** Call `GET /v1/projects/{p}/databases` and
  `GET /v1/projects/{p}/databases/(default)`. Record the status and, if it is 200, whether the body
  lists implicitly created databases.
  **Seen:** both answer 404 with the plain-text body `Not Found`: the emulator does not serve the
  Admin API (KC-526). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E5 (KC-121): reads at a past time.** Write `c/d` with `{"v":1}`, wait two seconds, patch it to
  `{"v":2}`, then call `GET …/documents/c/d?readTime=` with a time between the two writes. Repeat
  with a time two hours back and with a time one minute ahead. Record the version returned and each
  error status and message.
  **Seen:** `get` with `readTime` in the query is refused for every time with 400 INVALID_ARGUMENT
  "Only timestamps past epoch are supported.": the emulator reads a query timestamp as 0 (KC-546).
  So the read was also run with `readTime` in the body of `batchGet` and `runQuery`: between the
  writes it returns version 1, two hours back no document, one minute ahead 400 INVALID_ARGUMENT
  "The requested 'read_time' cannot be in the future." (KC-121; the rest is KC-551). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E6 (KC-528): aggregations.** Call `POST …/documents:runAggregationQuery` with `count`, `sum` and
  `avg` over integer, double and string values, and again with six aggregations. Record the results
  (KC-462, KC-463) and whether the request with six is refused (KC-460).
  **Seen:** count 4 beside sum and avg on `n` (5 alone), sum 6.5 as a double over 1, 2.5, 3 and a
  string, avg 6.5 / 3; over integers only sum `integerValue` 4, avg 2.0, `count` with `upTo` 1 gives
  1, unnamed results `field_1` to `field_3`; six aggregations are refused with 400 INVALID_ARGUMENT
  (KC-528, KC-534 to KC-537). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E7 (KC-528): query explain.** Call `POST …/documents:runQuery` with
  `"explainOptions":{"analyze":true}`. Record whether `explainMetrics` comes back, an error comes
  back, or the option is ignored.
  **Seen:** the option is ignored: 200 with the document and no `explainMetrics` (KC-528). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E8 (KC-528, KC-478): preconditions.** Call `PATCH …/documents/c/d?currentDocument.exists=false`
  on a document that exists, then `PATCH` with `currentDocument.updateTime` set to a wrong time,
  then `DELETE` with `currentDocument.exists=true` on a document that does not exist. Repeat the
  three cases as writes in `commit` and in `batchWrite`. Record each status, `status` string and
  message.
  **Seen:** 409 ALREADY_EXISTS, 400 FAILED_PRECONDITION and 404 NOT_FOUND on `patch`, `delete` and
  in `commit`, and codes 6, 9 and 5 per write in `batchWrite`. As written, `batchWrite` named one
  document twice and was refused whole with 400 INVALID_ARGUMENT "the same document cannot be
  written more than once in a single request", so it was run again with the wrong `updateTime` on a
  second document (KC-541). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E9 (KC-035a): the vector encoding.** Write a document whose field `e` is the map
  `{"__type__": "__vector__", "value": [1.0, 2.0]}` in its REST form and read it back. Then call
  `runQuery` with `findNearest` on `e`. Record whether the value is accepted as a vector and the
  shape of what is read back.
  **Seen:** the map is stored and read back unchanged, and `findNearest` returns that document with
  distance 0.5 and not a plain array of the same numbers (KC-531). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E10 (KC-110): restrictions of `showMissing`.** Call `GET …/documents/c?showMissing=true` with
  `orderBy=x`, then with `mask.fieldPaths=x`, then with `recursive=true`. Record which are refused
  and the shape of an entry for a missing document.
  **Seen:** a missing entry holds only `name`; `orderBy` is refused with 400 INVALID_ARGUMENT
  "cannot specify an order when show_missing is true"; the mask is accepted; `recursive=true` is
  accepted and ignored (KC-532). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E11 (KC-523): size limits.** Write a document with a string field of 1.1 MiB. Record whether the
  emulator refuses it, so that the project knows whether emulator tests can prove the size checks
  made before a write.
  **Seen:** refused with 400 INVALID_ARGUMENT "The value of property \"s\" is longer than 1048487
  bytes."; a document of two strings of 600,000 bytes, added, is refused with "maximum entity size
  is 1048576 bytes" (KC-523). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E12 (KC-112): skipped results.** Run `runQuery` with `offset: 2` over five documents. Record
  `skippedResults` in the answers.
  **Seen:** three messages with `skippedResults` 2, 2 and absent: every message but the last carries
  the whole offset (KC-533). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E13 (KC-464): listing without a collection.** Call `documents.list` with `recursive=true` under
  a document that has two subcollections, with and without a collection ID in the path. Record
  which URL forms the emulator accepts and what each returns.
  **Seen:** with a collection ID, that collection's subtree; with a trailing slash (an empty
  collection ID), every collection under the document, and at `…/documents/` the whole database;
  without it, the document itself, and at `…/documents` 404 `Not Found` (KC-538). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E14 (KC-481): a backslash in a field path.** Write a document with a field named `a\b` and
  another named `` a`b ``, naming each in `updateMask.fieldPaths` in its quoted form. Record the
  quoted form the emulator accepts and the one it refuses.
  **Seen:** backslash-backslash and backslash-backtick are accepted and name `a\b` and the backtick
  field; a single backslash before `b` is accepted but names neither `a\b` nor `ab`; unquoted, the
  path is refused with 400 INVALID_ARGUMENT (KC-542). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E15 (KC-484): explicit order with an inequality.** Run a query with an inequality filter on `a`
  and an `orderBy` that begins with `b`. Record whether it runs and the order of the results.
  **Seen:** it runs and returns the documents in order of `b` (KC-543). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E16 (KC-485): a position on the document name.** Run a query ordered by `__name__` with a
  `startAt` cursor holding a `referenceValue`, then one holding a `stringValue`. Record which the
  emulator accepts.
  **Seen:** run more widely than written, as the Firestore specification's refinement asked: only a
  `referenceValue` with the full name is accepted, in cursors, in `==`, `>` and `in` filters and in
  a collection-group query; a `stringValue` with the ID or the relative path is refused with 400
  INVALID_ARGUMENT ("Cursor __key__ value is not a document reference." in a cursor, "__key__ filter
  value must be a Key" in a filter). `__name__` descending is refused with 400 FAILED_PRECONDITION
  "Firestore does not support descending key scans"; a field descending works. Paging by `a` then
  `__name__` with a cursor of both values starts exactly after the first page (KC-544). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E17 (KC-491): range filters and types.** Over a field that holds numbers in some documents and
  strings in others, run `> 5`. Record which documents match.
  **Seen:** `> 5` matches 7 and 10.5 only, and `> "5"` the strings "9" and "abc" only (KC-545). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E18 (KC-465, KC-466): page sizes.** Over 400 documents, call `documents.list` without
  `pageSize`, and `listCollectionIds` without `pageSize` under a document with 400 subcollections.
  Record how many entries one answer holds and whether a `nextPageToken` follows.
  **Seen:** `documents.list` answers 30 documents and a `nextPageToken`; `listCollectionIds` all 400
  IDs and no token (KC-539, KC-540). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E19 (KC-547): document IDs with special characters.** Create documents whose IDs contain `%`,
  `#`, `?`, a space, `+`, `é` and a dot (`a.b`), by `createDocument` with `documentId` and by
  `PATCH` on the percent-encoded path; read each back by `GET` on its encoded path, find each in
  `documents.list` and in a `runQuery` ordered by `__name__`, and name each in a `referenceValue`
  cursor. Record the encoded path form that works, the `name` the answers carry, and any refusal.
  **Seen:** every form works with the ID percent-encoded byte by byte (all but ASCII letters,
  digits and `-._~`); every answer carries the ID unencoded in `name`; list and query return the
  IDs in byte order, and each cursor finds its document; a bare `+` in a path stays `+` (KC-547).
  Test `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E20 (KC-546): a timestamp in the query string.** E5 and E8 showed a `readTime` and a
  `currentDocument.updateTime` in the query read as 0. Call `PATCH …/documents/c/d` and `DELETE`
  with `currentDocument.updateTime` set to the document's own update time, as written and
  percent-encoded, and `commit` with the same precondition in its body. Record each status.
  **Seen:** `patch` and `delete` are refused with 400 FAILED_PRECONDITION "… does not match the
  required base version (0)"; `commit` succeeds (KC-546). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E21 (KC-544, KC-469, KC-465): a descending order on the document name after a field.** Over
  documents with runs of equal `a`, run `orderBy` `a` descending then `__name__` descending, written
  out; page it by two with a `startAt` cursor (`before: false`) of both values, the name as a
  `referenceValue`; run `a` descending then `__name__` ascending, and page it the same way; run
  `orderBy` `a` descending alone with a cursor of two values; call `documents.list` with
  `orderBy=__name__ desc`. Record what is accepted and the order returned.
  **Seen:** `a` then `__name__` descending runs, ties by descending name, and each page starts
  exactly after the one before, inside a run of equal `a` as across runs (KC-562); mixed directions
  run, ties by ascending name, and a cursor pages them the same way (KC-563); a cursor of two
  values after an order of one field is refused with 400 INVALID_ARGUMENT "Cursor has too many
  values." (KC-564); `documents.list` refuses `orderBy=__name__ desc` with 400 FAILED_PRECONDITION
  "Firestore does not support descending key scans" and, run in addition, takes
  `orderBy=a desc, __name__ desc` (KC-565). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E22 (KC-546, KC-551): a read time on each method that pages.** Call `documents.list` with
  `readTime` in the query at a time the collection held fewer documents; `listCollectionIds` and
  `runAggregationQuery` with `readTime` in the body at such a time; `runQuery` over two pages with
  a cursor, writing a document between the pages where the second would find it, the second page
  sent with the first page's `readTime` in its body. Record each status and body.
  **Seen:** `list` refuses the time, as written and percent-encoded, with 400 INVALID_ARGUMENT
  "Only timestamps past epoch are supported." (KC-566); `listCollectionIds` and
  `runAggregationQuery` honour it (KC-567, KC-568); the second `runQuery` page at the first page's
  `readTime` leaves out the new document, which the same page without a `readTime` returns
  (KC-569). How far back a time is accepted stays open (KC-551). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E23 (KC-478): creating a document whose ID exists.** Call `createDocument` with the
  `documentId` of an existing document. Record the status, `status` string and message. The same
  create sent as a `commit` with `currentDocument.exists=false` is E8.
  **Seen:** 409 ALREADY_EXISTS "entity already exists: EntityRef[…]", and the document is
  unchanged (KC-570), as `commit` answers in E8 (KC-541). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E24 (KC-541, KC-480): an edit as one `commit` write.** Send a `commit` of one `update` write
  with `updateMask.fieldPaths` and `currentDocument.updateTime`, whose mask names a changed field,
  a field absent from the body and a nested path `a.b`, over a document with a fourth field; read
  it back; send the same write again with the now stale update time; then mask a field named
  `a.b` with the backtick-quoted path. Record what each changes and what the answers carry.
  **Seen:** the write sets the changed field, removes the absent one, sets `a.b` and keeps `a.c`
  and the fourth field; the answer carries `writeResults[0].updateTime`, which a following `get`
  shows, and `commitTime`; with the stale update time it is refused with 400 FAILED_PRECONDITION
  and nothing changes (KC-571); the quoted path sets the field `a.b` and not `a` → `b`
  (KC-572). Test `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E25 (KC-599, KC-020, KC-321): the admin token against closed rules.** With the harness's
  closed rules loaded, on `(default)`, send a create, an update, a `get`, a `runQuery`, a
  `listCollectionIds` and a delete with `Authorization: Bearer owner`, and the create, the update,
  the `get` and the delete again without a token. Record each status and body.
  **Seen:** every request with the admin token succeeds with 200 and does what it asks; each
  request without a token is refused with 403 PERMISSION_DENIED naming the rule line ("false for
  'create' @ L5", "false for 'create' @ L5, false for 'update' @ L5" for the `PATCH`, "false for
  'get' @ L5", "false for 'delete' @ L5"), and the refused delete leaves the document (KC-599).
  Every other step of the test also works with the admin token under these rules. Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E26 (KC-597, KC-503): a double −0.0 on a round trip.** Write a document with a `commit` of one
  masked `update` write with `currentDocument.updateTime`, whose body, sent as text, holds the JSON
  number `-0.0` as `doubleValue` in a field, an array and a map; write another with +0.0. Read the
  first back with `get`, `batchGet` and `runQuery` and record the raw text of each value; query
  `== 0.0` and `== -0.0`; edit the field from −0.0 to +0.0 with the update time as precondition,
  and write +0.0 again over +0.0, and record the update times.
  **Seen:** every read writes the three values as `0.0`, as it writes +0.0, so the sign is not seen
  over REST (KC-610); each filter returns both documents (KC-611); both writes answer 200 with
  `writeResults[0].updateTime` equal to the earlier update time and a new `commitTime`, and the
  document's update time does not move (KC-612). Whether the real service keeps the sign stays
  open (KC-597). Test `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E27: the create time after a create.** Create a document with a `commit` of one `update` write
  with `currentDocument.exists` false and read it back; update it once with its update time as
  precondition and read it back. Compare the write results, the commit times, `createTime` and
  `updateTime`.
  **Seen:** after the create the write result's update time, `commitTime`, and the `createTime`
  and `updateTime` of the `get` are one time (KC-613); after the update `createTime` stays and
  `updateTime` becomes the new write result's, which equals its `commitTime` (KC-614). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E28 (KC-607): an integer and a double of the same value in equality filters.** In one
  collection write documents whose `n` holds the integer 1, the double 1.0, the integer 2, the
  double 2.5 and the string `"1"`, and documents whose `a` holds `[1]` (integer), `[1.0]` (double)
  and `[2]`, each double sent as a JSON number with its fraction, the body built as text. Run each
  once with an integer and once with a double operand: `n == 1`, `n != 1`, `n in [1]`,
  `n not-in [1]`, `a array-contains 1` and `a array-contains-any [1]`. In another collection
  write the integer 9007199254740993 and the double 9007199254740992.0, and query `==` each way.
  Record which documents each filter returns and how the values read back.
  **Seen:** every filter takes the integer 1 and the double 1.0 as equal, with either operand:
  `==` and `in` return both documents of 1, `!=` and `not-in` return those of 2, 2.5 and `"1"`
  (none without `n`), and both array filters return those of `[1]` and `[1.0]`; the values keep
  their types on a read (KC-616). The integer 2^53 + 1 and the double 2^53 are not equal: `==`
  with each returns only its own document, and the emulator writes that double as
  `9.007199254740992E15` (KC-617). What the real service does stays open (KC-607). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.
- **E29 (KC-615): how the emulator measures a document name against 6 KiB.** For each reading of
  KC-615 (the path below the database, the full resource name, the size of KC-511), build from
  segments of at most 1,500 bytes the path whose name is exactly 6,144 bytes by that reading and
  the one a byte longer, and create a document at each with a `commit` of one `update` write with
  `currentDocument.exists` false; if every one is accepted, go on to twice and ten times the
  limit. Read one accepted long-named document back with `get`, `batchGet` and a `runQuery` on its
  parent.
  **Seen:** the emulator accepts all eight creates with 200, up to a path of 61,440 bytes in 21
  nested collections, and a `batchGet` finds each: it enforces no limit on the name, so it cannot
  tell the readings apart (KC-618). Reading back showed a limit of the emulator's HTTP server: it
  serves a request line of at most 4,096 bytes and answers a longer one with its bare
  `404 Not Found`, so a `get` of the document of 6,145 path bytes and a `runQuery` on its parent's
  URL are not served, while `batchGet` and a query sent to the root with `allDescendants` read it;
  a `get` whose request line is exactly 4,096 bytes answers 200 and one of 4,097 bytes 404
  (KC-619). Which reading Google uses stays open (KC-615). Test
  `firestore_facts::the_firestore_emulator_answers_as_the_register_records`.

## What the emulator cannot settle

- **Composite indexes.** The emulator runs any valid query (KC-523), so the answer for a missing
  index (KC-475) and the form of its link (KC-113) need a real Standard-edition database.
- **Billing.** The emulator does not bill, so KC-504 needs the billing export of a real project.
- **The size of a nested map** (KC-512) and **the answer for a refused `readTime`** (KC-515) need a
  real database, because the emulator does not enforce every production limit and its error texts
  may differ.
- **A database whose Firestore API is off** (KC-472) needs a real Enterprise-edition database and a
  Datastore-mode database.
- **Console addresses** (KC-113) need a person in a signed-in browser.
- **The sign of a zero** (KC-597) needs a real database, because the emulator answers a stored
  −0.0 as `0.0` (KC-610).
- **Equality of an integer and a double** (KC-607) needs a real database, because the emulator's
  answer (KC-616) may not be production's.
- **How the 6 KiB limit on a document name is measured** (KC-615) needs a real database, because
  the emulator enforces no limit on the name (KC-618).
