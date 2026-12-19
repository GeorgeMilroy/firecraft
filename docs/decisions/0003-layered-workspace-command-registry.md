# ADR-0003 · Layered workspace with ports, adapters and one command registry

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

The same logic must run in three places with very different surroundings: a native process with a
filesystem, a keychain and threads; a browser tab with one thread, `fetch`, WebCrypto and
IndexedDB; and a test process with no outside world at all. It must also be drivable without the
interface, both for end-to-end tests and for people who script.

Safety rules (read-only connections, production confirmation, the activity log) must hold for every
way of invoking an operation, or they are not rules.

## Decision

1. **Layers.** Crates form a strict ladder (`model`, `ports`, `auth` and `clients`, `store`,
   `engine`, `ui`). A crate depends only on lower layers. A tool enforces it.
2. **Ports and adapters.** Everything outside the process is a trait in `ports`. Desktop and web
   each provide adapters; tests provide fakes. Only the three apps wire adapters in.
3. **One command registry.** Every user-visible operation is a command registered in the engine,
   with a stable ID, typed parameters and results described by JSON Schema, and a declared effect.
   The interface, the CLI and tests all invoke commands the same way.
4. **The safety policy lives in the engine**, in front of every command that writes, so no caller
   can go around it.
5. **Events, not return values.** Commands report through a stream of events, which suits partial
   results, progress and cancellation, and keeps the interface thread free.

## Consequences

- Platform differences are confined to two small crates and are visible as a capability matrix.
- The interface can be tested with a fake engine, the engine with fake ports, and the whole stack
  with real emulators, each quickly.
- A headless-parity table keeps the interface and the CLI from drifting apart.
- More up-front structure than a single crate, and some indirection when reading the code.
- Writing futures that are `Send` on desktop and not on the web needs one shared abstraction and
  discipline in using it.
- The registry is the natural base for a later automation interface, under the same safety policy.

## Alternatives considered

- **A single crate with `cfg` branches.** Faster to start; rejected because platform code would
  spread everywhere and nothing would stop the interface from calling the network directly.
- **Interface code calling service clients directly.** Rejected: safety rules would have to be
  repeated at every call site, and the CLI would be a second implementation.
- **Separate engines for desktop and web.** Rejected: two sets of bugs and no guarantee of parity.
