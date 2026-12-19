# Decision records

A decision record captures one significant choice: the situation, what was decided, what follows
from it and what was rejected. Specifications state *what* FireCraft does; these say *why it is
built this way*.

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-pure-rust-egui.md) | Pure Rust with egui for every platform | Proposed |
| [0002](0002-craft-anything-blueprint.md) | Follow Craft Anything's blueprint with independent code | Proposed |
| [0003](0003-layered-workspace-command-registry.md) | Layered workspace with ports, adapters and one command registry | Proposed |
| [0004](0004-rest-first-transport.md) | REST first; gRPC only where REST cannot do the job | Proposed |
| [0005](0005-credential-and-data-protection.md) | Device-bound keys protect everything saved | Proposed |
| [0006](0006-local-store.md) | redb on desktop, IndexedDB on the web, one storage port | Proposed |
| [0007](0007-connection-methods.md) | Service account, `gcloud`, pasted token and emulator first; Google sign-in later | Proposed |
| [0008](0008-license.md) | Dual license: MIT OR Apache-2.0 | Proposed |

## Rules

- Numbers are permanent and listed here in order; this file is the registry
  ([QA-022](../specs/012-quality-engineering.md)).
- **Status** is *Proposed* until the project owner approves it, then *Accepted*. A decision is never
  edited to mean something else: it is *Superseded by* a later record, which says what changed.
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
