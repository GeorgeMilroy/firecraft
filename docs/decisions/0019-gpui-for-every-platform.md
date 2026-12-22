# ADR-0019 · GPUI for the interface on every platform

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-22 |
| Accepted | 2026-12-22, by the project owner, with the five exceptions to `deny.toml` named below |
| Supersedes | [ADR-0001](0001-pure-rust-egui.md) |

## Context

ADR-0001 chose egui because one pure Rust codebase had to serve Windows, macOS and the web, and it
named the look as the largest cost of that choice. The project owner has asked for the interface to
be built with GPUI, in a more polished style.

GPUI left the repository of the Zed editor on 2026-12-09, with version 0.3.0 on crates.io under
Apache-2.0. It supports Windows, macOS, Linux and, through WebAssembly, the web. A prototype of one
screen (navigator, tabs, a table of 100,000 rows, an inspector, both themes, a narrow layout) showed:

- Windows and a single-threaded web build both compile on the stable toolchain in use, with
  `unsafe_code = "forbid"` in FireCraft's own crates and no async runtime in the Windows interface.
- The web build draws and takes pointer and keyboard input in Chromium 150 with WebGPU, under a page
  policy that allows only `'wasm-unsafe-eval'` beyond the page's own files. It is 2.73 MiB
  compressed, without the engine.
- Views are tested without a window, through the keyboard, the pointer and the accessibility tree.

## Decision

Build the interface with **GPUI** on every platform, from released versions on crates.io, single
threaded on the web. Use no component library: the design system of
[spec 006](../specs/006-app-shell-design-system.md) is built on GPUI's own elements. Everything
below the interface stays as it is.

The new interface is a crate of its own. The egui interface stays until the new one meets the same
requirements, and is then removed. No release ships both.

## Consequences

- The look is far less work to make good, and long tables are virtualized by the toolkit.
- **It is a rewrite of the drawing code and of most interface tests.** Code that does not draw (the
  workspace model, editing, copying, comparison, preferences) moves to a crate both can use.
- **GPUI is before 1.0.** Upgrades will break code; the version is pinned and raised deliberately.
- FireCraft writes its own text field, editor, menus, dialogs, scroll bars and a table virtualized
  in both directions, since GPUI ships none.
- The web still has no accessibility tree, as with egui (UX-132). Desktop uses AccessKit.
- Choosing and dropping files on the web needs an adapter of FireCraft's own.
- `deny.toml` needs exceptions: the licence MPL-2.0 for `cbindgen` (a build tool for macOS),
  `option-ext` and `dwrote` (through `font-kit`), and the crates `macro_rules_attribute` and
  `pastey` through `wgpu-types`.

## Still to be shown before egui is removed

Firefox and Safari; the WebGL2 fallback; input methods and pasting; a screen reader on Windows and
macOS; a macOS build; pictures in continuous integration; the budgets of spec 002 with the engine
linked.

## Alternatives considered

- **Stay with egui.** Nothing is rewritten, and the look stays costly to improve.
- **GPUI on desktop and egui on the web.** Two interfaces to build and test for every feature.
- **A component library on GPUI.** Faster at first. It brings a banned crate and a licence that is
  not allowed, fixes the exact version of GPUI, and carries its own look.
