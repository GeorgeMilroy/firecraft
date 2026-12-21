# ADR-0018 · The stored form of the web vault, and store format 2 for every store

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-21 |
| Accepted | 2026-12-22, by the project owner |

## Context

[ADR-0005](0005-credential-and-data-protection.md) decides that on the web, once a passphrase is
set, the store's keys and saved service account keys exist at rest only wrapped under a key derived
from the passphrase with Argon2id.
[ADR-0013](0013-record-envelope-key-generations-and-store-key-layout.md) fixes the bytes of the
store and the names under which the web keeps its keys.
[ADR-0017](0017-store-format-2-sequence-numbers-and-the-web-passphrase-in-one-transaction.md)
introduces store format 2 and makes setting, changing and removing the passphrase one transaction
each.

None of the three fixes the bytes of the vault itself: the cost of the derivation, how the salt and
the cost are kept, how a key is wrapped and bound to its name, and where a saved service account
key is kept. Two builds that follow the rows could not open each other's vault, and no test could
say which is right. Three further gaps lead to a store that one build cannot read or that loses
data:

- ADR-0017 brings a store to format 2 only through the first migration of the second stage. A
  store that a build of that stage creates, or one that holds nothing to migrate, would stay at
  format 1 while it gains families read in order, which a build of the first stage would then open
  as its own.
- Setting a passphrase seals every record again (ADR-0017, decision 4). A record set aside as
  unreadable, a family refused as newer or unknown, and a family with a migration under way cannot
  be sealed again, and the one batch would delete them, which the rows forbid.
- A family whose first record is written after the passphrase was set needs a new key, and the key
  that could wrap it is not kept after unlocking (ADR-0005, decision 4). Asked for in the middle of
  a change to remote data, the passphrase would hold that change up behind a prompt.

This record extends the three records and edits none. Once it is accepted it holds where they
differ, and these are all the places:

- It fixes what ADR-0005's fourth decision leaves open in "a wrapping key is derived from the
  passphrase with Argon2id" and "exist at rest only wrapped under it". That decision's sentence
  "saving another credential asks for the passphrase again" stands, narrowed by decision 5 below
  to saving a credential, a new generation and a new meta key.
- It adds two names to those of ADR-0013's eleventh decision for the object store `keys`
  (`passphrase` and `signer/<credential id>`), and replaces the value 1 that ADR-0013's fifth
  decision writes into a new store's `format` record by 2 in builds of the second stage.
- It changes when a key is made on the web under a passphrase. ADR-0013's third decision makes
  the key of a generation "when that generation is first written"; decision 5 below makes the key
  of generation 1 of every family the build knows when a passphrase is set and at every unlock.
  Without a passphrase the third decision stands.
- It makes one exception to the clean-up of ADR-0013's eleventh decision, in which the next start
  removes "a key without records": under a passphrase, the key of generation 1 of a family that
  has no `current` record is kept (decision 5, LOC-067).
- It widens ADR-0017's second decision, "A build of the second stage writes 2 into
  `_meta/g<m>/format` in the first batch of its migration", to every store such a build creates or
  opens, and adds to ADR-0017's fourth decision a condition under which setting is refused.
- It adds a second case to ADR-0017's third decision, which calls setting, changing and removing
  the passphrase "the one case in which keys and records are written together": on the web, a
  deletion that must also remove the copy kept before a migration (LOC-073) is one transaction
  over the records, the keys and the copy as well.

The rows are [SEC-078](../specs/003-security-privacy.md),
[SEC-129](../specs/003-security-privacy.md), [SEC-130](../specs/003-security-privacy.md),
[LOC-064](../specs/004-local-data.md), [LOC-067](../specs/004-local-data.md) and
[LOC-072](../specs/004-local-data.md).

## Decision

