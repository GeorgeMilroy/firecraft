# ADR-0012 · Packaging formats and tools

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |

## Context

From M0 every release offers a Windows installer and portable archive, a universal macOS disk
image, a web archive, a third-party license bundle and `SHA256SUMS`
([spec 013, section 4](../specs/013-delivery.md)). They are built only by the release workflow
(REL-010, SEC-084), they are not signed until M13 (the same section; REL-014 says what users are
told until then), and no file in them may hold a path of the machine that built it (SEC-089).

Three things shape the choice of tools:

- **The supply chain.** Every tool that runs in the release workflow can change what users
  install, so each is pinned and checked like a dependency (SEC-083).
- **What the runner images offer.** The Windows image has Inno Setup, at a version that changes
  when the image is updated, and no NSIS (KC-237). The macOS image has Apple's own tools.
- **Checking as a user would.** An artifact that was only built has not been shown to work. Each
  one must be unpacked, installed or mounted, and the app run from it, before it can be released.

## Decision

- **Windows installer:** Inno Setup 6.7.1, installing for the current user without administrator
  rights. The compiler is downloaded at that exact version and checked against its SHA-256
  (KC-238); the installer script refuses any other compiler version.
- **Windows portable archive and web archive:** zip files written by `cargo xtask`, with sorted
  entries and a fixed time, so the same inputs give the same archive.
- **macOS:** one universal binary made with `lipo`, an app bundle assembled by `cargo xtask`,
  signed ad hoc with `codesign`, in a compressed disk image made with `hdiutil`. Only Apple's
  tools are used.
- **Web archive:** the built site, with sample server header files whose policy names the script
  by its exact URL and forbids framing (SEC-070, REL-032).
- **One place for the logic:** everything is in `cargo xtask package`, so each workflow step is
  one command that runs the same way on a developer's machine.
- **One workflow, two callers:** `package.yml` builds and checks the artifacts. `main` calls it on
  every commit as a dry run and keeps the artifacts for one day, the shortest the host allows, so
  that a later job can rehearse the release's digest checks on them; `release` calls it for a
  verified tag and keeps the artifacts for seven days. Only the job that creates the draft release may write to the repository, and it runs
  no code of the repository.
- **Checks run in the job that built:** code that runs while an artifact is built is the code that
  is shipped, so a later step of any job could not catch a build that is not honest; the verify
  steps are functional checks of the artifact. What binds a release to them is that each packaging
  job records the SHA-256 of what it uploads as an output of the job, which no other job can write
  (KC-252), and the release compares every file it downloads with those outputs.
- **The Windows programs link the C runtime statically** (`+crt-static`, KC-256), so that they
  start on a PC without the Visual C++ Redistributable. Packaging reads each program's import
  table and refuses a DLL that is not part of Windows itself.

## Consequences

- Windows shows a SmartScreen warning and macOS refuses the first start until the user allows it,
  until the builds are signed in M13. The release notes say so and explain what to do (REL-014).
- A new Inno Setup version is a reviewed change in three places at once: the install action, the
  table of allowed downloads, and the version the installer script accepts.
- Packaging is exercised on every commit of `main`, so a break is seen long before a release.
- The installer and the disk image can be built only on their own systems; a developer on another
  system can build and check the archives, the license bundle and the checksums.
- The app's icon files are built by code from the images of the brand kit (`brand/icons/`), so they
  can be checked against those images and need no design tool.

## Alternatives considered

- **NSIS:** not on the runner image, and nothing it offers is needed here.
- **WiX and MSI:** heavier to maintain, and aimed at managed deployment. An MSI is planned for M13
  (REL-054) beside the installer, not in its place.
- **The Inno Setup that comes with the runner image:** its version changes when the image is
  updated, so the tool that builds the installer would change without review.
- **The macOS app in a zip archive in place of the disk image:** it would work, but a disk image is
  what Mac users expect, it shows where to drag the app, and the tool that makes it is part of
  macOS.
- **Third-party disk image tools (`create-dmg`, `appdmg`):** more code in the release path for a
  background picture and icon positions that the disk image does not need.
- **A packaging tool that does everything (`cargo-bundle`, `cargo-packager`):** a large dependency
  that would decide the layout of each artifact; the few steps needed are small enough to own.

## Revisions before acceptance

This record was changed in place while it was Proposed. Each change is listed here, so that the
owner accepts the record knowing what it first said.

- 2026-12-20: a citation was corrected and the alternative of a zip archive for macOS was added.
- 2026-12-20: two decisions were added after the review of the pipeline: the checks run in the job
  that built an artifact, with the job's recorded SHA-256 binding the release to it, and the
  Windows programs link the C runtime statically.
- 2026-12-20: the dry run on `main` first kept nothing. It now keeps its artifacts for one day,
  because the rehearsal of the release's digest checks (SEC-084) needs them in a second job.
