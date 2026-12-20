# ADR-0014 · RSA signing and the keychain on desktop

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |

## Context

A service account obtains its tokens with a JWT that it signs itself; the header names RS256, the
only value Google accepts (KC-261), which is RSASSA-PKCS1-v1_5 with SHA-256. On desktop FireCraft
signs it in Rust (CON-010 to CON-012). The device-bound key that protects everything FireCraft saves
lives in the operating system's keychain and must stay on the device (SEC-002, LOC-017,
[ADR-0005](0005-credential-and-data-protection.md)).

What the register holds for the signer:

- The pure-Rust `rsa` crate had a timing advisory, which lists 0.10.0 as patched (KC-082). Its own
  documentation for 0.10.0 says that the implementation "has diverged significantly" since it was
  audited (KC-323). It is not in the lockfile.
- `aws-lc-rs` 1.20.0 is already in the lockfile as the TLS provider of `rustls` (KC-324, KC-209).
  It signs RSASSA-PKCS1-v1_5 with SHA-256 from an unencrypted PKCS #8 key of 2048 to 8192 bits,
  without a feature beyond those `rustls` already uses (KC-324). The C library under it blinds RSA
  private-key operations (KC-325).
- `aws-lc-sys` compiles C code; on Windows it built with neither CMake nor NASM installed, from its
  prebuilt assembly objects (KC-209).
- `rustls-pki-types`, also already in the build, decodes a PEM "PRIVATE KEY" section in Rust
  (KC-326).

What the register holds for the keychain:

- `keyring` 4.2.0's `Entry::new` takes no options and on Windows writes credentials with Enterprise
  persistence, which roams with the profile; the persistence is chosen through `keyring-core`'s
  `Entry::new_with_modifiers` (KC-092). Local-machine persistence stays on this computer (KC-327).
- The Windows store crate writes generic credentials and refuses a secret longer than 2,560 bytes
  (KC-328, KC-083). The Windows credential functions are `unsafe` (KC-329), which FireCraft's own
  crates forbid (ARC-002).
- On macOS the `keyring` store writes to the file-based keychain (KC-330), which iCloud Keychain
  does not synchronize (KC-331). The data protection keychain needs a provisioning profile, which
  an unsigned build and a bare CLI binary do not have (KC-332).

## Decision

1. **Signer on desktop: `aws-lc-rs`.** FireCraft declares it without default features and names
   the two features the signer needs, `aws-lc-sys` and `prebuilt-nasm`, explicitly. They are the
   ones that `rustls` turns on today, so the signer adds no feature to the build (KC-324); named in
   the signer's own declaration, they keep it building if `rustls` is removed or changes its
   features, because without `aws-lc-sys` (or `non-fips` or `fips`) `aws-lc-rs` does not build at
   all. It builds on Windows from the prebuilt assembly objects of `aws-lc-sys`, as it does today
   (KC-209). Keys of 2048 to 8192 bits
   are accepted (KC-324); the PEM text of the key file is read through `rustls-pki-types` (KC-326).
2. **Signer on the web: WebCrypto**, with the key imported as a signing key that script cannot
   read (KC-337, SEC-076).
3. **Keychain: `keyring-core`** with the per-platform store crates: `windows-native-keyring-store`
   (KC-092, KC-328) and the `keychain` store of `apple-native-keyring-store` (KC-330). On Windows
   the credential is written with local-machine persistence (`persistence = "Local"`), never the
   roaming kind (KC-092, KC-327). On macOS the item is in the file-based keychain and is not
   synchronized (KC-330, KC-331). The item holds the 32-byte device-bound key, passed as bytes,
   well inside the Windows limit of 2,560 bytes (KC-083, KC-328). Its service and account are those
   of SEC-002.

The signer adds no dependency on a C compiler at build time beyond what the workspace already
needs: `aws-lc-sys` already compiles C code for the TLS provider of `rustls` (KC-209). The register
does not record whether the keychain store crates compile C code; that is stated in the pull request
that adds them (SEC-082).

## Consequences

- No new cryptographic library enters the build for signing; the one that already carries TLS
  signs the JWT as well.
- On Windows a test reads the persistence attribute back after writing (KC-092), so that a roaming
  credential cannot slip in through a default.
- Still to be shown by experiment in M1:
  - on a Mac, whether an item written by one ad-hoc signed build stays usable without a prompt
    after the app is replaced by another, whether "Always Allow" sticks, and whether a separate CLI
    binary can read the app's item, or is blocked by a prompt with no terminal (KC-093, SEC-122);
  - on Windows, that the desktop app and the CLI can both read the credential (KC-327);
  - that the `private_key` of a Google service account key file is a PKCS #8 key of 2048 bits that
    the signer accepts (KC-326).
- The blinding of KC-325 was read from source and is checked again whenever `aws-lc-sys` changes.
- The store crates contain `unsafe` code of their own, which is theirs, not FireCraft's (KC-328,
  ARC-002).
- Apple's note TN3137, the source of KC-331, calls the file-based keychain "on the road to
  deprecation". It is still the only keychain that an unsigned build and a bare CLI binary can use,
  because the data protection keychain needs a provisioning profile (KC-332). The item therefore
  stays in the file-based keychain for as long as builds are unsigned; once signing is in place
  (OD-3), a later decision record moves the item to the data protection keychain, with a migration
  of the existing item.
- Linux is not covered here; its keychain backend is KC-178 (SEC-114, M11).

## Alternatives considered

- **The `rsa` crate.** Pure Rust, and its advisory is patched in 0.10.0 (KC-082), but that code has
  diverged from what was audited (KC-323), while the chosen library is already in the build.
- **`ring`.** Present in the lockfile only as an optional dependency that no feature turns on
  (KC-324); using it would add a second cryptographic library, and `rustls` has deprecated its
  `ring` provider (KC-209).
- **Plain `keyring::Entry::new`.** Writes roaming credentials on Windows (KC-092), against LOC-017.
- **The Windows credential functions called directly.** They are `unsafe` (KC-329), which
  FireCraft's crates forbid (ARC-002).
- **The macOS data protection keychain.** Needs a provisioning profile that unsigned builds and the
  CLI binary lack (KC-332), and would raise the macOS floor to 10.15 (KC-330).
- **Each credential as its own keychain item.** Rejected in ADR-0005: item size limits on Windows
  (KC-083) and no equivalent on the web.