1. **The cost.** A passphrase is always set and changed with Argon2id version 0x13 (19), 65,536
   KiB of memory, 3 passes, 1 lane and 32 bytes of output. A stored cost below 65,536 KiB or below
   3 passes is refused before anything is derived, as SEC-078 already says. A stored cost above
   262,144 KiB or above 12 passes is refused in the same way, with
   `vault.passphrase.cost_too_high`: no build sets one, and a record changed by someone else
   could otherwise keep a tab deriving for as long as its numbers say. A later build that sets a
   cost above these bounds makes a store that this build refuses, as it refuses a newer format.
2. **The `passphrase` record** is kept in the object store `keys` under the name `passphrase`, as
   the bytes of the UTF-8 JSON text
   `{"formatVersion": 1, "kdf": "argon2id", "version": 19, "memoryKiB": <n>, "passes": <n>, "lanes": <n>, "salt": "<salt>"}`,
   where the salt is 16 bytes written as base64url without padding and the numbers are whole
   decimal numbers. It is not sealed, because nothing can be opened before it is read. A record
   that is not exactly of this form (a member missing, unknown or named twice, an unknown
   `formatVersion`, `kdf` or `version`, a salt of another length, `lanes` other than 1) is refused
   with `vault.passphrase.record_unreadable` before anything is derived, and nothing is changed.
   Whoever can change the record can only make unlocking fail: a cost or a salt changed by
   someone else derives a key that unwraps nothing. Which of the two failed, the record or the
   passphrase, is told by the record's form alone: a record of this form whose derived key does
   not unwrap the index key is a wrong passphrase.
3. **A wrapped key** is kept in `keys` under the name ADR-0013 gives it (`family/<family
   id>/g<generation>`, `index`, `meta/g<m>`), as 12 bytes of IV from the `Random` port followed by
   the output of WebCrypto's `wrapKey` with the format `raw` and AES-GCM with a 128-bit tag under
   the derived key: 60 bytes, since every key it wraps is 256 bits long, the HMAC-SHA-256 index
   key included, which is generated with the length 256 given and not with WebCrypto's default
   for HMAC, the block size of the hash (512 bits, KC-600). The additional data is two parts
   framed as LOC-011
   frames a part, each preceded by its length in bytes as a 32-bit unsigned big-endian integer: the
   ASCII label `firecraft/v1/wrapped-key` (24 bytes) and the key's name in `keys` (UTF-8). A wrapped
   key moved to another name fails to unwrap. The label's first length, 24, can never be the first
   length of a record's associated data, which is always 1 (ADR-0013, decision 2), so neither can
   be taken for the other. A key is unwrapped as a key that script cannot read: AES-GCM for
   `encrypt` and `decrypt` for a family or meta key, HMAC-SHA-256 for `sign` and `verify` for the
   index key.
4. **A saved service account key** is kept in `keys` under `signer/<credential id>`, the
   credential's ID as its 36-character text, as 12 bytes of IV followed by AES-GCM `encrypt`, with
   a 128-bit tag, of the key's PKCS #8 bytes under the derived key, with the additional data of
   decision 3 built from that name. At unlock it becomes a signing key that script cannot read, by
   `unwrapKey` with the format `pkcs8` (RSASSA-PKCS1-v1_5 with SHA-256, for `sign` alone), so its
   bytes are never decrypted into script's reach. Its record in the `credentials` family keeps the
   account, the project and the key's ID as on desktop; the record's sealed form of the key on the
   web names a key object and holds nothing of the key (ADR-0005). The key is written to `keys`
   before its record, and deleted after the record, or in the same transaction where one
   transaction holds both.
5. **Keys for every family at set and at unlock.** Setting a passphrase, and every unlock, makes
   and wraps, while the derived key is at hand, the key of generation 1 of every family the build
   knows that has no key yet: a family that has never held a record, or one that a newer build
   added. Such a key is kept while the family has no `current` record. After an unlock the
   passphrase is asked for again only to save a credential, to migrate or rewrite a family into a
   new generation and to replace the meta key. A change that needs a new key and is not given the
   passphrase, because the user closed the prompt, fails with `vault.passphrase.required` and
   changes nothing. No change to remote data waits on such a prompt, because the keys of the
   activity log and of the undo snapshots exist from the unlock.
