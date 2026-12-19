# ADR-0002 · Follow Craft Anything's blueprint with independent code

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

The owner asked for FireCraft to be based on Craft Anything. Craft Anything is not a framework or a
template: it is an application (a reverse-engineering and rebuilding tool) whose repository happens
to embody a well-worked way of building a pure-Rust desktop, CLI and browser product (KC-090):

- a Cargo workspace in strict layers, with the interface confined to one crate;
- one engine whose operations are registered once and used by the app, the CLI and automation;
- a design system in which screens may use only tokens and shared components, enforced by tests;
- interface tests through the accessibility tree, and image snapshots in both themes;
- a clean-room rule: learn from other products' public behavior, copy nothing;
- quality tooling in an `xtask` crate: formatting, layering, secrets, licenses, WebAssembly checks.

Its code is MIT OR Apache-2.0. Its name and logos are trademarks and must be removed from forks. It
depends on a large shared library repository and patched forks of egui and winit pinned to Git
revisions, which serve a family of unrelated creative applications.

"Based on" could mean three things: fork the repository; depend on its shared libraries; or follow
its blueprint.

## Decision

**Follow the blueprint; write independent code.** FireCraft adopts the structure and disciplines
listed above, and depends only on released crates from crates.io. It copies no code, assets or
wording from Craft Anything, does not depend on its shared libraries or forks, and does not present
itself as part of that application family (PRD-043).

FireCraft also applies the same clean-room rule to the Firebase tools it learns from: only their
public pages were read, and only capabilities, not expression, inform the specifications
([competitive analysis](../research/competitive-analysis.md)).

## Consequences

- FireCraft gets a proven architecture without inheriting 1,300 files of a different product.
- No dependency on another organization's unreleased repositories, so builds are reproducible from
  crates.io and supply-chain review stays tractable (SEC-080, ARC-005).
- The design system and shared widgets must be written here. That is real work in M0.
- Improvements upstream do not arrive automatically; adopting one is a deliberate choice.
- The README credits the inspiration and states the independence.

## Alternatives considered

- **Fork Craft Anything and strip it down.** Rejected: almost all of its code concerns binary
  analysis and AI-driven rebuilding. Removing it would cost more than writing the shell, and the
  fork would carry notices, attribution and structure that have nothing to do with Firebase.
- **Depend on its shared libraries and egui fork.** Rejected for now: it would tie FireCraft's
  build to Git revisions of another organization's monorepo and to a patched toolkit, for a widget
  set designed around a different product family. It can be reconsidered for a specific component
  if one proves clearly better than building it, by a new decision record.
