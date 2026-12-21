# ADR-0017 · Store format 2: sequence numbers that are never reused, and the web passphrase in one transaction

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-21 |
| Accepted | 2026-12-22, by the project owner |

## Context

[ADR-0013](0013-record-envelope-key-generations-and-store-key-layout.md) fixes the bytes of the
store, and [ADR-0005](0005-credential-and-data-protection.md) decides how its keys are protected.
Both were written for the first stage, which keeps three small families, none of them read in
order, and saves no credential on the web.

The second stage keeps the activity log and the undo snapshots, which are read in order and refer
to each other by sequence number, and lets the web app save credentials under a passphrase. A
security reading of the rows that say how these are stored found four places where the two records,
followed to the letter, give a store that can be made to lie or that a crash can leave unreadable:

- **A sequence number given twice.** ADR-0013 gives a new record of a family read in order "one
  more than the highest present". When retention, the size limit or the user has emptied the
  family, the next snapshot takes a number that an older activity entry still names, and undoing
  that entry would write another change's values.
- **Setting a passphrase in steps.** ADR-0013 orders the web's two object stores so that no
  transaction spans them: a key is stored before its records and deleted after them. That holds for
  one family's rewrite. Setting a passphrase replaces every key of the store at once; done in steps,
  a reload or a second tab between two of them finds some families under keys that script can use
  without the passphrase and others under keys that need it, and no single state to return to.
- **Removing a passphrase by sealing everything again.** ADR-0005 has both setting and removing
  re-encrypt the store. Removing deletes every saved credential, because none is kept without a
  passphrase, and what is left needs no new keys: the same keys, stored again as key objects that
  script cannot read, protect it exactly as a store that never had a passphrase.
- **Remote data where other content of the origin can use the keys.** ADR-0005 has the web app
  refuse to save credentials when it is not at the root of its origin. Undo snapshots, activity
  parameters, query history and saved queries hold values read from the user's projects and are in
  the same position.

This record extends the two records where the rows of the second stage now differ from them. It
edits neither. Where they differ, this one holds once it is accepted. The rows are
[LOC-072](../specs/004-local-data.md), [LOC-073](../specs/004-local-data.md),
[SEC-078](../specs/003-security-privacy.md), [SEC-079](../specs/003-security-privacy.md) and
[SEC-130](../specs/003-security-privacy.md).

## Decision

