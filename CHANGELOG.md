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
  widths. Each component declares the colors it draws, and a test computes the contrast of every
  one on every background it is drawn on.
- The desktop app and the web app start: each opens the same first screen from one shared entry
  point, in the user's theme, down to a 360-point window. The desktop app has a `--self-test`
  that opens a window, draws through its renderer and reports which one it used.
- `cargo xtask wasm` builds the web app offline with pinned tools, names every file by a hash of
  the bytes that are served, writes the content security policy into the page, measures the size
  against its budget and checks that no path of the build machine is left in a release file.
- Web smoke tests that drive a real browser against the release build, and end-to-end tests
  against the Firebase emulators as part of `cargo xtask ci`.
- The application shell: top bar, rail, navigator, workspace, inspector and status bar, laid out
  for four window widths from a phone-sized window to an ultrawide one, with side regions that
  resize, collapse by shortcut or button, and keep their size and state per width class.
- Settings, one searchable screen: theme, density, interface scale and motion, each with its
  default and a reset. About: version, build, the licenses of FireCraft, its fonts and every Rust
  library it contains, the trademark notice, and what this platform cannot do, with the reason.
- `cargo xtask licenses`, which keeps the list of bundled Rust libraries current.
- Release packaging (`cargo xtask package`): a Windows installer that needs no administrator
  rights and a portable archive, one disk image for Intel and Apple silicon Macs, a web archive
  with sample server headers, the third-party license bundle with every license text, and
  `SHA256SUMS`. Each artifact is unpacked, installed or mounted and the app is run from it
  before it can be released, and the `main` workflow rehearses all of it on every commit. The
  release workflow ends in a draft release that the owner publishes by hand. The builds are not
  signed yet; the release notes (`cargo xtask release-notes`) say what Windows and macOS will
  show and how to check a download.
- The app icon, drawn by code in the repository (`cargo xtask icon`), in the window, the Windows
  program file and the macOS app.
- Property tests showing that no input from a command line, a file, the network or the
  environment makes the code panic. Each compares the code with a rule restated from the
  specifications or a standard, each generator is shown to reach every outcome, and
  `cargo xtask rules` holds every property test to the test kit's configuration.
- The web smoke tests and the desktop self-test run inside `cargo xtask ci`, before the trace
  reads their reports, and continuous integration reruns the smoke tests in Firefox
  (`cargo xtask wasm smoke --browser`). A check can be "not applicable" on a platform, with its
  reason and the stage that ends it: the desktop self-test on Linux until Linux is a desktop
  platform.

### Changed

- The Settings search also matches the names of a setting's choices, whatever the case. Where
  the system's reduced-motion setting cannot be read, as in the desktop app, Settings says that
  following the system means full motion.
- About draws only the visible rows of its library list, names the file that holds the full
  license texts, and puts every platform limit into words. Its list of Rust libraries holds
  exactly what is compiled into the apps; it listed some that only tests or build tools use.

### Fixed

- The minimum window size is 360 layout points at every interface scale; above 100% it was
  scaled twice.
- Closing a drawer or a page returns the focus to what opened it, a layout change that hides
  the focused region moves the focus to that region's toggle, and nothing under a page that
  covers the workspace can be reached or read.
- About reads the version again when it is opened again after a failure, and the app menu
  leaves no focus ring after it was used with the pointer.
- The log file starts a new line after a line that a crash or a full disk left incomplete, so
  every entry stays one whole line. The log is used even when its file can be appended to but
  not read, and the line break it adds counts towards the file's size limit.
- The system clock rounds a reading before 1970 down to its millisecond instead of towards zero.
- The parameter schema describes integer map keys as the reader reads them: no leading zero and
  no `-0`.
- `firecraft-cli` reads a map key as an integer only when it is written as JSON writes an integer:
  `"01"`, `"-0"` and `"+1"` are refused, as other JSON tools refuse them.
- The desktop app no longer loses the last lines of its log when it exits, and says in the log
  why a command line was refused. Its self-test passes only when the frame read back from the
  renderer holds the app's own drawing as well as a known marker; it names the graphics device
  in the log and ends with an exit code of its own for each outcome.
- `cargo xtask ci` tests the desktop binary that cargo has just built, fails when the web smoke
  tests ran no test, and counts a failed test as failed even where its proof is not applicable
  on the platform.
- The web app downloads its WebAssembly module once instead of twice.
- The web page shows one message when the app cannot run: the app's own reason, or that
  FireCraft could not load, and no longer both. A browser with neither WebGPU nor WebGL 2 is
  told that it lacks them.

### Security

- Redirects never carry a request body or an unlisted header to another origin, and never cross
  between a Google host and the local machine.
- Independent security reviews of the network code and of the workflows, with their findings
  fixed; what the pipeline cannot enforce by itself is stated in the threat model.
- Log messages, fact names and error codes can be built only from text written in the source
  code, so a value met at run time cannot reach a log through them; the check that enforces it
  also reads raw identifiers, macro-filled traits and attributes, and included files. A crash writes a note with
  the version, the platform and a source location, and never the error's message.
- The CLI writes no log file, limits the size of its parameters, refuses a key given twice and
  escapes control characters, format characters and line separators in text it prints back.
- The web app refuses to run inside a frame of another origin, and its policy admits scripts only
  from its own origin and connections only to the hosts of the egress allow list and to loopback.
- The web app checks the integrity of its script on every fetch, through an import map, and of
  the WebAssembly module, and the page says that FireCraft could not load when a file fails its
  check. The policy allows no workers and no inline style other than the toolkit's own two, by
  their hashes, and requires Trusted Types with no policy, so that no script on the page can
  make markup or code from a string.
- `cargo xtask wasm` reads the page as a browser does and refuses a page that a browser could
  read differently (a character reference in an attribute, a byte outside ASCII, an encoding
  declared late, a document in an attribute, a URL in the page's style), any reference to
  another origin, a source map, an unknown custom section of the WebAssembly module, and any
  file that holds a path, a user name or a host name of the build machine, however the path's
  prefix and separators are written.
- The web app keeps a response when one of its headers is malformed: that header is dropped,
  and the log records only how many were.
- The install action of the workflows refuses an archive member that would be unpacked outside
  its directory, and any member that is not a plain file or a directory.
- The required checks in continuous integration cannot be skipped, made conditional or
  redirected by a workflow setting or an environment variable without `cargo xtask workflows`
  failing, and what a tool prints while the checks run cannot issue workflow commands. The
  temporary directories of tests are private to their owner on macOS and Linux.
