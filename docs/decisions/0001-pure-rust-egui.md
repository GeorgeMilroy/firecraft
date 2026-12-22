# ADR-0001 · Pure Rust with egui for every platform

| | |
| --- | --- |
| Status | Superseded by [ADR-0019](0019-gpui-for-every-platform.md) |
| Date | 2026-12-19 |
| Accepted | 2026-12-19, by the project owner, for all three platforms |

## Context

FireCraft must ship for Windows, macOS and the web from one codebase, be written in Rust, look good
in light and dark, adapt from phone width to ultrawide, stay smooth with very large tables, and
hold production credentials safely. The project is to be based on Craft Anything, which is pure
Rust on egui and rules out webviews and handwritten JavaScript (KC-090).

Three families of approach exist:

1. **Immediate-mode Rust UI drawn on the GPU** (egui with eframe). One Rust codebase compiles
   natively and to WebAssembly.
2. **Rust UI rendered as HTML and CSS** (for example Dioxus or Leptos), in the system webview on
   desktop and in the page on the web.
3. **A Rust core with a TypeScript interface** in a webview shell (for example Tauri).

## Decision

Build the whole application in Rust with **egui and eframe**, rendering through wgpu: natively on
Windows and macOS, and as WebAssembly with WebGPU or WebGL2 in the browser. Use released versions
from crates.io. No webview, no handwritten JavaScript or TypeScript.

## Consequences

- One language and one interface codebase for all three targets; the engine, tests and tooling are
  shared completely.
- **Performance suits the product.** Immediate-mode rendering with virtualized tables handles
  hundreds of thousands of rows, which is the core use.
- **A smaller attack surface for a tool that holds production keys.** Data from a database is drawn
  as text; there is no HTML, script or DOM for hostile content to inject into.
- **Headless interface testing is first-class** through the accessibility tree (egui_kittest).
- **The design system is ours to build.** egui's defaults are utilitarian; the look in
  [spec 006](../specs/006-app-shell-design-system.md) needs a token layer and custom components.
  This is the largest cost of the decision.
- **Web accessibility and text shaping are the weak points.** A canvas-drawn interface depends on
  the toolkit to expose an accessibility tree in the browser (KC-086) and to shape complex scripts
  (KC-087). Both are open knowledge checks; the specifications require honesty where support falls
  short (UX-066, UX-132). Desktop is the fully accessible path.
- **Responsive layout is code, not CSS.** Breakpoint behavior is implemented and snapshot-tested in
  the shell (UX-040 to UX-046).
- **A code editor of the quality of browser-based editors is not available.** The JSON editor in
  spec 006 is scoped to what the toolkit supports well.

## Alternatives considered

- **HTML-rendered Rust UI.** Stronger out of the box for responsive layout, accessibility and text
  in the browser. Rejected because it runs in a webview on desktop, which the chosen blueprint
  excludes; it adds a DOM injection surface next to stored credentials; and very large tables need
  hand-built virtualization on a less mature base.
- **Rust core with a TypeScript interface.** The richest component ecosystem. Rejected because the
  interface would not be Rust, there would be two languages and two toolchains, and the same
  webview concerns apply.

This decision should be revisited if the M0 investigation of KC-086 and KC-087 shows that egui
cannot meet the accessibility requirements on desktop, which is not expected.