1. **A sequence number is never given twice** within a family and generation. A new record of a
   family read in order takes one more than the highest number ever given there, not the highest
   present (this replaces that clause of ADR-0013's fourth decision). The store keeps the number in
   a record of its own, `_meta/g<m>/highest/<family id>`: a 64-bit unsigned big-endian integer,
   sealed as the other records of ADR-0013's fifth decision are, absent until the family's first
   record, and written in the same batch as each record that takes a number. Deleting records,
   clearing the family and retention never lower or delete it. A migration or rewrite keeps each
   record's number and so keeps it; a replacement of the meta key writes it again under the new
   meta generation.
2. **The store format version becomes 2.** The `highest` record is the one addition to the store's
   own records, and by ADR-0013 their layout changes only with the format version. A build of the
   second stage writes 2 into `_meta/g<m>/format` in the first batch of its migration, after the
   copy kept before a migration is complete. A build of the first stage refuses a store of format
   2, whole and untouched, as ADR-0013's ninth decision says of a version it does not know. A
   store of format 1 holds no family read in order, so that batch writes no `highest` record.
3. **Setting, changing and removing the web passphrase are each one transaction** over every
   object store of the database, carrying the condition that the tab still holds the store. This
   is the one case in which keys and records are written together; ADR-0013's eleventh decision,
   which orders the two object stores without a transaction, stands for every other write. An
   interruption before the transaction commits leaves the store as it was, and one after leaves it
   in its new state.
4. **Setting a passphrase seals the store again** under new family keys, a new index key and a
   new meta key, each family as a new generation and the store's own records as the next meta
   generation. A record found by its natural key therefore gets a new store key, because its suffix
   is computed under the index key; ADR-0013's statement that a record keeps its suffix across
   generations holds for every migration and rewrite, and not for this. A record of a family read
   in order keeps its sequence number, and each family's `highest` record is written again with its
   value.
5. **Setting is offered while the saved records total at most 32 MiB.** The transaction holds
   every record of the store, sealed again in memory before it starts, and a browser gives no
   promise about a larger one. Above the limit the user is shown each family's size and offered to
   delete undo snapshots, query history and usage history first.
6. **Changing a passphrase wraps the same keys again** under a key derived from the new one with
   a new salt; **removing it stores the same keys as key objects that script cannot read**, and
   deletes every saved credential in the same transaction. In neither case is a record sealed
   again (this replaces "or removing" in the last sentence of ADR-0005's fourth decision). A key is
   extractable only for the moment it is wrapped, as ADR-0005 says.
7. **The copy kept before a migration follows the store.** Its keys are wrapped again when the
   passphrase is changed, and setting or removing a passphrase is refused while the copy exists.
   Every deletion that a requirement asks for is also made in the copy, or is not made at all.
8. **Off the root path of its origin the web app saves no family that holds remote data**, beside
   no credential (this widens the consequence that ADR-0005 draws for SEC-079). The activity log is
   the one exception: it is still saved, so that changes to remote data stay possible and stay
   recorded, but its entries hold no values there, and no undo snapshot is captured.

## Consequences

- **A build of the first stage cannot open a store that a build of the second stage has opened.**
  Under ADR-0013 alone it would have refused only the two families whose schema changed. Going
  back to the older build means erasing the store or restoring a backup.
- An entry of the activity log can name a snapshot for as long as both exist, and a number that
  was once a snapshot's is never another's. The `highest` record costs one more sealed value in
  each batch that adds a record to a family read in order.
- The first time a passphrase is set, the page holds every record of the store twice in memory,
  and every change to saved data and every change to remote data waits until the transaction has
  committed or failed. With the limit of 32 MiB this is a matter of seconds.
- A user whose store is larger than the limit must delete history before a passphrase can be set.
  The alternative below removes the limit at the price of a new store layout.
- Removing a passphrase is quick and cannot fail half way; so is changing it.
- **A tab that is unlocked when another tab changes or removes the passphrase keeps working**,
  because its keys did not change. A tab that finds the store under keys it does not hold, because
  another tab set a passphrase, reads and writes nothing more and asks to be reloaded.
- A web app served below the root of its origin keeps a record of what it changed, without the
  values, and cannot undo.
- The byte-exact vector of ADR-0013's tenth decision gains a `highest` record under format 2.

## Alternatives considered

- **Keep "one more than the highest present", and make an entry name its snapshots by a random
  identifier.** Rejected: a family read in order has no natural key, so the identifier would need a
  second family or an index, and the order of the records would no longer be their key.
- **Keep the number in the family's `current` record.** Rejected: ADR-0013 fixes that record at 16
  bytes, and changing its content is the same change of the store format with more that can go
  wrong.
- **Set a passphrase by generations, family after family**, each as an ordinary rewrite, with a
  record that says how far it has come. This has no size limit. Rejected for now: between the first
  and the last family the store is under two sets of keys, so the layout of the `keys` object store
  and what a tab does at open would both change, and a tab that takes the store over half way would
  need the passphrase to finish. It is the way to go if the limit turns out to be in the way, and
  it would need a record of its own.
- **Remove a passphrase by sealing the store again**, as ADR-0005 says. Rejected: it protects
  nothing more, since the credentials are deleted and the other families are held without a
  passphrase under keys of the same kind, and it brings the size limit and the waiting to an action
  that should always be possible.
- **Refuse every change to remote data below the root of the origin**, as in a session that saves
  nothing. Rejected: a team that serves its own copy under a path would lose the app's use, where
  keeping the record of each change without its values costs nothing that other content of the
  origin could use.
