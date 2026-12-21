# ADR-0005 · Device-bound keys protect everything saved

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

FireCraft saves two kinds of sensitive material: credentials (service account private keys, refresh
tokens) and local data that can contain copies of the user's remote data (undo snapshots, saved
queries with literal values). The product promise is that both are secure on the device.

Platforms differ in what they offer:

- **Desktop** operating systems have a keychain that releases a secret only to the signed-in user.
  Keychains are meant for small secrets; Windows in particular is believed to limit the size of a
  stored item to a few kilobytes (KC-083), which a service account key can exceed.
- **Browsers** have no keychain. They have WebCrypto keys that can be marked non-extractable:
  script can use such a key to encrypt, decrypt or sign, but cannot read its bytes, and the key
  object can be kept in IndexedDB (KC-084). Three properties of the browser shape the design:
  - The key object lives in the same browser profile as the data it protects. Someone who copies
    the profile has both.
  - Any script running on the same origin can use the key, although it cannot read it.
  - A non-extractable key cannot be wrapped or derived from: wrapping needs an extractable key, and
    derivation needs key material that a page can only import from bytes it holds (KC-091).

Among the tools reviewed, documented practice ranges from plain files to OS-level encryption, and
several do not say ([competitive analysis](../research/competitive-analysis.md)).

## Decision

1. **Everything saved is encrypted** with AES-256-GCM under a key that belongs to its record
   family, with associated data that binds each record to its place
   ([spec 004](../specs/004-local-data.md)). Names used for lookups are stored only as HMAC-SHA-256
   values under a separate index key. Credentials are records like any other, in their own family.
2. **On desktop** each installation has one random 256-bit **device-bound key**, created on first
   run and held only in the OS keychain, on this device. Family keys and the index key are derived
   from it with HKDF-SHA-256, using the labels `firecraft/v1/family/<family>` and
   `firecraft/v1/index`. [ADR-0013](0013-record-envelope-key-generations-and-store-key-layout.md)
   extends the family label with a generation and adds a label for the store's own records. An optional passphrase can wrap the device-bound key (SEC-004).
3. **On the web without a passphrase**, the family keys and the index key are generated inside
   WebCrypto as non-extractable keys and kept as key objects in IndexedDB. Credentials are not
   saved in this mode: a service account private key is imported as a non-extractable signing key
   and lives until the tab closes.
4. **On the web with a passphrase**, a wrapping key is derived from the passphrase with Argon2id.
   The family keys, the index key and saved service account keys then exist at rest only wrapped
   under it. They are extractable only for the moment they are wrapped, and are unwrapped as
   non-extractable keys. After unlocking, the wrapping key is discarded, so saving another
   credential asks for the passphrase again. Setting or removing a passphrase re-encrypts the store
   under new keys (SEC-078).
5. **Nonces** are 96 random bits. A family key is replaced before it has sealed 2^32 records
   (LOC-012). ADR-0013 sets the working bound at 2^31, inside this one.
6. `gcloud` credentials are never copied in. FireCraft asks `gcloud` for a short-lived token when it
   needs one (SEC-010).
7. Access tokens, including ones the user pastes, are never saved.

The `store` crate never handles the bytes of the device's keys. It hands plaintext and associated
data to the `KeyProtector` port and stores what comes back. A service account's private key is a
credential, not one of the device's keys: on the web only the `Signer` adapter holds it, as a key
object that script cannot read; on desktop the `Signer`'s sealed form is the key's PKCS #8
encoding (ADR-0014), which passes in buffers that erase themselves through `auth`, the engine and
the store, and is written only inside a sealed `credentials` record (ARC-023).

### Why random nonces are safe here

With random 96-bit nonces, the chance that any two of *n* records sealed under one key share a
nonce is about n² / 2^97. At the replacement threshold of 2^32 records that is 2^-33. A family that
wrote a checkpoint every ten seconds for ten years would seal about 2^25 records. A counter would
avoid the bound altogether, but it needs a stored value updated in step with every write, which the
browser's store cannot do reliably together with asynchronous encryption (ARC-024, KC-089).

## Consequences

- The record format and the `store` code are the same on both platforms. Where keys come from
  differs, behind two ports.
- Keychain size limits do not matter: the keychain holds 32 bytes.
- On desktop, copying the store to another machine yields only ciphertext, and erasing the key
  erases everything.
- **On the web without a passphrase, encryption adds little at rest**, because the keys are in the
  same profile as the data. It is kept so that one code path serves both modes. This is the reason
  credentials are not saved without a passphrase, and it is stated to the user
  (spec 003, section 13).
- **On the web, other content on the same origin can use the keys.** The web build therefore needs
  an origin of its own (REL-030) and refuses to save credentials when it is not at the root of its
  origin (SEC-079).
- **Losing the key or the passphrase loses the saved credentials**, by design (LOC-016). Settings
  export and re-adding credentials is the path to a new machine.
- On the web, all cryptography goes through WebCrypto, which is asynchronous; the storage port is
  asynchronous on both platforms to match.
- This protects data at rest. It does not protect against code running as the user, on either
  platform, or against a compromised web host. A passphrase narrows the first; nothing in the app
  can remove the second.
- The web design rests on behavior that is recorded as Inferred (KC-084, KC-089, KC-091). It is
  built as a prototype and those entries are verified before the web vault is written (LQ-4 in
  spec 004).

## Alternatives considered

- **Store each credential as its own keychain item.** Simple and conventional. Rejected because of
  item size limits on Windows, no equivalent on the web, and because it would leave the rest of the
  local data unencrypted.
- **Encrypt only credentials, leave other local data in the clear.** Rejected: undo snapshots are
  copies of production data and deserve the same protection.
- **Derive the web keys from one non-extractable master key,** as on desktop. Not possible:
  WebCrypto derives keys only from key material that a page must import from bytes it holds, which
  would put the master key's bytes in application code (KC-091).
- **Save credentials on the web under the non-extractable keys alone.** Rejected: it would look
  like protection at rest and provide none against a copied profile.
- **Require a passphrase always.** Strongest at rest. Rejected as the desktop default, where the
  keychain already binds the key to the user and a prompt at every start would push people to
  weaker habits. On the web it is required for saving credentials.
- **Keep nothing on the web; ask for the key every session.** This is the default on the web
  (SEC-076); saving under a passphrase is the opt-in.

## Revisions before acceptance

This record was changed in place while it was Proposed. Each change is listed here, so that the
owner accepts the record knowing what it first said.

- 2026-12-20: two pointers to ADR-0013 were added, in decisions 2 and 5. ADR-0013 fixes the bytes
  this record left open; it extends the family label with a generation and replaces a key at 2^31
  seals, below the 2^32 this record requires. Nothing this record decides was changed.
