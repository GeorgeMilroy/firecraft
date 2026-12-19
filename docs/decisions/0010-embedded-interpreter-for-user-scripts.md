# ADR-0010 · An embedded interpreter, written in Rust, for user scripts

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

The owner asked for every capability the five reference tools offer (OD-9). Three of them let the
user write JavaScript against an API shaped like the Firebase Admin SDK, for work no form covers: a
data fix, a statistic, a join, a migration step ([parity matrix](../research/parity-matrix.md)).
People have snippets written for those tools and for Node.js, and expect them to run with few
changes.

Spec set 0.1 forbade a JavaScript runtime inside the app (ARC-001), because the two usual ways of
getting one both break the product's promises:

- a browser engine or a webview is what [ADR-0001](0001-pure-rust-egui.md) ruled out;
- Node.js, bundled or found on the machine, gives a script the whole machine: files, network,
  environment variables and processes. FireCraft could then not say what a script can touch, and
  the web build could not run scripts at all.

A third way exists: a JavaScript interpreter that is itself a Rust library. It has no access to
anything the host does not hand it. Whether one is good enough is not yet verified (KC-135):
language coverage, a way to interrupt a running script, a memory limit, and a WebAssembly build of
acceptable size.

## Decision

User scripts run in **a JavaScript interpreter written in Rust, compiled into the app**. The
interpreter is given no ambient capability. A script reaches a project only through an API whose
every call is a registered command run by the engine, so the safety policy, the cost meter, the
activity log and undo apply to scripts as they do to the interface
([spec 014](../specs/014-scripting-automation.md)). TypeScript runs by removing its type syntax in
Rust first (KC-136).

No other part of the app may depend on the interpreter. The repository still contains no handwritten
JavaScript or TypeScript, and the app still embeds no webview.

The interpreter is chosen by knowledge check KC-135 before stage M9 starts. If none passes, this
record is revisited before any scripting work begins.

## Consequences

- The promise "pure Rust" holds: the interpreter is Rust code under the same lints, licence checks
  and supply-chain review as every other dependency. ARC-001 is reworded to say exactly this.
- A script can do only what a command can do. There is no file, network or process access to take
  away, only what spec 014 grants deliberately (a file the user picks, a folder the user grants for
  one run, HTTPS origins the user approves under OD-12).
- Scripts behave alike on desktop and web, if the interpreter builds for WebAssembly within the size
  budget (ARC-065). If it does not, scripts are desktop-only and the capability matrix says so.
- Scripts run slower than in Node.js, and packages from npm are not available. Spec 014 answers
  with built-in helpers and with names that match the Admin SDK; the remaining gaps are documented
  rather than hidden.
- The interpreter is a large parser of untrusted input. It gets time and memory limits, a stop that
  works inside a tight loop, fuzzing, and a deep security review of its boundary with the engine.
- The app grows. The interpreter is built as its own crate so that its cost is measured, and so that
  a build without it stays possible.

## Alternatives considered

- **Run scripts with Node.js from the user's machine.** Full compatibility, including npm. Rejected:
  the script would hold the machine's full authority and FireCraft's safety policy could be walked
  around; it needs software the user must install; it cannot work in the web build.
- **Bundle a JavaScript engine written in C or C++** (for example V8 or QuickJS). Mature and fast.
  Rejected: it needs foreign-function calls and `unsafe` code, which ARC-002 forbids, adds a second
  toolchain to every build, and is harder to compile for WebAssembly inside a WebAssembly app.
- **Offer a different, smaller language** (for example Rhai or Lua). Easier to sandbox and smaller.
  Rejected: existing snippets would not run, and the audience writes JavaScript.
- **No scripts.** Keeps the app smallest. Rejected by the owner's decision for full parity.
