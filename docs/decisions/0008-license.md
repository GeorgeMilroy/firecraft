# ADR-0008 · Dual license: MIT OR Apache-2.0

| | |
| --- | --- |
| Status | Proposed (owner decision OD-1) |
| Date | 2026-12-19 |

## Context

FireCraft is to be free and public. The license decides what others may do with it, which
dependencies it can use, and who can contribute. It is the owner's decision; this record states the
default the repository currently carries and why, so that it can be confirmed or changed before
outside contributions arrive. Changing later requires every contributor's agreement.

## Decision

License FireCraft under **MIT OR Apache-2.0**, at the user's option, with contributions accepted
under the same terms and no contributor agreement.

## Consequences

- It is the convention of the Rust ecosystem and the license of the project FireCraft is modeled on
  (KC-090), so every dependency FireCraft is likely to use is compatible.
- Apache-2.0 adds an explicit patent grant; MIT keeps it simple for those who prefer it.
- Anyone may use, modify, redistribute and sell FireCraft, including in closed-source products,
  provided they keep the notices. A company could ship a rebranded, paid version.
- The dependency policy allows only permissive licenses and excludes copyleft code (ARC-005), which
  keeps redistribution simple.
- The name, icon and visual identity are not granted by the code license. A fork must use its own.

## Alternatives considered

- **GPL-3.0 or AGPL-3.0.** Would require anyone distributing a modified FireCraft to publish their
  source, which prevents closed rebrands. Not chosen as the default because it narrows who can
  adopt and contribute, and constrains dependency choices; it is the option to pick if preventing
  closed forks matters more to the owner than reach.
- **MPL-2.0.** A middle path: changes to FireCraft's own files stay open, while it can still be
  combined with other code. Reasonable; less familiar to contributors.
- **Apache-2.0 only or MIT only.** Either works. The dual form costs nothing and is what Rust
  users expect.
