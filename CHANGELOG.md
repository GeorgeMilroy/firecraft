# Changelog

All notable changes to FireCraft are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Project foundations: licenses, contribution guide, security policy and repository conventions.
- Version 0.1 of the specifications, decision records, competitive analysis and knowledge register.
- Version 0.2 of the specifications: the owner's decisions of 2026-12-19, Firebase Hosting for the
  web build, a parity matrix covering five existing tools, and a plan of fourteen stages that ends
  in full parity at 1.0.
- Outline specifications for scripting and automation, dashboards, the assistant and the browser
  companion, and a decision record for the embedded script interpreter.
- Changes from an independent review of the specifications: commands that change a protection or
  hand out a credential can be run only by the user, never by a script, an automation client or the
  assistant, and imported or synced settings that would weaken a protection are confirmed one by one.
- First measurements of the web build (size, content security policy, accessibility) in the
  knowledge register.
- The Cargo workspace with its layering rules, and `cargo xtask ci`, which runs every required
  check locally: specifications, knowledge register, trace matrix, parity matrix, secret scan,
  layering, lints, tests and the WebAssembly build.
- The error model, the platform ports with their test doubles, and HTTP adapters for desktop and
  browser that enforce the egress allow list before any name is looked up.
- The translation layer: a `tr!` macro with named placeholders and standard plural rules.
- The engine's command registry and event stream, the first command `app.info`, a log facility
  that cannot hold a secret or a data value, and `firecraft-cli`, which lists commands and runs
  them by ID.
- Continuous integration on Windows, macOS and Linux, with a nightly advisory check and a release
  workflow that waits for the owner's approval. Nothing is built or published by it yet.
- The design system: color, type and spacing tokens for the light and dark themes, two densities
  and an interface scale from 80% to 200%; the components with keyboard operation, a visible focus
  ring and names for assistive technology; and a component gallery with image snapshots at four
  widths. A test computes the contrast of every text and control color on every surface.

### Security

- Redirects never carry a request body or an unlisted header to another origin, and never cross
  between a Google host and the local machine.
- Independent security reviews of the network code and of the workflows, with their findings
  fixed; what the pipeline cannot enforce by itself is stated in the threat model.
- Log messages, fact names and error codes can be built only from text written in the source
  code, so a value met at run time cannot reach a log through them. A crash writes a note with
  the version, the platform and a source location, and never the error's message.
- The CLI writes no log file, limits the size of its parameters, refuses a key given twice and
  strips control characters from text it prints back.
