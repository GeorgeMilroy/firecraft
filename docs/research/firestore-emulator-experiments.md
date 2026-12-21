# Firestore emulator experiments

**Written:** 2026-12-21 · **Status:** planned, none run yet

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
- **E2 (KC-321): rules of an implicitly created database.** Without a token, call
  `POST /v1/projects/{p}/databases/fresh-db/documents/c?documentId=d` with the body `{"fields":{}}`
  against a database never named before. Record status 200 (open rules) or 403 (closed rules).
  Repeat on `(default)` with no rules file configured.
- **E3 (KC-321): database IDs the emulator accepts.** Call
  `GET /v1/projects/{p}/databases/Not_A_Valid_ID/documents`. Record whether the emulator refuses an
  ID that production would refuse (KC-522) or creates the database.
- **E4 (KC-526): the Admin API.** Call `GET /v1/projects/{p}/databases` and
  `GET /v1/projects/{p}/databases/(default)`. Record the status and, if it is 200, whether the body
  lists implicitly created databases.
- **E5 (KC-121): reads at a past time.** Write `c/d` with `{"v":1}`, wait two seconds, patch it to
  `{"v":2}`, then call `GET …/documents/c/d?readTime=` with a time between the two writes. Repeat
  with a time two hours back and with a time one minute ahead. Record the version returned and each
  error status and message.
- **E6 (KC-528): aggregations.** Call `POST …/documents:runAggregationQuery` with `count`, `sum` and
  `avg` over integer, double and string values, and again with six aggregations. Record the results
  (KC-462, KC-463) and whether the request with six is refused (KC-460).
- **E7 (KC-528): query explain.** Call `POST …/documents:runQuery` with
  `"explainOptions":{"analyze":true}`. Record whether `explainMetrics` comes back, an error comes
  back, or the option is ignored.
- **E8 (KC-528, KC-478): preconditions.** Call `PATCH …/documents/c/d?currentDocument.exists=false`
  on a document that exists, then `PATCH` with `currentDocument.updateTime` set to a wrong time,
  then `DELETE` with `currentDocument.exists=true` on a document that does not exist. Repeat the
  three cases as writes in `commit` and in `batchWrite`. Record each status, `status` string and
  message.
- **E9 (KC-035a): the vector encoding.** Write a document whose field `e` is the map
  `{"__type__": "__vector__", "value": [1.0, 2.0]}` in its REST form and read it back. Then call
  `runQuery` with `findNearest` on `e`. Record whether the value is accepted as a vector and the
  shape of what is read back.
- **E10 (KC-110): restrictions of `showMissing`.** Call `GET …/documents/c?showMissing=true` with
  `orderBy=x`, then with `mask.fieldPaths=x`, then with `recursive=true`. Record which are refused
  and the shape of an entry for a missing document.
- **E11 (KC-523): size limits.** Write a document with a string field of 1.1 MiB. Record whether the
  emulator refuses it, so that the project knows whether emulator tests can prove the size checks
  made before a write.
- **E12 (KC-112): skipped results.** Run `runQuery` with `offset: 2` over five documents. Record
  `skippedResults` in the answers.
- **E13 (KC-464): listing without a collection.** Call `documents.list` with `recursive=true` under
  a document that has two subcollections, with and without a collection ID in the path. Record
  which URL forms the emulator accepts and what each returns.
- **E14 (KC-481): a backslash in a field path.** Write a document with a field named `a\b` and
  another named `` a`b ``, naming each in `updateMask.fieldPaths` in its quoted form. Record the
  quoted form the emulator accepts and the one it refuses.
- **E15 (KC-484): explicit order with an inequality.** Run a query with an inequality filter on `a`
  and an `orderBy` that begins with `b`. Record whether it runs and the order of the results.
- **E16 (KC-485): a position on the document name.** Run a query ordered by `__name__` with a
  `startAt` cursor holding a `referenceValue`, then one holding a `stringValue`. Record which the
  emulator accepts.
- **E17 (KC-491): range filters and types.** Over a field that holds numbers in some documents and
  strings in others, run `> 5`. Record which documents match.
- **E18 (KC-465, KC-466): page sizes.** Over 400 documents, call `documents.list` without
  `pageSize`, and `listCollectionIds` without `pageSize` under a document with 400 subcollections.
  Record how many entries one answer holds and whether a `nextPageToken` follows.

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
