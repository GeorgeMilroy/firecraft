# Decision records

A decision record captures one significant choice: the situation, what was decided, what follows
from it and what was rejected. Specifications state *what* FireCraft does; these say *why it is
built this way*.

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-pure-rust-egui.md) | Pure Rust with egui for every platform | Superseded by [0019](0019-gpui-for-every-platform.md) |
| [0002](0002-craft-anything-blueprint.md) | Follow Craft Anything's blueprint with independent code | Proposed |
| [0003](0003-layered-workspace-command-registry.md) | Layered workspace with ports, adapters and one command registry | Proposed |
| [0004](0004-rest-first-transport.md) | REST first; gRPC only where REST cannot do the job | Proposed |
| [0005](0005-credential-and-data-protection.md) | Device-bound keys protect everything saved | Proposed |
| [0006](0006-local-store.md) | redb on desktop, IndexedDB on the web, one storage port | Proposed |
| [0007](0007-connection-methods.md) | Service account, `gcloud`, pasted token, emulator and Google sign-in with the user's own client first; one-click sign-in later | Proposed |
| [0008](0008-license.md) | Dual license: MIT OR Apache-2.0 | Proposed |
| [0009](0009-firebase-hosting-for-the-web-build.md) | Firebase Hosting for the reference web deployment | Accepted |
| [0010](0010-embedded-interpreter-for-user-scripts.md) | An embedded interpreter, written in Rust, for user scripts | Proposed |
| [0011](0011-translation-macro-with-standard-plural-rules.md) | A small translation macro with standard plural rules | Proposed |
| [0012](0012-packaging-formats-and-tools.md) | Packaging formats and tools | Proposed |
| [0013](0013-record-envelope-key-generations-and-store-key-layout.md) | Record envelope, key generations and store key layout | Accepted |
| [0014](0014-rsa-signing-and-the-keychain-on-desktop.md) | RSA signing and the keychain on desktop | Proposed |
| [0015](0015-tools-for-fuzzing-the-bill-of-materials-and-coverage.md) | Tools for fuzzing, the bill of materials and coverage | Proposed |
| [0016](0016-direct-pushes-with-recorded-reviews-while-there-is-one-maintainer.md) | Direct pushes with recorded reviews while there is one maintainer | Accepted |
| [0017](0017-store-format-2-sequence-numbers-and-the-web-passphrase-in-one-transaction.md) | Store format 2: sequence numbers that are never reused, and the web passphrase in one transaction | Accepted |
| [0018](0018-the-stored-form-of-the-web-vault-and-store-format-2-for-every-store.md) | The stored form of the web vault, and store format 2 for every store | Accepted |
| [0019](0019-gpui-for-every-platform.md) | GPUI for the interface on every platform | Accepted |
| [0020](0020-no-github-actions.md) | Nothing runs on GitHub: the checks run on the machine that pushes | Accepted |

## Rules

- Numbers are permanent and listed here in order; this file is the registry
  ([QA-022](../specs/012-quality-engineering.md)).
- **Status** is *Proposed* until the project owner approves it, then *Accepted*. A decision is never
  edited to mean something else: it is *Superseded by* a later record, which says what changed.
- Work may build on a *Proposed* record once the specifications that rest on it are Approved. The
  record itself stays *Proposed* until the owner confirms it by name, so that it is always clear
  which choices the owner has looked at.
- A record is short. If it needs more than a page, the detail belongs in a specification.

## Template

```markdown
# ADR-NNNN · Title

| | |
| --- | --- |
| Status | Proposed |
| Date | YYYY-MM-DD |

## Context
What forces are at play. Facts cite the knowledge register.

## Decision
What we will do, in a sentence or two.

## Consequences
What becomes easier, what becomes harder, what we now have to do.

## Alternatives considered
Each with the reason it was not chosen.
```