6. **A test vector.** The conformance suite holds a vector of the stored form, beside the store's
   (LOC-065): a passphrase, a salt, the derived key, one family key with its name, its IV and its
   wrapped bytes, and the `passphrase` record's text. The derivation is also checked against the
   vectors of RFC 9106. The vector's bytes are made when the code is written, by one
   implementation, and reproduced by a second.
7. **The order at start on the web.** A tab reads the `passphrase` record. When there is none, the
   tab is in the state without a passphrase and asks for the store's Web Lock at once. When there
   is one, the tab is locked: it neither asks for the lock nor holds it, reads no record of the
   store and raises no epoch. Once it is unlocked it asks for the lock, and raises the epoch
   (ARC-045) in the transaction in which it takes the store. A second unlocked tab offers to take
   the store over, as any second tab does.
8. **Setting is refused while the store is not clean**: while any record is set aside as
   unreadable (LOC-015), any family is refused (LOC-023) or any family has a `next` record
   (LOC-021). The one batch of the setting therefore deletes nothing that it could not seal again.
   A writer that waited while the passphrase was set prepares its batch only after that batch has
   committed or failed, under the keys then live.
9. **Format 2 for every store of the second stage.** A build of the second stage writes format 2
   in the first batch of a store it creates, and brings every store of format 1 it opens to format
   2 before it writes anything else, whether or not the store holds a family to migrate, once the
   copy kept before a migration is complete. The program that holds the store does this, the CLI
   as well as the app.

## Consequences

- Two builds read each other's vault, and the vector of decision 6 shows it on both platforms.
- The `passphrase` record shows, without the passphrase, that a passphrase is set and at what
  cost. The cost is the same for every user of a build, so it reveals nothing of the user.
- A record of the store can never be taken for a wrapped key, or the reverse, even if a key were
  ever used for both.
- Setting a passphrase may wait until a migration settles or the user has dealt with unreadable
  records. The message says which, and what to do.
- Every family the build knows has a key from the first unlock, so the first entry of the activity
  log never waits for the passphrase. A family that a newer build adds gets its key at the next
  unlock.
- A store created by a build of the second stage can no longer be opened by a build of the first,
  even before it holds anything that the first could not read, as ADR-0017 already accepts for a
  migrated store.
- On the web, a deletion that must also remove the copy kept before a migration (LOC-073) is,
  like setting, changing and removing the passphrase, one transaction over the records, the keys
  and the copy, carried by one port operation (ARC-024). ADR-0017's third decision called setting,
  changing and removing the one case of such a transaction; these deletions are a second.

## Alternatives considered

- **A version byte before each wrapped key**, as the browser prototype of LOC-059 wrote. Rejected:
  the `passphrase` record already carries `formatVersion`, and every key in `keys` is wrapped by
  the same rule.
- **The name alone as additional data.** Rejected: the label adds 28 bytes of additional data,
  which is not stored, so it costs no space, and it keeps a wrapped key from ever being read as a
  record under a key used for both.
- **A higher cost, or a cost measured on the device at set.** Rejected: a page derives on one
  thread, and the cost the prototype measured in each browser (KC-410) is the one known to work
  there. A later build may raise it within the bounds of decision 1, since every derivation reads
  the cost from the record.
- **No upper bound on the stored cost.** Rejected: the record is not sealed, so anything that can
  write to the store could set a cost that no page finishes, and the user could not tell that
  from a slow device.
- **Ask for the passphrase whenever a family first needs a key.** Rejected: it would hold a change
  to remote data behind a prompt between its activity entry and its request.
- **Seal again what can be read and leave the rest under the old keys.** Rejected: the store would
  be under two sets of keys, which ADR-0017 rules out.
- **Write format 2 only with the first migration**, as ADR-0017 says. Rejected: it leaves stores
  that gain families read in order at format 1.
