<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/logos/FireCraft-dark.png">
    <img alt="FireCraft" width="400" src="brand/logos/FireCraft-light.png">
  </picture>
</h1>

**Your Firebase workspace, on your machine.**

FireCraft is a free, open-source app for managing Firebase locally.<br>
Inspect data, run queries and review changes in one place, on Windows, macOS and the web.

[Features](#planned-scope) ·
[Downloads](#downloads) ·
[User guide](docs/guide/README.md) ·
[Specifications](docs/specs/README.md) ·
[Delivery plan](docs/specs/013-delivery.md) ·
[Contributing](CONTRIBUTING.md) ·
[Brand kit](brand/README.md)

</div>

> **Status: early development.** There is nothing to download yet. The window, the themes and the
> settings work today; connecting to a project comes next. FireCraft is built in stages that each end
> in a release, from [specifications](docs/specs/README.md) written first. Follow the
> [delivery plan](docs/specs/013-delivery.md) for progress.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="crates/ui/tests/snapshots/shell-settings-dark-comfortable-1280.png">
  <img alt="The settings screen of FireCraft, with the choice of theme and density" src="crates/ui/tests/snapshots/shell-settings-light-comfortable-1280.png">
</picture>

## What FireCraft is for

Browse, query, edit, import, export and move data in Cloud Firestore, Firebase Authentication, Cloud
Storage for Firebase and Realtime Database, from one fast, keyboard-friendly interface with light and
dark themes.

**What "local" means.** The app and everything it saves are on your device, and there is no FireCraft
server in between. Firebase itself is still online: FireCraft connects directly to your projects, or to
the emulators on your machine. [PRIVACY.md](PRIVACY.md) lists everything that leaves your device, to
which host and when.

## Principles

- **Free, with nothing held back.** No paid tier, license key, account, trial or project limit.
- **Local and private.** There is no FireCraft server. The app talks to Google's APIs for your
  own projects and to emulators you point it at, and to nothing else that you have not set up yourself,
  such as the optional release check or, in later stages, a model endpoint for the assistant. No telemetry, analytics or crash upload.
- **Your credentials stay on your device.** On desktop, everything the app saves is encrypted with
  a key held in the operating system's keychain. In the browser, credentials last for the session
  unless you choose to save them under a passphrase.
- **Safe by default.** Read-only connections, production warnings, previews before bulk changes, and
  a local activity log with undo.
- **One codebase.** The same Rust code runs natively on Windows and macOS and in the browser as
  WebAssembly, with a responsive layout from phone width to ultrawide. Linux packages follow in a
  later stage. The desktop apps work with screen readers; the web build cannot yet, because the
  interface toolkit does not offer it in the browser.
- **Honest.** The app never reports partial or unsupported work as success.

## Planned scope

The goal for 1.0 is everything that five established Firebase admin tools offer between them, free
and in one app. The [parity matrix](docs/research/parity-matrix.md) lists every capability and the
stage it arrives in. The first stages deliver the core:

| Area | What you will be able to do |
| --- | --- |
| Connections | Service account keys, sign-in with your Google account on desktop, your existing `gcloud` sign-in, temporary access tokens, and the Firebase Local Emulator Suite; many projects open at once, each tagged and colored by environment |
| Cloud Firestore | Table, tree and JSON views; visual query builder; every value type; saved queries; import and export (JSON, JSONL, CSV); copy, move, rename; transfer between projects and emulators; bulk edits; local backups |
| Authentication | Search, create, edit, disable and delete users; custom claims; bulk actions; import and export |
| Cloud Storage | Browse buckets and folders; upload, download, preview, move and delete; edit metadata and download tokens |
| Realtime Database | Lazy tree browsing of large databases; edit, import and export; queries; live updates |
| Everywhere | Tabs and split views, command palette, keyboard shortcuts, background jobs, activity log with undo |

The stages after that add:

| Stage | What you will be able to do |
| --- | --- |
| Firestore operations | Live updates; document history and restore; index management; query explain; Security Rules viewing |
| Firestore Enterprise and analysis | Pipeline queries, vector search, charts, schema tools, code generation |
| Scripting and automation | Scripts in JavaScript and TypeScript under the same safety rules as the interface; saved jobs; an automation interface for other programs |
| Service depth | Tenants, second factors and password hashes; object versions and signed URLs; database rules; masking of personal data |
| Workspace and reach | Google sign-in in the browser build, several windows, global search, bookmarks, dashboards, settings sync to your own project, Linux packages, more languages |
| Assistant and browser companion | An assistant that works with a model you choose, local first; a browser extension that works beside the app |

The full, numbered requirements are in [docs/specs](docs/specs/README.md).

## Downloads

No version has been released yet. Each release on the Releases page will offer:

| File | What it is |
| --- | --- |
| `FireCraft-<version>-windows-x64-setup.exe` | Windows installer; installs for your user, without administrator rights |
| `FireCraft-<version>-windows-x64.zip` | Windows portable archive; unpack and run |
| `FireCraft-<version>-macos-universal.dmg` | macOS disk image for Intel and Apple silicon |
| `FireCraft-<version>-web.zip` | The web app, with sample server header files, for hosting it yourself |
| `FireCraft-<version>-third-party-licenses.txt` | The license texts of everything FireCraft contains |
| `SHA256SUMS` | Checksums of all of the above |

The Windows and macOS builds are not signed yet, so both systems warn before the first start. The
release notes say what you will see, what to do, and how to check a download against `SHA256SUMS`.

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
