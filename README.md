# FireCraft

**A free, open-source, fully local admin GUI for Firebase, for Windows, macOS and the web, written in Rust.**

FireCraft lets you browse, query, edit, import, export and move data in Cloud Firestore, Firebase
Authentication, Cloud Storage for Firebase and Realtime Database from one fast, keyboard-friendly
interface with light and dark themes.

> **Status: specification phase.** There is nothing to download yet. The project is built
> spec-first: the [specifications](docs/specs/README.md) are written, reviewed and approved before
> the code that implements them. Follow the [delivery plan](docs/specs/013-delivery.md) for progress.

## Principles

- **Free, with nothing held back.** No paid tier, license key, account, trial or project limit.
- **Local and private.** There is no FireCraft server. The app talks only to Google's APIs for your
  own projects and to emulators you point it at. No telemetry, analytics or crash upload.
- **Your credentials stay on your device.** On desktop, everything the app saves is encrypted with
  a key held in the operating system's keychain. In the browser, credentials last for the session
  unless you choose to save them under a passphrase.
- **Safe by default.** Read-only connections, production warnings, previews before bulk changes, and
  a local activity log with undo.
- **One codebase, three targets.** The same Rust code runs natively on Windows and macOS and in the
  browser as WebAssembly, with a responsive layout from phone width to ultrawide.
- **Honest.** The app never reports partial or unsupported work as success.

## Planned scope for 1.0

| Area | What you will be able to do |
| --- | --- |
| Connections | Service account keys, your existing `gcloud` sign-in, temporary access tokens, and the Firebase Local Emulator Suite; many projects open at once, each tagged and colored by environment |
| Cloud Firestore | Table, tree and JSON views; visual query builder; every value type; saved queries; import and export (JSON, JSONL, CSV); copy, move, rename; transfer between projects and emulators; bulk edits; local backups |
| Authentication | Search, create, edit, disable and delete users; custom claims; bulk actions; import and export |
| Cloud Storage | Browse buckets and folders; upload, download, preview, move and delete; edit metadata and download tokens |
| Realtime Database | Lazy tree browsing of large databases; edit, import and export; queries; live updates |
| Everywhere | Tabs and split views, command palette, keyboard shortcuts, background jobs, activity log with undo |

The full, numbered requirements are in [docs/specs](docs/specs/README.md).

## How this project works

1. **Specs first.** Every behavior starts as a numbered requirement in [docs/specs](docs/specs/README.md).
   Significant choices are recorded as [decision records](docs/decisions/README.md).
2. **Facts are checked.** Anything the specs assume about an external API or library is verified
   against a primary source and logged in the [knowledge register](docs/research/knowledge-register.md).
3. **Every change passes the same gates.** Knowledge check, cross-PR analysis, functional
   validation, security review and end-to-end tests, described in
   [Quality engineering](docs/specs/012-quality-engineering.md).

See [CONTRIBUTING.md](CONTRIBUTING.md) to take part and [SECURITY.md](SECURITY.md) to report a
vulnerability.

## Technology

Pure Rust: [egui](https://github.com/emilk/egui) for the interface (native via wgpu, web via
WebGPU/WebGL2), a layered Cargo workspace, and a command registry that the GUI and a headless CLI
share. The architecture follows the blueprint of the open-source
[Craft Anything](https://github.com/storytold/craft-anything) project; FireCraft is independent code
and is not affiliated with it. Details: [Architecture](docs/specs/002-architecture.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.

## Trademarks

FireCraft is an independent open-source project. It is not affiliated with, endorsed by or sponsored
by Google LLC. Firebase, Cloud Firestore and Google Cloud are trademarks of Google LLC and are used
only to describe the services this tool works with.
