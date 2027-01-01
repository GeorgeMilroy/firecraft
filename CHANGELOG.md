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
- The design system: color, type and spacing tokens for the light and dark themes, two densities
  and an interface scale from 80% to 200%; the components with keyboard operation, a visible focus
  ring and names for assistive technology; and a component gallery with image snapshots at four
  widths. Each component declares the colors it draws, and a test computes the contrast of every
  one on every background it is drawn on.
- The desktop app and the web app start: each opens the same first screen from one shared entry
  point, in the user's theme. The window is never narrower than 360 layout points, at any
  interface scale. The desktop app has a `--self-test` that draws the app through its renderer
  without showing a window, reads the frame back, names the graphics device in the log and ends
  with an exit code of its own for each outcome.
- `cargo xtask wasm` builds the web app offline with pinned tools, names every file by a hash of
  the bytes that are served, writes the content security policy into the page, measures the size
  against its budget and checks that no path of the build machine is left in a release file.
- Web smoke tests that drive a real browser against the release build, and end-to-end tests
  against the Firebase emulators as part of `cargo xtask ci`.
- The application shell: top bar, rail, navigator, workspace, inspector and status bar, laid out
  for four window widths from a phone-sized window to an ultrawide one, with side regions that
  resize, collapse by shortcut or button, and keep their size and state per width class.
  Closing a drawer or a page returns the focus to what opened it, and nothing under a page that
  covers the workspace can be reached or read.
- Settings, one searchable screen: theme, density, interface scale and motion, each with its
  default and a reset; the search also matches the names of a setting's choices. About: version,
  build, the licenses of FireCraft, its fonts and every Rust library compiled into it, the file
  that holds the full license texts, the trademark notice, and what this platform cannot do, with
  the reason.
- `cargo xtask licenses`, which keeps the list of bundled Rust libraries current.
- Release packaging (`cargo xtask package`): a Windows installer that needs no administrator
  rights and a portable archive, one disk image for Intel and Apple silicon Macs, a web archive
  with sample server headers, the third-party license bundle with every license text, and
  `SHA256SUMS`. Each artifact is unpacked, installed or mounted and the app is run from it
  before it can be released. The builds are not signed yet; the release notes (`cargo xtask release-notes`) say what Windows and macOS will
  show and how to check a download.
- Sign-in groundwork: service account key files are checked before import, with one stated reason
  when one is refused; token answers, `gcloud` results and pasted tokens are each read into a single
  clear outcome.
- The FireCraft brand kit (`brand/`): the guidelines, the logo, the icon, the colors and the
  typefaces.
- The interface follows the brand guidelines: gold for the primary action and the selection, Slate
  panels on Coal in the dark theme and Snow panels on white in the light one, Space Grotesk for
  titles, Inter for text and DM Mono for data, and larger text.
- The app icon, the Fire Stack, in the window, the Windows program file, the macOS app and the web
  page. `cargo xtask icon` builds its files from the brand kit's images.
- Property tests showing that no input from a command line, a file, the network or the
  environment makes the code panic. Each compares the code with a rule restated from the
  specifications or a standard, each generator is shown to reach every outcome, and
  `cargo xtask rules` holds every property test to the test kit's configuration.
- The web smoke tests and the desktop self-test run inside `cargo xtask ci`, before the trace
  reads their reports; `cargo xtask wasm smoke --browser` runs the smoke tests in another browser. A check can be "not applicable" on a platform, with its
  reason and the stage that ends it: the desktop self-test on Linux until Linux is a desktop
  platform.

- The web app shows its icon in the browser tab. The icon is a file of the build, named by a hash
  of its bytes like the script and the module.
- On macOS the menu bar reads About FireCraft, Hide FireCraft and Quit FireCraft, `Cmd+M`
  minimizes the window and `Cmd+W` closes it.
- A shortcut acts only with its own modifiers: `Cmd+Shift+W` does not close the window, and
  `Ctrl+Shift+I`, which opens a browser's developer tools, does not toggle the inspector.
- The desktop app follows the system's reduced-motion setting on Windows and macOS, and notices a
  change while it runs. The first reading does not delay the first frame: motion stays reduced
  until the setting is known, and a later reading that fails keeps the last good one. Where the
  setting cannot be read (Linux at this stage, a browser without `matchMedia`), Settings says
  that following the system means full motion.
- When the web app cannot run, the page says why in one message: the app's own reason, or that
  FireCraft could not load. A browser with neither WebGPU nor WebGL 2 is told that it lacks them.
- The desktop app's log keeps one whole line per entry, also after a crash or a full disk left a
  line incomplete and when the file cannot be read back, stays within its size limit, and is
  closed before the app exits.
- The Windows app and CLI need no Visual C++ Redistributable: the C runtime is linked in, and
  packaging refuses a program that imports a DLL that is not part of Windows itself.
- The third-party license bundle lists the Rust standard library and, for a library offered
  under a choice of licenses, gives the license FireCraft takes it under, with only that text.
- The release notes say what a matching checksum shows and that it is not a signature, how
  Smart App Control decides, and for how long macOS offers Open Anyway.
- The keyboard focus never disappears after a change of window size: when the control that
  opened the navigator or the inspector is not shown in the new layout, the focus goes to the
  region's toggle. Opening either with Enter or Space on its button moves the focus into the
  page or drawer, as its shortcut does. Escape never leaves the focus on nothing: outside a
  page or drawer that it closes, the focus stays where it was.
- The list of Rust libraries in About can be read row by row from the keyboard and with a
  screen reader (arrows, Page Up and Page Down, Home and End), however long it is, and each row
  is announced with its license. About says that the list covers FireCraft's apps on all
  platforms, and that each app's license file holds the texts for what that app contains.
- The desktop window can be as low as 320 layout points, so that it fits a small screen at an
  interface scale of 200%.
- On macOS, About FireCraft in the menu bar shows the trademark notice as well: the app bundle
  carries it as its credits, taken from the README.
- The web archive's header samples send `Cache-Control` for the page and for the files named
  by their hash, and their README explains that the policy fits one origin only.
- On macOS, a window minimized with Command-M works again when it is brought back from the
  Dock. Before, it kept its last picture and answered no key and no click.
- A shortcut acts once for each press: holding Ctrl+B or Command-B no longer opens and closes
  the navigator at the key-repeat rate.
- When the system does not answer within five seconds whether motion should be reduced,
  Settings says that the setting could not be read; an answer that comes later is still used.
- The log gains no blank line each time a rotation fails on a file that it may append to but
  not read.
- The check of the specifications reports a table whose separator line has another number of
  cells than its header, which GitHub would draw as plain text.
- Error answers of Google's APIs and of its token endpoint are mapped by their documented status,
  reason and OAuth error code, never by their message, and the permission, service and help link
  of a refusal are kept apart for the message the user sees.
- Test stand-ins on the local machine for Google's token endpoint, token information, project
  listing and the connection-test probes, and a stand-in `gcloud`, each answering as the
  knowledge register records. A test build of the desktop network code can route Google hosts
  to them and records every request it sends; a release build cannot.
- The desktop vault: one random 256-bit key per installation, kept in Windows Credential Manager
  on this computer only or in the macOS login keychain, from which every key that seals saved
  data is derived; records are sealed with AES-256-GCM, names hashed with HMAC-SHA-256, and
  service account assertions signed RS256, all with the library that already carries TLS. A
  keychain that does not answer within 30 seconds is reported as unavailable, and a key is never
  created by reading one. Linux follows in M11.
- The desktop store: one database file in the user's local application data folder, created
  readable by the user only on macOS and Linux and never opened through a link. Every batch of
  changes is committed whole and on disk before it is reported done, or not at all; a file cut
  short or damaged opens at its last whole commit or is refused, and a crash between two batches
  loses nothing that was reported saved. One copy of FireCraft holds the store at a time; a
  second is told so, and the hold ends with the process however it ends. Before a migration the
  store is copied into `premigration/`, and the migration does not start when the copy cannot be
  written. One set of conformance tests holds every store engine to the same rules.
- Google sign-in, the parts below the interface: reading an OAuth client file or a typed client,
  the authorization address with PKCE, a listener on `127.0.0.1` for the answer that serves two
  fixed pages and counts requests that are not the answer, opening the system browser on
  Windows, macOS and Linux, the code exchange, renewal with a rotated refresh token, and
  revocation at sign-out. Test stand-ins play Google's page, its token and revocation
  endpoints, and a hostile browser.
- The store in the browser: IndexedDB with the same guarantees as the desktop store's port, and
  the Web Locks API so that one tab writes at a time and a second can take over.
- The calls behind Home and the connection test, below the interface: listing the Firebase
  projects an account can see, page by page; reading one project; and one probe per service
  (Firestore, Authentication, Realtime Database, Storage). A refusal is told apart by its
  documented reason, and for a missing permission or a disabled API FireCraft writes the `gcloud`
  command that grants the role or enables the API, for the user to copy; it never runs it. Text
  that Google sends is cleaned and cut before it can be shown.
- Choosing files: on desktop the system's open and save dialogs, on the web the browser's file
  picker and a download. A chosen file is read in pieces and never kept open or read again
  afterwards; a file being saved appears, or replaces the old one, only once it is complete, and
  nothing is left behind when saving stops part-way.
- Settings and the data on this device from the command line: `settings.get`, `settings.set`,
  `settings.reset`, `settings.export` and `settings.import`, and `data.summary`, `data.clear` and
  `data.erase_all`. Settings this version does not know are kept. A settings file is checked for
  its kind, version, size and depth before anything in it is used. Clearing a family of data or
  erasing everything runs only when `--confirm` repeats the word the command asks for; erasing
  removes the device's key first, so an erasure that is cut short leaves nothing readable.
  Deleting a Google sign-in says that it was not revoked at Google and where to revoke it.
- The engine opens the store and reports one outcome: opened, created, read-only, held by
  another copy, key unreadable, or refused as newer or damaged; while it is not open, every
  command that needs it fails with one error. Commands that change a setting or the data run
  only for the user, and every command that writes passes one safety gate before it runs, whose
  first rule refuses writes to a read-only connection.
- Waiting in time, the same way on desktop and in the browser: a request of a `gcloud` connection
  that arrives in the last ten seconds of `gcloud`'s once-a-minute limit now waits for the minute to
  end and then gets its token, instead of failing with "try again later"; cancelling the request
  ends the wait. A Google sign-in's five-minute wait and a revocation's ten seconds are timed the
  same way.
- Fuzz targets for every parser of outside input (22, in `fuzz/`), each with a seed corpus and
  an ordinary test that runs the same checks over it. The targets themselves are run by hand, with
  `cargo-fuzz` on a pinned nightly toolchain.
- Finding running emulators, the part below the interface: FireCraft asks the Emulator Hub at
  the port set in Settings, reads the locator files the Firebase CLI leaves in its temporary
  folder, and asks each service's default port when no hub answers. A host named in an answer
  or a file is used only when it is a loopback address or an emulator host the user already
  added. A test of an emulator connection asks each emulator and reports each one by itself.
  On the web the files cannot be read, and the app says so.
- Settings are kept between runs. A change shows at once; if it cannot be saved, the setting goes
  back and its row says why. Settings has a time zone, a clock, the two emulator ports and "Find
  emulators at start".
- Settings → Data lists what is saved on this device. You can clear each kind, erase everything
  (by typing `erase`), and export or import settings; an import shows each change before anything
  is applied.
- When the saved data cannot be opened, one notice above the workspace says why and, where it can
  help, offers Try again; nothing saved is changed.
- Connections in the engine: add one with a service account key, a pasted access token or
  another project of a credential already held; test it service by service, with what to do about
  each refusal; list, rename, recolour, duplicate, arrange and group connections; replace or
  remove a credential; and list the projects a credential reaches, marking a connection whose
  project is gone. A connection is saved only with the environment tag the user chose, and not
  when Google does not know its project. A pasted token is kept in memory only and asked for
  again after a restart. Removing a connection or a credential runs only when `--confirm` repeats
  the connection's name, and a key goes with the last connection that uses it.
- Home lists your saved projects in your groups and order, each with its tag, lock, account and,
  when it cannot be used as it is, why and what to do. **Add project** is its one primary action,
  and dropping a key file on the window starts it. Each project has a menu, from its button, the
  keyboard or a right click, to open, test, duplicate or remove it; removing says what happens to
  its credential, and Cancel is focused. Showing Home sends nothing to any project.
- Opening a project makes it the active connection, shown in the switcher, the rail and the status
  bar, with an overview of its project, account and the last connection test of this session.
  Opening sends nothing; **Test again** tests each service and can be cancelled.
- Add connection in the app: choose a method (a service account key or a pasted access token
  now; the others are listed with why they are not available yet), bring the key by choosing
  it, dropping it on the window or pasting it, choose the environment tag (none is chosen for
  you), and see the test of each service with what to do about a refusal. A project Google does
  not know saves nothing and can be retyped. A connection can also get another project of its
  credential, or a new key or token; a key of another service account is replaced only after
  you confirm. A pasted key is hidden, erased from its field once used, and the app offers to
  clear the clipboard. Google's service accounts page opens in your browser on the desktop.
- Google sign-in in the engine, for the desktop app and the CLI: save OAuth clients from their
  file or typed, each with a name; sign an account in through the browser, then keep it or
  decline it; list the signed-in accounts and their projects, which are not stored, and add
  those projects as connections; sign the same account in again or grant it one more service;
  and sign it out. The web app says that Google sign-in arrives in a later release.
- Connecting with the Google Cloud CLI in the engine, for the desktop app and the CLI: FireCraft
  says whether it finds `gcloud` and the sign-in files without starting anything; adding shows
  the program's full path for you to confirm, checks that it is the Google Cloud CLI, shows the
  account its token belongs to for you to keep with a project and an environment tag, and tests
  the connection before it is saved. In the CLI, one run carries both answers: `--confirm` with
  the full path and the expected account in the parameters. The account's projects can be listed
  before one is chosen. A token of another account than the connection's is not used, and both
  are named; an account learned later is offered for you to confirm. A failure names the command
  to run in your own terminal. The web app says that this needs the desktop app.
- Emulator connections in the engine, for the desktop app and the CLI: find the emulators that
  run, which adds nothing and can be cancelled, and see which saved connection already reaches
  each; add one with an address per service, always tagged Local, with the project the Emulator
  UI or a locator file names; and test it, which tells each emulator that runs from one that is
  stopped or is something else. A stopped emulator can be added and is marked running when it
  answers again. The desktop app looks for emulators on this machine when it starts, unless
  Settings says not to. A host of another machine is added only by the user, on the desktop, and
  is marked as not encrypted; one added with `https` is never asked in clear. An emulator
  connection's requests carry only the emulators' own admin token and never go to Google; a
  real connection's never go to an emulator. Locator files of another account are skipped, and
  one that is not a regular file is refused without waiting.
- Google sign-in in the desktop app: Add connection shows how to create an OAuth client and takes
  one as a file (chosen, dropped or pasted) or as a typed ID and secret, shows its client ID in
  full before saving it, and lets you choose among the saved clients. You choose the services to
  grant, continue in your browser, and then keep the account or not; each way a sign-in can end
  is said in words of its own. Home lists the signed-in accounts after the connections, with
  their projects not yet added: add one by choosing only its tag, or type a project ID. An
  account can be signed out after a confirmation that says what ends, and signed in again or
  granted a service from Home, from a connection's overview, or from a test's result.
- A privacy statement, `PRIVACY.md`: everything that leaves your device, to which host and when,
  what opens in your browser, and what the host of the web app records. A test fails when the
  statement and the hosts the app can reach disagree.
- An OAuth client file, or a typed client ID and secret, can be checked without saving it:
  `connections.google_client.check` gives the client ID in full with every refusal saving would
  give. The client of a signed-in account that Google refused, or whose record is gone, can be
  supplied again under the same client ID: the account keeps its grant and its connections, and
  its next renewal uses the new secret. Each service the sign-in offers names its scopes, a
  waiting decision says how many minutes it waits, a key read before a tag is chosen names its
  project and service account, and the change notice names the accounts that were kept, signed
  in again, signed out, or that need attention or are well again.
- The web app keeps its store in the browser: settings and connections are saved in the page's
  IndexedDB under keys that script cannot read, a second tab cannot change them, and service
  account keys are held for the session only, so after a reload a connection asks for its
  credential again. Connections reach their projects and local emulators under the fixed egress
  policy. At the first save the browser is asked to keep the data, and Settings → Data shows its
  answer, with a warning when it may clear the data (and, in Safari, after seven days unused).
  **Erase all data** removes the database, the keys and the session's credentials and returns to
  first run without a reload. A browser that cannot keep data safely (no secure connection,
  IndexedDB, WebCrypto or Web Locks) runs with nothing saved, says what is missing, and points to
  the desktop app.
- Connection settings, from a connection's menu on Home or its overview: its name, tag, read-only
  state, colour, default database, quota project (for a user's credentials only), request
  concurrency and notes. The project and the hosts are shown and cannot be changed. A refused
  value names its field and nothing is saved; Escape cancels.
- Eight connection colours for each theme, each one readable on every background and told apart
  without color vision; a colour is shown beside the tag, never in its place, and named aloud.
- Groups and order: make, rename and remove groups and move a connection into or out of one, or
  up and down, from its menu or with Alt and the arrow keys. Home and the switcher show the same
  order, and the switcher can list connections under each credential instead.
- A service account key or a pasted token can be removed with every connection that uses it,
  after a confirmation that lists them; a Google account is signed out instead. When a key is
  kept because a saved connection that cannot be read may still use it, the app says so.
- Home no longer shows the version under its heading (About shows it); the navigator's sentence
  follows what is open; the overview lines up its test results in columns; the switcher shows
  each tag by text, icon and colour and the lock as a mark of its own; and Add connection offers
  only Done once a connection is saved, warning about long-lived keys once.
- Emulators in Add connection: a project ID and an address per service, prefilled with the
  default ports or with what was found, each service optional and the connection always tagged
  Local. Finding emulators can be stopped and says what it found and what it skipped. A host on
  another computer is added only after a warning that its traffic is not encrypted, and keeps a
  "not encrypted" marker wherever the connection is named; the web app says why it reaches this
  computer only. The test names each emulator as reachable, not running, something else or
  failed. Home lists the emulators found, each with **Add**, and an emulator connection's
  overview shows which emulators run, checks again when you come back to it, and says how to
  start one that is stopped.
- The Google Cloud CLI in Add connection, on desktop: the program's full path, its real path
  and whether a group can change it, confirmed before it runs; the account its token belongs
  to, kept with a project chosen from the account's projects or typed, and a tag, or declined.
  When the CLI is missing, not signed in or prints no token, the command to run in your own
  terminal is shown to copy, never what the program wrote.
- The privacy statement in the app: Settings, Privacy says in short what leaves your device and
  opens the whole statement in place, with the table of hosts laid out for reading at any width.
  Tests hold the app's statement to the hosts the app can reach and to `PRIVACY.md`.
- First run: the first time FireCraft starts with nothing saved, it says in short what leaves
  your device, that it does not look for new versions by itself, and how to begin, with the
  emulators first as the way to try it without touching a real project. Skip or Escape leaves it
  for Projects; it is not shown again on that device until all data is erased.
- The desktop app on Windows and macOS uses the system clipboard: a key, a token or an OAuth
  client file copied in another program can be pasted into Add connection, and what you copy in
  FireCraft can be pasted elsewhere. The clipboard is read only when you paste and written only
  when you copy or cut, never from a hidden field, or when you choose to clear it.
- The release notes say that FireCraft is built to start on macOS 11 and later and that macOS 11
  and 12 are untested; packaging refuses a Mac program built for a later macOS, and a Windows
  installer that would ask for administrator rights.
- The desktop app's `--self-test` also checks that no test-only code is built in and a request
  over loopback, and, where it is asked to on a machine made for the run, a store of its own and a
  keychain round trip on an item of its own; it exits with code 16 when one of them fails.
- Review records under `docs/reviews/`: while the project has one maintainer, `cargo xtask trace`
  refuses to complete a stage while a commit made before that is covered by no recorded review.
- `cargo xtask cross-pr` reports the other open pull requests that touch the same crates, files
  or registries, and `cargo xtask coverage` reports line and branch coverage against the floors
  of the quality specification.
- Checks that change nothing, for the screens and the command line:
  `connections.check_emulator_addresses` reads typed emulator addresses as adding would and says
  which would not be encrypted, and which project the emulators run for;
  `connections.check_credential` names the account of a new key or token beside the connection's
  own before anything is replaced; `connections.credential_users` lists the connections that go
  with a credential before its removal is confirmed.
- The setting `interface.switcher_grouping`: the connection switcher groups by your groups or by
  credential, exported and imported with the other settings.
- At most a connection's **Request concurrency** of its requests are in flight at once; the
  others wait their turn in order, and a change of the setting applies to the requests not yet
  started.
- Listing the projects of a Google Cloud CLI account while adding it uses the token printed when
  its location was confirmed, so the CLI is not run a second time.
- A command palette (Ctrl+K, Command-K on macOS) finds commands, open tabs, connections and
  settings by fuzzy search, shows each one's shortcut, and lists the ones used last first. Every
  menu item, shortcut and palette entry runs the same action.
- Tabs for the open connections, each named with its environment, and closed with its button.
- Settings can be reset as a whole or one section at a time, after a question whose default
  answer is Cancel.
- About gives diagnostics to copy: version, build, platform, renderer, what this platform can do
  and the errors shown since start by category, with no project ID, path, document data or
  credential. Verbose logging can be turned on for one session and shows a marker in the status
  bar while it is on. On the web, About says where the page came from and its build hash.
- The web app says on Home that the desktop app or a copy you host yourself is the safer choice
  for production credentials.
- End-to-end tests of Google sign-in through the CLI: a test build opens Google's page in a
  stand-in browser, and the tests cover a sign-in that is kept, refused, left unanswered or
  ended by Google, the scopes asked for, signing out, and working without a network. Every
  end-to-end test now also fails when its program sent a request to a host off the allow list
  or with an identifier the API does not need.
- The connection screens, completed. On desktop, Add connection and first run offer what this
  computer holds: the Google Cloud CLI with its application default sign-in, and the key file
  `GOOGLE_APPLICATION_CREDENTIALS` names, found by path alone; nothing is run or read until you
  confirm it. A key read names its project and service account before you choose a tag, and
  replacing a key with one of another service account names both. Once a key is kept, the app
  says it no longer needs the file. A connection that needs attention says why in words and what
  to do for its kind of credential, on Projects, in the switcher and on its overview. A Google
  Cloud CLI connection asks before it uses an account its token now names, and when the program
  changed it is not run until its location is confirmed again. **Refresh the project list**
  reads again which projects a pasted token, the Google Cloud CLI or a Google account can reach,
  and marks a connection whose project is gone, never removing it. A connection imported without
  its credential says how to give it; a Google sign-in begins with its client. The overview names
  the kind of credential, when the connection was added and last used, and how to revoke the
  credential where it was issued. Dates and times follow the time zone and clock settings.
  Choosing an OAuth client is checked by the engine before anything is saved, the waiting
  decisions of a Google sign-in and of the Google Cloud CLI say how many minutes they wait, and
  running the Google Cloud CLI for the first time is a caution with Cancel focused.
- The manual release checklist (`docs/release-checklist.md`): the steps a person follows before a
  release, on which systems, and what to record, for every requirement checked by hand. `cargo
  xtask specs` fails when such a requirement has no entry, or an entry names another.
- A guide to hosting the web app yourself (`docs/guide/self-hosting.md`): checking the archive,
  the media types and headers to send, and when to write `canonical-origin.txt`.
- `cargo xtask package hosting --origin <address>` writes the files of a deployment of the web
  app for that address: the site, `canonical-origin.txt` and a `firebase.json` with the headers
  for it. It refuses an address the web app would not read as exactly itself, and a configuration
  that would not serve `canonical-origin.txt` as it is. It deploys nothing.
- `firecraft-cli run` answers the decision a Google sign-in leaves in the same run with
  `--answer keep`, `decline`, `replace` or `keep_held`, and prints the sign-in's result and the
  answer's together; an answer the decision does not offer is refused naming those it offers.
- A Google Cloud CLI connection whose token now names another account can be switched to that
  account with `connections.switch_principal`, which names both accounts and saves nothing until
  the user confirms with both.
- When a connection was last used is kept with it, so it is still shown after a restart. It is
  written when the connection is added or tested and at most once an hour while it is used; a
  failed write is logged and never fails the request.
- The settings file has a JSON Schema, `docs/formats/settings-v1.schema.json`, generated from the
  settings the program defines.
- The desktop on Windows and the browser can tell the program the system's offset from UTC and
  whether it shows a 12- or 24-hour clock.
- The release notes list the known problems of the release, and say what the desktop app keeps in
  the system keychain and what macOS may ask after an update. The known problems are kept in
  `packaging/known-problems.md`, and the notes cannot be written without them.
- A procedure for withdrawing a harmful release (`docs/guide/withdrawing-a-release.md`): who
  decides, how the release page is marked, how the web app goes back to the last good release,
  and when an advisory is published. A published release is never deleted.
- A user guide (`docs/guide/`): connecting, each method, what the device keeps, `firecraft-cli`.
- A refused service account key says the step to take: set the clock, replace the key, use
  another service account, or enable it.
- **Use this account** switches a Google Cloud CLI connection to the account the CLI is signed in
  to, after a caution that names both accounts.
- Times follow the system's time zone and its 12- or 24-hour clock where the system reports them
  (Windows and the browsers do); Settings says what the system reports.
- When Google refuses a key and this computer's clock may be the cause, Projects, the overview and
  `firecraft-cli` show this computer's time and, where Google's answer gave one, Google's time.
- On the web, when looking for emulators reaches the Firestore emulator but not the Emulator Hub
  or the Realtime Database emulator, Add connection says that the browser may be the cause and
  that the desktop app can reach them.
- A settings file carries your connections, never their credentials: on import you choose for
  each one to add it, skip it, replace the saved one or add a copy, and confirm each change that
  makes a replaced connection less safe; an added connection asks for its credential.
- `cargo xtask canary` checks, when someone runs it, that every Google host the web app calls still
  answers a browser's cross-origin requests: it sends each host one preflight without any credential,
  for the method and headers the web app's request needs, and names any host whose
  answer no longer allows them.
- The setting `network.retry_attempts` (5 by default, from 1, which means no retry, to 10), set
  with `settings.set` and carried by a settings file like the others: how many attempts a request
  of the Firestore explorer will get in all. Its requests are retried after a rate limit or a
  network failure with a growing random delay, or the longer wait Google's answer asks for, never
  later than a minute after the first attempt; one that changes data is retried only when sending
  it twice cannot change anything twice.
- The workspace holds tabs of several types in up to four panes, split side by side or one above
  the other (`Mod+\`, or the tab menu) and resized with the keyboard or the pointer. Each tab shows
  its type, connection and environment, can be pinned, renamed, duplicated, moved by dragging or
  to the next pane, and given another connection; its menu and the command palette offer every
  action. A tab keeps its last 50 places for **Back** and **Forward**, **Clear results** empties
  it, and **Recently closed** reopens the last 20 tabs closed. A tab that is not loaded says what
  **Load** will request; a tab with unsaved changes shows a dot, and leaving or quitting asks
  once. Below the Medium width the panes show one at a time in one tab bar.
- A connection's resources: a Firestore database, a Realtime Database instance or a Cloud Storage
  bucket can be added by hand (`connections.resources.add`) and removed
  (`connections.resources.remove`); an instance or a bucket is added only once its address or
  name is typed back, since it may belong to another project. Each resource can be marked
  read-only (`connections.read_only_marks.set`): a command that would change it is refused before
  anything is sent, and the mark is removed only once the resource's name is typed. The
  connection's details list its resources, their marks and the project number once read.
- Firestore reads from the command line: `firestore.databases.list` lists a project's databases
  with each one's edition, mode, access, location and point-in-time recovery, says which cannot be
  opened and why, marks those no longer listed, and gives the console's address when there are
  none; `firestore.collections.list` lists collections a hundred at a time;
  `firestore.documents.list` lists a collection's documents a page at a time, optionally with the
  paths that hold no document; and `firestore.documents.get` reads one document. Documents are
  printed in Typed JSON. Where there is no document, `gone_at` in the answer is the server's time
  at which there was none; the answers of a deletion, of a refused change and of an activity
  look-up have it too. An emulator connection reads its own emulator.
- The setting `behavior.firestore_page_size` (50 by default, from 10 to 1000): how many documents
  a page of a collection holds. A command can ask for its own page size in the same range.
- A meter of what this session read, per connection, database, tab and path, with exact counts
  and estimates apart and emulators apart: `usage.session.get` shows it and `usage.session.reset`
  sets one connection's figures, or all, back to zero. It holds no document data.
- The store keeps the families of M2: the workspace session, saved queries, query history, known
  names, the activity log with its undo snapshots, usage history and saved views. **Settings →
  Data** lists each with its count, size and retention, and clears each on its own; clearing the
  activity log clears its undo snapshots, and clearing the snapshots marks the entries that named
  them.
- Old data is removed by itself: at start-up and once a day, query history, known names, activity
  entries and usage history older than their retention, and, when the saved data reaches 90% of
  its size limit, undo snapshots and then the oldest activity entries until it is under 80%.
  **Settings → Data** says what the last clean-up removed and why. Ten new settings set the
  periods and limits; a change that shortens one is listed for confirmation when imported.
- The copy of the saved data kept before an update is deleted with any saved data the user or the
  clean-up deletes, and **Settings → Data** shows it, says why it is kept, and deletes it on
  request.
- Firestore queries from the command line: `firestore.documents.query` runs a saved query's JSON
  one page at a time, with the cursor of the last page and that page's read time, and prints each
  document as a line of JSON as it arrives, then the page's facts; `firestore.documents.aggregate`
  runs up to five counts, sums and averages in one request; `firestore.queries.run_many` runs one
  query on up to twenty collections, collection groups or databases and says for each what it
  read or why it failed. A query is checked against Firestore's limits before it is sent, with
  every broken limit named at once; a refusal for a missing index shows the server's message and
  the fields of the index the query may need; a stream that breaks keeps the documents it
  delivered. The meter counts queries under their collection, or under the collection ID of a
  collection-group query.
- The setting `safety.large_read_items` (1000 by default, from 1 to 1,000,000): a query or a
  listing that would load more items than this stops before the page that would pass it until it
  is confirmed, with `--confirm <a number not less than the threshold>` from the command line. It
  then reads no more than that many and asks again past it. A document skipped by an offset counts
  as one item, a query's own limit is taken into account, and a run on several targets is judged
  by its total. `firestore.documents.list` takes the count already loaded as `loaded` and gives
  the new one back. Raising it is confirmed on its own when a
  settings file is imported.
- FireCraft remembers for itself: the database and collection names its listings saw, for
  completion without a request; a history of the reads, writes and deletes it caused, by day,
  connection and database, with the emulators' apart, written at most once a minute and as a run
  of the CLI ends; and, for the interface, the open tabs and panes, saved views and the layout of
  each kind of collection. A saved view gives its filter's values only on the connection and
  database it was saved on. Each has its command (`known_names.list`, `usage.history.*`,
  `workspace_session.*`, `data_views.*`).
- `utilities.ids.generate` makes a UUID, a short ID, a Firestore-style document ID or a random
  integer on the device.
- A passphrase for the data the web app saves, in the engine: `vault.passphrase.set`,
  `vault.passphrase.change` and `vault.passphrase.remove`, `vault.unlock` and `vault.status`. Once
  one is set, every key of the store is kept only wrapped under a key derived from it with
  Argon2id, so nothing saved can be read after the page is loaded again until it is given; it
  cannot be recovered when it is forgotten. Under a passphrase, and only then,
  `connections.save_credential` keeps a connection's service account key in the browser. The
  screens for it are not made yet.
- Saved queries on the command line: `firestore.queries.save`
  keeps a query under a name, in a folder, for one connection, a chosen set of databases or every
  connection, from its query JSON or from an entry of the history; `firestore.queries.list` pages
  and searches them, and others rename, move, duplicate, delete, export and import them.
  `firestore.queries.run` runs one where its scope says, with the values it asks for, and passes
  over a database whose connection is gone or now another project's, saying so.
- The query history: a query run with `recordHistory` is kept with the values it was given and
  never its results, and is listed, searched, shown, deleted and cleared with
  `firestore.history.*`. A run is written after the query has been sent on its way, so that the
  history neither delays nor fails it, and goes with its connection when that is removed.
- The format of a query file, FireCraft's query JSON, has a JSON Schema in
  `docs/formats/query-v1.schema.json`.
- Firestore in the new interface, for reading: the sidebar lists the databases of a project, their
  collections, documents and subcollections, each loaded when it is unfolded, and opens a database
  by its ID where the project does not list them.
- Collections as a table, a tree or JSON, read a page at a time, with the type of every value, rows
  sorted among what is loaded, a panel with the details of a document, and cards in a narrow window.
- Documents in tabs of their own, with nested values, references that open what they name, their
  subcollections and their metadata.
- A count of the reads of this session in the status bar, apart for emulators, and a question
  before a read above the limit in the settings.
- Copying of cells, rows, paths and documents as text, Typed JSON, plain JSON or CSV; a text that a
  spreadsheet would run as a formula is made harmless in CSV.
- A read of Firestore that was declined, stopped or refused says so in the tab and in the sidebar,
  with a button to try again. A refresh replaces what is shown only when its answer has come; until
  then, and after a refusal, the rows from before stay and are marked as not refreshed.
- The question before a large read names the connection with its tag, the database and the
  collection, and says how much was read and how much the next page can add.
- Settings in the new interface, with a search over names, choices and shortcuts: appearance,
  behavior, safety, privacy, data and About with every license. A change that weakens a protection
  is asked about with its old and new value.
- What FireCraft saved on this device, by kind, with what cannot be read, and its clearing; an
  import of settings and connections that shows every change before it is made.
- Screens for the passphrase of the web app (unlock, set, change, remove, go on without the saved
  data), and for a locked keychain, damaged data and data that another FireCraft holds.
- A first start that says what FireCraft keeps and sends, and offers the sign-ins and the emulators
  found on the computer.
- The command palette in the new interface, from its shortcut or the top bar: commands, open tabs,
  connections, the databases and collections seen before, and settings, in groups that a typed
  first character chooses. It sends no request.
- A query builder over the documents of a collection: conditions with every operator and typed
  values, groups of them, order, limit, the fields to return, and all collections with the same ID.
  Field names are completed from the loaded documents, and each part that cannot be sent says why.
- A query as JSON, in step with the builder, with a mistake marked at its place; a query can be
  copied, and pasted as JSON or as the body of a REST request.
- Counts, sums and averages of a query, calculated when asked for.
- A query that the server refuses shows the index it may need, as a list to copy.
- A filter of the loaded rows by conditions and by text, which sends nothing and can be added to
  the query to run on the server.
- A query that is being written stays with its tab: going back, or to another tab, and returning
  finds it as it was.
- The history of the queries you ran, in each collection and for its whole database: open one
  without running it, run it again, save it, delete it, or clear all of it.
- Saved queries, by name and folder, in the navigator and the command palette: open, run, change,
  rename, copy, move and delete them. Each belongs to a database, a connection, or all connections.
- Queries that ask for values when they run, each with the editor of its type, and saved queries
  that ask which document of their path to read below.
- In `firecraft-cli`: create, edit, copy and delete Firestore documents, delete or change up to 500
  at once, and undo each of these. A document that changed meanwhile is never written over: both
  versions are shown. Every change is in an activity log, which can be listed, exported and cleared.
  A change that cannot be undone says so and why before it is made, and has to be confirmed as such
  with `--confirm not_undoable` beside its other confirmation. One that has to read more documents
  than `safety.large_read_items` first asks before it reads them.
- Firestore documents can be changed: fields of every type are edited, added, renamed, moved and
  removed at any depth, in the details beside the table, in the document's tab, as Typed JSON and,
  for single values, in their cells. What a save changes is shown before it is sent. When somebody
  else changed the document meanwhile, both versions are shown and the user chooses. What is not
  saved is marked on its tab and asked about before it is left.
- Firestore documents can be created, duplicated and deleted, one or several selected ones, and the
  last change can be undone from its notice or from the command palette. Where others changed the
  documents since, both versions of each are shown, and the user decides for each of them. When the
  last change cannot be undone, or its answer was lost, FireCraft says so and undoes no earlier one
  in its place; going to an earlier one is a step of its own.
- A document that holds a value FireCraft does not know no longer hides the others of its page.
  Collections, queries and the navigator show the others and say how many are left out, and the
  results of the commands count them as `unread`, which the CLI also says on its error stream.
  Copying or deleting everything at once, or changing a field in all of it, is refused while some
  are left out; rows that you pick are copied and deleted as before.
- Activity: the log of every change FireCraft made to a project, opened from the top bar, the menu
  or the command palette. It is searched by document path and narrowed down by connection, service,
  outcome and time; an entry opens to what it did to each document, what became of it and whether it
  can be undone, and undoes it or makes it again. An entry without an answer can be looked up: its
  documents are read, the log compares them with what it kept, field by field, and the entry takes
  the outcome when that is certain. When it is not, it says why, such as a later change that wrote
  the same fields. Where its connection has another name or environment today, the entry says so.
  The log is exported to a file, without values and earlier versions unless you ask for them, and
  cleared after a confirmation.
- A field can be added, renamed or removed in several Firestore documents at once, the selected or
  the loaded ones, from a column header, the menu of the selection or the command palette. What
  becomes of each document is shown before anything is sent, with those left as they are and why;
  all of them are changed together or none is, and the change can be undone as one.
- Settings: above how many documents a change on a Production connection asks first, and whether
  what a change replaces is kept for Undo. Turning that off asks whether what is kept already is
  deleted at once or stays until its entries in the activity log expire.
- Go to path: `Ctrl+P` (`Cmd+P` on macOS) or the command palette opens a collection, a document or a
  database by its path, with suggestions from the names already seen. Where a path can be read in
  two ways both are offered, and a path that breaks a rule of Firestore is refused with the rule. A
  collection view opens a document by its ID, exactly as it is typed. The full resource name of a
  document or a collection is read as its path when it is of the connection's own project.
- The header of a column sorts on the server too: the order is put into the query that is shown, and
  the first page is read again. The menu says so, that an index may be needed, and that the query is
  run as it is written now when that is not the one that was run last.
- The columns of the table can be hidden, pinned, moved and given a width: from a column's header, by
  dragging it, or in the list of all columns. The arrangement is remembered for every collection of
  the same pattern on the connection. A copy says how many hidden columns it leaves out, and the
  question before a deletion that hidden fields go too.
- Expand value shows a long value whole over the table: text with its line numbers, maps and arrays
  as JSON that folds, with a button that copies exactly what is stored.
- Find (`Ctrl+F`, `Cmd+F` on macOS) searches everything that is loaded in the table, the tree, the JSON
  view or the details panel, without a read: it frames the matches, says which of how many is the
  current one, and steps through them with `F3` and `Shift+F3`. The current match stays on its cell
  when more rows come or the order changes. A cell that is being edited stays that cell: when it is
  out of view, a line says which one it is and leads back to it. In a result of several targets it
  searches the documents of all of them.
- A block of cells is taken by dragging over them or with Shift and the arrow keys, and copied as
  text for a spreadsheet or as Typed JSON, from its menu and from the command palette too. Dragging
  over the row numbers selects rows. A block selects no document: Delete does nothing with one.
- **Copy columns** copies the values of the columns that are chosen, of the selected rows, as CSV,
  JSON or JSON Lines, with or without their types, and each value once when that is wanted. It is
  offered by the menus of rows, of blocks of cells and of headers, in results of several targets
  too. The CSV keeps a spreadsheet from running a value as a formula, and says that it changes it.
- Loaded rows are sorted by several columns: Shift with a click on a header, or its menu, adds a
  column to the order. Each header shows its direction and its place, and the menu puts the whole
  order into the query too.
- The rows of a result of several targets are filtered as those of a collection are, with
  **Filter loaded** or **Filter by this column**, and the documents of each target are counted, or
  the totals of the query calculated for each, from the menu of the result.
- Screen readers are told how many documents were loaded and whether more may exist, and when a
  count or the totals are there. The table and the tree say the same of themselves, with the number
  the server counted.
- Text from a spreadsheet or another table is pasted into the cells of a table with `Mod+V`, from
  the menu of a cell or the command palette. A preview shows what changes in each document and which
  values do not fit, before anything is sent, and one Undo takes it all back.
- **Columns** also lists what is known about a document besides its fields: when it was created,
  last changed and read, its full path and its estimated size. They are hidden until they are
  chosen, and are sorted, searched and copied as the other columns are, in results of several
  targets too. What is not known is said to be.
- The row of a document that a change deleted stays, marked "Deleted", and shows what the document
  held; nothing changes it from there. A document that the query no longer finds after a change is
  marked "No longer matches". Both are counted at the foot, in results of several targets too, and
  go when the rows are read again.
- Tabs can be dragged to another place, duplicated, pinned, renamed and closed together, from
  their menu and from the command palette; **All tabs** lists them where they do not fit. **New
  tab** opens a tab of the database in use with **Go to path** open in it, and reads nothing.
- **Recently closed** lists the last tabs that were closed, with their connection and environment,
  and opens one again with its query, local filter and view, not loaded; once it is loaded it
  scrolls back to where it was, as far as its first page reaches. **Clear results** empties
  a tab and keeps them.
- The workspace is split to the right and below into up to four panes, resized with the pointer or
  the keyboard, and tabs are moved between them. A document that several panes show is edited in
  one of them. A narrow window shows one pane at a time and keeps the split.
- The open tabs, their order, panes, pins and titles are there again after a restart. Nothing is
  read until **Load** is chosen, and a tab says what that reads. A tab whose connection cannot be
  read stays in its place and says so. Closing the window looks for unsaved changes again after the
  tabs were saved. A tab comes back with the query that it ran, with the values that were given to
  it, however soon the window closes after it, or says that it does not. When the saved tabs cannot
  be read just now, the workspace says so and offers to try again.
- **Page size…** gives a tab a number of its own for the documents that it reads at once, from 10
  to 1000. The columns of a tab, their widths, the order of its loaded rows and its page size are
  there again after a restart.
- **Peek** shows a document or a saved query over the tab, to be read only: from the menu of an item
  or of a part of the path, from the command palette, with Shift+Space, or by a click with Alt held.
  On a reference it shows the document that it refers to. What the tab has loaded costs nothing;
  anything else says that it is one read before it is read. **Open in tab** makes a tab of it
  without reading it again.
- The path of a tab can be typed over and copied, and each part of it has a menu. A long path shows
  its ends and lists the rest, each with the same menu. A path that is not valid is refused with the
  segment and the rule it breaks. With less room more of it is listed, so that names stay whole, and
  the field to type a path in has the whole line.
- **Change connection** shows the same path, query and view with another connection. What was read
  goes at once, and so does the local filter; where the database is not known there, those that are
  known are offered.
- One query on up to 20 targets: databases of one or several connections, collections and
  collection groups. Its results stand in one read-only tab with a Target column that stays in
  place. Each target is read, paged, counted and refused on its own, and a row opens in a tab of
  its own connection.
- A query saved for a set of databases runs on all of them from its menu. A database whose
  connection is not saved any more is shown and skipped, with the reason.
- The saved queries, or those of one folder, are exported to a settings file that holds nothing
  else, and imported from one. Before anything changes, the import says what is new, asks what
  becomes of queries that are saved already, and asks which connection is meant where several
  reach the same project.
- A written query is saved to a file and opened from one, in the menu of the query and in the
  command palette. A file that cannot be read whole changes nothing and says why; one that can
  opens without running, and never over a query that was written and not kept.
- The saved queries that fit a collection stand as chips over its results: one click runs one, and
  the pencil beside it opens it in the builder. **Save current query** saves in one step, under the
  collection's ID and the time, and offers to rename it.
- **Columns** adds a column for the path of any field, whether or not a loaded document has it, and
  removes it again. A map can be split into a column for each of its fields, from its header or from
  **Columns**; its own column stays while a document holds something else there. Both are remembered
  with the layout, and with a tab over a restart.
- The query builder offers **starts with** for a text and **between** for a range, and writes each as
  the two conditions that are sent. Where the documents start and end is entered there too, a value
  for each order, and **Start after this document** in the menu of a document writes it in.
- **Saved views** in the menu of a collection keep how it is shown under a name: the columns, their
  order and widths, the sort, the local filter and the kind of view. They can be applied, replaced,
  renamed and deleted, and the one with the star is how the collection opens. The values of a filter
  are given back only on the connection and database they were saved with. A filter by document ID
  means the same IDs under another parent document.
- The result of a query on several targets has columns like those of a collection: they are moved,
  hidden, pinned, added and split, and take the layout and the saved views of the collection path
  that all targets share. A value is shown whole with **Expand value**, the tab scrolls back once it
  is loaded again, and **Start after this document** writes the query for the target of that
  document into a tab of its own.
- A result of several targets follows what is changed or deleted elsewhere, reads as many pages
  again as it had when it is refreshed, and drops the documents of a connection that was removed or
  is another project's by now. Its tab, the top bar and the status bar say how many connections it
  has, under the tag of the one that asks for most care.
- An exported settings file holds the settings, the connections and the saved queries as you choose
  them; the saved queries, which may hold values from your data, are left out until you do. An
  import brings the three in at once, and the queries find the connections that come with them.
  `settings.export` takes `sections`, and `settings.import` the section `savedQueries`.
- When saved queries come from a file, each one that is saved already has its own choice: skip,
  replace or add as a copy. The list says which names get a number, that a replaced query cannot be
  brought back, which queries are added, and which are for a connection that is another project's by
  now. It asks about every connection of the file that could be several of yours, however many.
- What a closed document shows on its line in the tree is the user's choice: nothing, the whole
  document, chosen fields, or a template such as `{name} ({$id})`, whose mistakes are said with
  their position as it is typed. It is chosen for a collection path or for the whole app in
  Settings, and saved views keep it.
- The menus of collections, documents, cells, fields, references, path parts and saved queries hold
  every action that fits them, and the command palette offers the same ones for what is selected.
  What cannot be done is there with the reason.
- **Count the documents** counts a collection from its menu, with the reads it cost. It is no run of
  the history.
- **Add a collection** creates one with its first document, below a database or a document.
- A reference is opened in a new tab with Ctrl and a click, or Cmd on a Mac, and from its menu.
- Keys for what has the focus: run the query (`Mod+Enter`), create (`Mod+N`, `Alt+N` in a browser),
  delete after the question (`Delete`), and copy and paste the query of the builder. Menus show the
  keys, and Settings lists all of them.
- A query is saved for databases that are chosen, of one connection or of several.
- One saved query is exported from its menu, beside a folder and all of them.
- **Generate a UUID**, a short ID, a document ID or an integer in a range, from the command palette:
  to the clipboard, or into the text field that had the focus. Nothing is sent or kept.
- The tab of a query says whether it shows a collection, a collection group or the result of a
  query. On an emulator the query builder says that indexes are not checked there, a refused scan of
  keys in descending order says what to do instead, and the question before a deletion says that an
  undo does not bring back the create time.
- A tab says for as long as it lasts that its connection's credential failed or that nothing
  answered, with the button for the next step, also when it was just restored. Where nothing
  answers, a network that requires a proxy is named as a possible cause: FireCraft does not
  support one before release 0.2.
- In a narrow window the button **Status** of the status bar lists what the bar has no room for.
  On an emulator the bar says that Security Rules are not applied.
- In the web app the status bar always shows whether a passphrase protects the saved data and
  whether it is locked, and leads to **Settings → Data**.
- A service account key can be saved in the browser under your passphrase with **Save on this
  device**, while adding it or later on the connection's overview. The key is asked for again, since
  FireCraft does not hold its text.
- A single Firestore database can be marked as read-only, in the list of databases, in its menus, on
  its tab and from the command palette; taking the mark away asks first. A database added by its ID
  can be taken off the list again in the same places.
- A project without a Firestore database says so, with the address of the console's page that
  creates one and a button to list the databases again.
- A connection's overview shows the command and the page that help when a permission is missing or
  an API is turned off.
- A connection's settings have a field for notes.
- **Settings → Data** sets how long the activity log is kept and its size, how much one change
  keeps for Undo, and the size limit of the saved data. A lower number that deletes something says
  what, and asks first.
- **Settings** sets where short messages appear, how long they stay, and whether an action that
  succeeded is said.
- The first start says how to install the Firebase CLI and start the emulators when none runs.
- **Usage history** in the menu shows what FireCraft counted by day, database, source and path,
  which of it is an estimate, and the writes that failed or whose outcome is not known. The count in
  the status bar can be hidden.
- A request that waits before it is sent again says why, for how long, and which attempt follows.
- Automatic counts, off until they are turned on in a connection's settings: of the collections in
  the navigator when they are listed, and of a query once it stays unchanged for a second. In
  Production their cost is confirmed first.
- Starting the desktop app a second time shows the window that is open and opens no other.
- **Settings → Appearance** sets how values are shown everywhere they are shown: font and text size
  of data, grid lines, one width for every column, previews of maps and arrays, the form of
  timestamps and geopoints, digits of numbers, quotes, the label of an empty string and the length
  of identifiers. A view of a collection can switch its previews by itself. What is copied, edited
  or exported stays the exact value.
- A web address in a value is opened from the menu of its cell or field, and one in the answer of a
  refused query from its message, after a question that shows its host, all of it and every hidden
  character. One longer than 4,096 characters is not opened, which its entry says.
- The details beside a table show a document's fields, its JSON with or without types, and what is
  known of it: its path, times, number of fields and estimated size against the limit. They open and
  close with a button or `Mod+I`, are as wide as the user drags them, and are as they were left after
  a restart. A document near its size limit says so there and in its editor, with both numbers.
- **Edit as Typed JSON** leads from the JSON of a document to its editor.
- Comparisons of two versions can be read by field or line by line, one below the other or side by
  side.
- The Typed JSON editor formats its text without changing a number or a type, wraps long lines,
  inserts a snippet for every marker, shows times in the display time zone and where a reference
  leads, and offers to open a web address. It takes text of up to four times the size limit of a
  document; one above 256 KiB is checked when the typing pauses, and always before it is saved.
- A document can be saved to a Typed JSON file from its menus and from its editor, and loaded from
  one into the editor, which sends nothing before it is saved. What is typed is replaced only after a
  question.
- The editor of a bytes value loads the bytes of a file, up to the size a value may have.
- **Expand all** and **Collapse all** in the menu of anything in the tree that can be opened. Expand
  all also loads what is not there yet. It asks before it sends more than 20 requests, a number that
  Settings changes, and can be stopped, which keeps what has come.
- A value is edited in its cell of the tree, as in the table: with `Enter` or `F2` on its name or its
  value. Nothing is saved before the question that shows the change.
- **Select across parents** over the tree selects documents and values of different collections
  together. Every action on them says that it is for each selected path or item; documents that are
  selected together are changed or deleted in one step.
- A change of several documents in the tree says how many of the selected paths have no document and
  are left out.
- The column of names in the tree is as wide as its names, and can be dragged; each collection path
  keeps its width. A double click makes it follow the names again.
- **Panels**, a fourth view of a collection beside Table, Tree and JSON, show a path side by side:
  choose a document, and a panel beside it lists its collections and fields; choose one of those, and
  the next panel shows what is in it, as deep as it goes. In a list the arrow keys go from panel to
  panel, and a narrow window shows one panel at a time with a button back. A panel reads its first
  page when it is opened, and more only when asked.
  - Each panel has a filter over the names that are loaded, a menu for each of its lines, and a
    button that shows it as a list, a table, a tree or JSON, whatever the others are. A table is for
    documents only.
  - Values are edited in the tables, the trees and the lists of the panels, in a list with F2 or a
    double click, since Enter opens there. Documents that are selected in one panel are changed,
    copied or deleted together, and Find searches the panel that is in use.
  - The tree of a panel has **Select across parents** too. What is done with the selection names the
    path that the panel shows, and is never done with that of another panel: a menu that is still
    open when another is used deletes or changes the documents that it named, and copies nothing.
  - The path, the view and the width of each panel come back after a restart, and with a saved view.
  - A document is created in the collection of the panel in use, by the key, the button, the menu and
    the palette, and what is of the tab alone, as its count, its query and its filter, names the
    collection it is of.
  - Cells are taken as a block, copied and pasted into in the table of a panel as in that of a
    collection. The dialog of a paste names the collection it writes to, and nothing is pasted when
    the panel shows something else by then. A panel that is shown in another way says where a paste
    is taken, and so do the tree and JSON of a collection and the tab of a document.
  - When the window becomes narrower, the panel in use stays in view.
  - `Mod+C` in a list copies the ID of a document, the name of a collection or the value of a field,
    and the menu of the line names the key beside the entry that does the same.
  - **Columns** above the panels chooses the columns of the table in use and names its collection.
  - **Details** stand beside the panels as beside a table: they show the current document of the
    panel in use, name its path and read nothing. What is typed there stays with its document when
    another panel is used. In a narrow window the document opens in the same tab,
    in the place of the collection.
- `F6` and `Shift+F6` go to the next and the previous area of the window: the navigator, the tabs, the
  toolbar, the query, the documents, the details and the status bar. Each takes the focus back where
  it had it last, and the panels are one stop. In a browser, which needs `F6` itself, the keys are
  `Alt+Shift+]` and `Alt+Shift+[`. The command palette has both commands.

### Changed

- A pasted line break is no longer made a space, nor cut without a word. Where a name, an ID, a path
  or a text value is entered in one line, a paste that holds one is refused with the reason, which
  says where such a text can be written, such as the JSON of the document. Where a number, a time or
  a text to search for is entered, line breaks at the end are left out and others refuse the paste.
- The line that says that edited documents are not in view no longer calls their changes "not saved"
  while it is not known what became of a save.
- The colour of a connection is chosen from options that each keep their swatch beside their
  name, set further apart, wrapping as whole options in a narrow window; the gallery shows the
  eight connection colours in both themes.
- Adding emulators reads each address as you type it, exactly as adding reads it: the form says
  which address cannot be used and why, which would travel unencrypted, and which project the
  emulators run for. A project ID that differs from theirs saves nothing and names their project;
  `connections.add_emulator` answers it, rather than failing.
- Replacing a credential reads the new one first and asks for a confirmation only when it belongs
  to another account or one of the two is not known, naming both. Removing a key or a token lists
  exactly the connections that go with it, as the engine counts them.
- A refused connection setting is the one the engine names, and it takes the focus. How the
  connection switcher groups its list is kept with the other settings.
- In the web app, first run and Add connection say where production credentials are safer, before
  any way of adding one. The emulators method says that the browser may ask to reach this
  computer before it looks, looks only when asked, and in Safari on an HTTPS page says that the
  browser cannot reach emulators here. When the page keeps nothing because its address is not
  the site's main one, or that address could not be read, Projects and Settings, Data say so.
- Errors said on Projects, in Settings, Data, in the Google account screens and in a connection's
  settings are counted by category and code in the diagnostics, as error panels were.
- Add connection holds the text of a key or a token only until the command that needs it has
  answered.
- Add connection says that Security Rules do not apply on every way in, not only on the page
  that offers the methods.
- On macOS, times follow the system's time zone and its 12- or 24-hour clock, as on Windows and in
  the browsers; Linux still shows UTC on a 24-hour clock and says so in Settings.
- The CLI's help for `--confirm` names the text that each command asking for a confirmation
  expects, not only those of `data.clear` and `data.erase_all`, and says that a refusal names it.
- A pasted token's account is shown as "Unknown (pasted token)", or as its label marked as a
  pasted token that was not checked, on every screen. Grouped by credential, the switcher puts all
  pasted tokens under "Pasted tokens" and all emulators under "Emulators".
- On Projects, the state of a connection that is not ready is written as one block beside its
  icon, across the whole entry.
- The test report of Add connection shows this computer's time and, where Google's answer gave
  one, Google's, for a refusal the clock may have caused, in the words of the overview.
- The import dialog's title names what the file holds that it can bring in: settings,
  connections, or both.
- Grouped by credential, the switcher tells two keys of one service account apart by the last
  four characters of each key's ID, and one Google account signed in with two OAuth clients by
  the clients' names; a heading that is alone keeps the account alone.
- Add connection says that FireCraft acts with the IAM permissions of the connection's credential
  in Google Cloud.
- In the web app, Settings says, where "Find emulators at start" would be, that the web app looks
  for emulators only when asked, because a browser may ask for permission before a page reaches
  this computer.
- The store is now of format 2: the first time this version opens a store an earlier version
  wrote, it keeps a copy of it first, then upgrades it, the CLI as well as the app. A record that
  is numbered in its list never takes a number used before, even after every record was deleted.
- Saved connections and credentials move to their second version, which can hold a connection's
  project number, its resources and their read-only marks, and a manual proxy's credentials; a
  saved service account key now holds its own ID. Connections saved earlier keep everything they
  had.
- The settings file is now written at format version 2, which adds those members of a
  connection; files of version 1 are still read. An import asks you to confirm, one by one, each
  connection it would add or change that skips single confirmations or counts automatically, and
  a resource that a file lists is never taken as found on this computer.
- The refusal `command.confirmation_required` always has the facts `confirm` and `confirm_with` as
  two lists of the same length, one item for each confirmation that is missing; the CLI prints
  them as JSON arrays.

- Comparisons write a number, a time, a reference and bytes in one line as they are read, with the
  type beside it: the integer `36` and the double `36.0`. JSON notation stays inside maps and
  arrays.
- `activity.list` reads the log from its newest entry and stops when the page is full. `total` is
  empty while a narrowed-down listing has more pages. `total` and `unreadable` are exact once
  `read_to_end` is true; until then they are the most and the least there can be.
- The CLI has `activity.look_up`, which finds out what became of a change without an answer. It
  says what it read also when the log cannot take the outcome.
- The dialogs about a document that others changed say what became of your own change: made, not
  made, or not known. They no longer say that nothing was sent, saved, deleted or undone when no
  answer came. A save can be looked up in its editor also when its entry in the log cannot be read.
- A change without an answer whose documents others wrote over since can be looked up from **Undo
  last change** too, and undone where a document is as the change left it.
- Removing a connection says how many of its changes can no longer be undone and that the copy kept
  by an upgrade is deleted. The activity log keeps its entries unless you choose to delete them.
- The emulators of a connection are looked for again when you come back to one of its tabs.
- Data is written at 14 points, as its new setting says by default, and no longer at 12. Fewer
  columns fit in a window; **Settings → Appearance** has the smaller sizes.
- FireCraft writes its own counts with their digits in groups, such as 1,000.

### Removed

- Everything that ran on GitHub's machines: the workflows for pull requests, `main`, every night,
  packaging and releases, the actions they used, code scanning and Dependabot's configuration
  (ADR-0020). `cargo xtask ci`, on the machine that pushes and on the exact commit, is the one check
  of a change. `cargo xtask workflows` now fails when a workflow comes back, and its option
  `--print-digests` is gone, as are `cargo xtask ci --part` and `cargo xtask durations`. How releases
  are built is open, and none is made until that is decided.

### Fixed

- When you clear the site's data in the browser while the web app is open, the app says that your
  saved data was closed in this tab. The same can happen when another tab erases it. It then saves
  nothing more in that tab and asks you to reload it. Every change failed until then, without a word
  on what to do.
- When the browser has no space left for the site, the web app says so and what to do as it cannot
  open the saved data.
- The web app opened for the first time in two tabs at the same moment no longer fails in one of them
  because the other one made the key first.
- Replacing a connection by one of a file says which resources the file adds and takes away. A
  changed resource set was shown as "none to none". Each name stands with its kind, the read-only
  marks that a file takes away stand first, and every name can be listed before you confirm.
- Replacing a connection whose account has a letter outside ASCII by one with another account names
  the saved account, not "none".
- A connection whose account has a letter outside ASCII keeps its credential when its own export is
  imported again.
- "Pasted token, not checked" stands before the label of a pasted token, so that a long label no
  longer cuts it off.
- The title of an open dialog that names a connection follows the connection when it is renamed.
- Escape that is held down closes one thing. What it was held on for closed the next as well, and
  could drop what was typed in a cell or in a dialog.
- When a window is too low for the cell that is being edited, the focus is on the button that leads
  back to it, and the typing goes on in the cell as soon as there is room.
- The details beside the table say that a document is gone when it was deleted.
- Escape on the table closes the editor of a cell that is open over it, as Escape in the editor does.
- The details of a document without fields say that it holds none, and no longer that no field matches
  a filter in which nothing was typed. Assistive technology is told as well.
- A change of how a tab is shown, such as its view, the width of a panel or what is chosen in it, is
  saved within about a second, as other changes are. It was written only with the next thing that
  happened, and could be lost in a browser or after a crash.
- A tab that was just split keeps the keyboard focus on something with a name when the window becomes
  too narrow for two panes. Find says that nothing is searched yet before anything is typed.
- A Google account that needs you to sign in again, or to supply its client, says so at once
  wherever it is shown, also when an ordinary request finds it out, and is shown as well again as
  soon as a test or a listing of its projects succeeds. Listing the projects or testing while
  Google cannot be reached changes neither that nor the connections that still work.
- A change that Google answers with a redirect is no longer reported as not made. FireCraft does not
  follow a redirect that would turn the change into a mere reading, says that the outcome is not
  known, and reads what is there to find out, as it does when no answer comes.
- **Erase all data** whose keychain does not answer in time no longer lets you go on saving under a
  key that may still be removed, which made everything saved unreadable at the next start. The saved
  data stays closed until the keychain has answered, and FireCraft says what to do then.
- A first start whose keychain does not answer in time no longer says that nothing was changed, since
  the key may still be saved. It says what to do instead.
- On the command line, Ctrl+C during a change that was sent or during `data.erase_all` says at once
  that the command goes on, and the guide says which work cannot be stopped.
- In the web app, an unlock that fails or is cancelled midway leaves none of the saved service
  account keys ready to sign while the vault is locked.
- A submenu no longer lies over the item that opens it where the window is narrow.
- An open menu, the list of a choice and the suggestions under a text field go with their control
  when the window gets another size, and no longer stay where it was and lie over it.
- The shortcuts of the command palette and of **Go to path** no longer close and open them again
  while they are held down.
- A menu whose button a window of another size does not have, such as **Status** in a wider one, closes
  and leaves the focus in the workspace. It stayed open at its old place.
- In a low and narrow window the query and the filter of the loaded rows are no longer unfolded
  together, which left no room for the documents: unfolding one folds the other, and keeps what was
  written in it.
- In the smallest window the conditions of the filter of the loaded rows can be edited: they had no
  height there. The condition that has the focus is seen whole, in the query too where it fits.
- In a low and narrow window a query that is pasted, or opened from a file, the history or the saved
  queries, is shown in place of the filter of the loaded rows, and so is why it is refused.
- In a low and narrow window the query or the filter folds when a key leads to the documents, which
  had no room under it, so that nobody saw what the next key acts on.
- A card that is higher than the list it is in shows its title and a whole focus ring.
- In a very low window, closing Find and the keys that go from area to area lead to the cell that is
  edited or to the button that leads back to it, and not to a table that shows no row.
- Replacing a credential with a pasted key now says that the key is still in the clipboard, and
  offers to empty it, as adding one does.
- A Google sign-in that nobody answers is forgotten after ten minutes, its tokens with it, and not
  only when a late answer comes.
- The arrow keys move a focused splitter and no longer also move the focus to the next control.
- A service account key that Google refuses says what to do: set the clock, replace the key
  (which also covers a deleted service account, as Google's answer is the same), enable the key
  or account, or, when the clock cannot be told from the key, both. Before, a deleted service
  account offered no next step.
- In the browser, a request to an emulator on this machine names the loopback address space, as
  Chrome's Local Network Access asks.
- Settings, Data shows what is kept even when the store was open before the window was built;
  before, the section stayed empty.
- A program whose network could not be set up, such as one whose trust store cannot be read,
  logs why and lists its connections as unavailable because the network failed, rather than as
  a build that has no network.

- A parameter file or a settings file that is cut off just after a line break is refused with a
  column counted from 1, as every other position in a refusal is; it used to say column 0.
- On macOS the Google sign-in says when the browser could not be opened: the result of the
  system's `open` is read. Before, a failure there went unnoticed until the sign-in ran out of
  time.
- Clearing one kind of saved data is the store's own clearing: it works in the web app too, where
  a tab that lost the store to another deletes nothing, and a kind of data written by a newer
  version of FireCraft is left untouched. Before, the web app refused to clear, and the desktop
  app and the CLI cleared such data as well.
- In the web app, the sentence about the Firebase CLI names the Google Cloud CLI sign-in of the
  desktop app.
- An OAuth client file given where a key is expected is said to be a client file; it no longer
  says that Google sign-in is missing where it is not.
- The hint for a pasted token names the command that prints one
  (`gcloud auth application-default print-access-token`).
- In Safari, the web app no longer stays at "Opening" after a page of it was left while it was
  saving: a page that is left ends its unfinished saves, as closing the tab does, and lets the
  store go, and a page shown again with the back button loads again.
- In the web app, clearing the clipboard says that it was emptied only once the browser did it;
  when the browser refuses, it says so and asks to copy something else over it.
- While the settings cannot be read, or are those of a newer version, no old data is deleted: the
  defaults are shown, never acted on, and the report of the last clean-up says why. An export then
  leaves the settings out instead of writing the defaults as yours.
- A clean-up at the size limit deletes no more than it must: records past their age go first, and
  the limit is judged on what is left. Runs and entries are ordered as they were made, also after
  the clock was set back.
- While old data is cleaned up, whatever you ask for is answered between two steps of it.
- What a clean-up removed stays shown when a later one finds nothing to remove.
- Clearing a kind of saved data that is empty also deletes the copy kept before an update, as the
  confirmation says.
- An imported connection that replaces one of another project takes over nothing of what was read
  of the old project: its list of databases, their editions and the names offered for completion.
- The session's counts and the usage history keep requests to an emulator and to a real project
  apart when a connection changes from one to the other, and a collection group apart from the
  collection of the same name.
- A database added by hand that no longer exists is listed once.
- The documents of an answer that is refused count as read, as they are billed.
- A change of the web passphrase that is done is always reported as done. When the saved
  credentials cannot be listed afterwards, the answer says so in `warning`, beside the state.
- After another tab removes the web passphrase, a tab that was unlocked says that no passphrase is
  set, and can set one, without being loaded again; and an unlock while another tab changes the
  passphrase no longer reports the saved data as unreadable.
- So do the documents that had arrived when a listing or the reading of a document was cancelled,
  and those of an attempt that broke off and was repeated.
- While the settings cannot be read, are those of a newer version, or hold a threshold for large
  reads that does not fit, every read of more than one item asks first. Before, the default of
  1,000 applied, whatever you had chosen, and settings of a newer version stopped every read.
- An export leaves the settings out, and says so, also when a stored setting does not fit; with
  settings of a newer version it keeps the connections instead of failing.
- The usage history counts its days in the time zone you chose from the first minute of a run, no
  longer counts twice what was saved although the disk reported a failure, and always shows the
  counts that are being written.
- When a connection becomes another project's, or leads to another emulator or to the real project
  in place of one, what tabs, results and peeks had read of the old place is dropped and each tab
  says why. Before, a document shown from the old project could be deleted, duplicated or saved in
  the new one. The engine refuses a change that was prepared for another project, emulator or
  address than the connection leads to now, before anything is sent. What you typed and did not save
  stays in the tab to be copied or discarded, and cannot be saved to the new place.
- A result of several targets reads as many pages again as it had loaded, also after a refresh that
  broke off; it no longer grows by a page each time.
- The lists **All tabs** and **Recently closed** name a result of several connections with all of
  them and their most careful environment, and its bar shows that environment beside other panes.
- A document that you delete while a table is read again no longer comes back in it when somebody
  had changed the document shortly before.
- What became of a save whose answer was lost is read only where the save was sent. When the
  connection leads elsewhere by then, the edit or the new document stays open and says so.
- The activity log keeps the address of the emulator that a change was sent to. Undoing or looking
  up a change at another emulator with the same project ID is refused, also after a restart.
- Refreshing a result after one of its pages broke off reads as far as was loaded.
- After **Replace credential** the web app no longer says that the key is saved in this browser. The
  replacement says what becomes of the saved key, and the new one can be saved.
- Replacing a service account key, or removing its connection, no longer says that the saved key is
  deleted when another connection still uses it or has a copy of it. It says that the key stays on
  the device and for how many connections, before and after. On the desktop too.
- A question about a read-only mark, or about removing, replacing, saving or signing out, that is
  open when its connection becomes another project's closes or is asked anew, and nothing is changed
  there. Before, a mark on a database of the same name in the other project could be taken away.
- While a Google account is being signed out, no project of it can be added and it cannot be signed
  in again. A connection that the question did not name is no longer removed with the account: it
  stays, needs a sign-in, and is told of.
- A sign-out that fails after Google was asked to end the access says what Google answered. An account
  whose saved data was erased meanwhile is signed out, instead of ending with an error.
- A service account key whose file names no key ID is compared with the other saved keys, or said to
  stay perhaps where that is not possible, instead of being said to be deleted.
- Cancelling a command while the saved data is being opened no longer makes the next command fail with
  a message about another program, and can no longer replace the key that protects the data.
- **Erase all data** is carried through once it has begun, also when it is cancelled.
- The question about removing a connection says what becomes of its key, and is asked again when that
  is no longer so. The interface before the new one no longer says that a key is destroyed on this
  device while another connection keeps it.
- A message hidden behind a dialog no longer ends unseen: its time runs only while it is shown.
- **Undo the earlier change** undoes nothing when the activity log cannot be read just then, and
  says why.
- **Cancel** while a key is being saved in the browser stops it before anything is written, and
  cannot be chosen any more once the key is being written. A failure that arrives later names the
  connection and says that its key was not saved.
- A key that you chose to save while adding a project is asked for also when you leave the result
  with Escape.
- Lowering a period or a limit, and resetting settings, says everything that is deleted at once, with
  the copy of your data kept before an update.
- Signing out a Google account says how many changes can no longer be undone and that the copy kept
  before an upgrade is deleted.
- Short messages no longer cover the buttons of a dialog. Errors stay visible above them, and the
  others are shown when the dialog closes.
- A narrow window no longer offers an empty **Status** list.
- The count of a query that is shown is taken at the time its documents were read, as long as that
  is less than 55 minutes ago, so that it fits the rows beside it.
- A touch screen no longer opens its keyboard when a button of the query builder has the focus.
- **Undo the earlier change** asks anew when it was found out elsewhere meanwhile what became of the
  last change, instead of undoing the earlier one on what was said before.
- Clearing the usage history also clears what was counted and not written yet, which came back
  before.
- A change whose answer did not arrive is headed "Outcome not known", and no longer as whatever kept
  the answer away.
- A document whose answer is above the limit of 64 MiB is said to be too large to be shown here, and
  a page above it asks for a smaller page or fewer fields. Before, both asked for something else.
- JSON without line breaks that is pasted into the editor of a document no longer makes the window
  stand still: while a line is longer than 16 KiB, long lines go on in the next row.
- A wrapped text of emoji, Cyrillic, Hindi, Thai and other scripts that the font for code does not have
  shows all of each row. The end of a row could be outside of the editor.
- Clicking a joined emoji in a JSON text, or moving up or down to it, no longer puts the caret inside
  it.
- A text in which very many characters are joined to one letter no longer makes the editor wait for
  seconds with each key.
- Editing a large document after most of its values were removed no longer slows with the size of the
  document: how many values are added, changed and removed is counted once, not with every frame.
- Editing the fields of a document with very many values no longer slows every frame with their number:
  the rows are kept while nothing changes them, and only those in view are looked at.
- A large document no longer has its size worked out with every frame while it is shown. While its text
  is edited, a warning about the size says so when it is of the text before what was typed last.
- While a large JSON text is edited, the numbers of added, changed and removed values also say so when
  they are of the text before what was typed last.
- Turning the wheel far beyond the end of the fields, of a document's details or of a long list no
  longer leaves the area empty until something else is drawn.
- A text of several lines stays where it is scrolled to, wherever the caret stands, at every scale of
  the screen and when the window gets another size. It went back to the caret at once. Any key that
  moves the caret or changes the text brings the caret back into view. A caret that is in view stays
  in view when the window, the interface scale or the wrapping of long lines changes, also while the
  focus is elsewhere. A text that is scrolled away stays there when the focus comes back to it, as
  from the command palette.
- A document that is loaded from a file, or a query that is put in the place of one written as JSON,
  is shown from its beginning. A long line was not shown at all where the text before it was
  scrolled sideways.
- Undoing in a large Typed JSON text no longer leaves its marks at places of the text that was, and a
  text that cannot be edited as fields is marked at once.
- A key that is held down no longer answers a question. With the project ID typed, an Enter that was
  still held from another window deleted the documents at once. Neither does a held key choose an
  entry of a menu or a list, or close one tab after another.
- Enter or Space that was pressed before another window came to the front, or in that window, does
  nothing when FireCraft is in front again. A button took it for its own press, so that a question
  could be answered by it, a switch in Settings was turned off, and a project on Home was opened. A
  key that is held opens a row or a card once. In Find, Enter and Shift+Enter still go from match to
  match for as long as they are held.
- A button acts when Enter goes down on it before Space is let go, or the other way round, and when
  Tab or a letter that was still down is let go before Enter. It did nothing then.
- On Linux with X11 a held key still counts as pressed again and again, as the toolkit does not say
  which it is.
- Two quick presses of Enter or a double click on **Run** no longer start a query and stop it at once.
  A button that stops something takes no press in its first 600 milliseconds: the same goes for a
  connection test, the search for emulators and loading more. **Run** waits as long after **Stop** gave
  way to it, so that a double press on either does not read again, and so does **Test again**.
- A double click on **Load more** loads one page, also when the page comes between the two clicks. No
  button takes a second press in the first 600 milliseconds after it was busy, such as one that saves. The
  same goes for one that says why it waits, such as **Test connection** in the status bar and
  **Calculate** in the totals of a query, and for one that was gone while it ran, such as **Test again**
  where nothing answered. A button for another project or tab takes a press at once.
- A second press on **Refresh**, or on its shortcut, within 600 milliseconds does not read the tab once
  more.
- A double click on **Load more** in the navigator does not open the first document that it loaded.
- Two quick presses of Enter on **Create a document** no longer write an empty document, nor do they on
  **Duplicate the document…**: the second one answered the dialog that the first had opened. No dialog
  takes Enter in its first 600 milliseconds unless you typed or pressed something in it, or pasted
  or erased; and a run of quick presses answers none, however long it is.
- A double click on **Undo** no longer asks at once whether to make the change again. A button that comes
  where you just pressed something else takes no press of the same double press.
- A second quick press of Enter does nothing to what gets the focus because the first one closed or opened
  something. After **Cancel** in the question about a deletion, **Close Find**, or a menu entry that copies,
  it opened the document of the current row, which is a read.
- A double click or two quick presses of Enter on an account on Home list its projects once. The other rows
  that are pressed as a whole, such as those of the databases and of past runs, take one of two quick
  presses as well.
- **Refresh** by its shortcut works at once when the last one was refused. After one that broke off with
  documents it waits, as those were counted.
- A double click on **Remove**, **Move up** or **Move down** beside a value of an array, or on **Remove**
  beside a field, changes one value. The second click removed or moved the value that had come to that place.
- A double click that closes something which lies over a table no longer opens the document or the cell
  below it.
- A double click on the cross of a tab closes one tab, not the next one too. Steady clicks in one place
  close one tab after the other, with the middle button as well, and so do those on **Dismiss** and on
  the buttons that take away a part of a query. Clicks that began on another button, such as the one that
  saves, do not press the **Dismiss** that comes in its place.
- Quick presses on the shortcut of **Refresh** read a tab once, also when a document holds a value of a
  kind that FireCraft does not know, or the answer is too large.
- The scroll bar of the fields editor lies beside **Remove** and not over it; a click on the middle of
  the button did nothing. The same goes for the other lists with buttons at their edge.
- Quick clicks that go on for longer than 600 milliseconds after **Undo** is gone do not press **Redo**.
- Turning the wheel over something that does not scroll no longer draws the whole window each time.
- A table brings its current cell into view when Tab comes to it. Where the details had
  opened over that cell, or the table was scrolled, the focus was on a cell that was not seen.
- Escape in Find gives the focus to the documents when the field it was opened from is not shown any
  more. The focus was on nothing.
- A document that was found deleted no longer comes back into a list when an older answer about it
  arrives late, also when the list never showed it.
- A document that was written again after it had been deleted stays in the navigator when the old
  deletion becomes known late, and one that was found deleted while the list was being read for the
  first time no longer appears in it.
- A document that is being refreshed no longer says that it is missing when an older answer about it
  arrives meanwhile. The refresh goes on to its end.
- A document tab shows what a refresh finds also when the clock of the emulator was set back.
- A document that was written while the navigator lists its collection is in the list that comes, and
  one that was found gone does not come back with a list from before that.
- Delete no longer asks to remove one field of the tree while several are selected; it says that they
  are removed one at a time.
- Copying from the tree as Typed JSON gives JSON that can be read back: a document's fields instead of
  its ID, and each selected value under its name. A document of which only some fields were read is
  not copied as if it were whole, nor is a field of which only a part was read, and the menu says so.
  The same holds for the cells, blocks, rows and columns of a table and of a result of several targets.
  A copy of items of different documents says what was copied.
  In a list of the panels the shortcut copies the same as the menu of the line, which now names it.
  There and in the tree **Copy the value as Typed JSON** gives the value under its name and in what
  holds it, such as `[{"address": {"city": "Lisbon"}}]`. It gave the value alone.
- Escape while rows or nodes are dragged over selects again what was selected before, also when
  others were loaded in between, or a document was deleted or came back.
- A comparison tells a screen reader which difference a step leads to and when nothing differs, and
  says when one of the two versions does not exist. A node of the tree tells its place among those
  beside it.
- A name that a field cannot have, and a name that two fields share, is marked at its own field, with the
  reason, in the form of a document and in its details. Only **Save** said it for a name against the rules.
- A screen reader reads why a value is shown approximately in sentences. It read a sign for a hidden
  character between them.
- **Settings → Data** no longer offers to clear the activity log while its undo snapshots are stored
  in a form that this version does not read, nor the other way round. The two change together, so
  clearing one asked first and then failed. The button now says why it is disabled, and the page says
  what removes both.
- One kind of saved data that this version does not read as it is stored, such as the undo snapshots,
  no longer keeps **Clear settings** and the settings of saved data from working. **Keep what a change
  replaces, for Undo** can be turned off again. A clean-up leaves such a kind untouched, cleans the
  others, and FireCraft says which kinds it leaves out. While that is the undo snapshots alone, the
  activity log is still cleaned of the entries that never had any, by its period and its own size; the
  size limit of everything saved then deletes no entry.
- Clearing a kind of saved data that this version does not read is refused before anything is asked,
  with the reason and what removes it. It asked first, then said that the platform could not do it.
- With **Keep what a change replaces, for Undo** off, documents can be changed also while this version
  does not read the undo snapshots as they are stored: such a change needs the activity log alone.
  While it does not read the log, a change is refused before anything is read, and the question about
  that setting says so instead of saying that every change is still logged. With the setting on, a
  change that cannot be made because of the undo snapshots says that turning it off lets it be made.
- A connection is not asked about, and Google is not asked to end a sign-in, while a kind of saved data
  that can hold something of the connection is not read as it is stored. The removal asked first and
  then failed. It now says which kind it is. An account that no connection uses can still be signed
  out.
- An import does not offer to replace a connection by one to another project, or by an emulator in
  place of the real project or the other way round, while the known names, which have to go then, are
  not read as they are stored, and says why. It failed after it was confirmed.
- An import that turns off what undo needs no longer says that **Settings → Data** clears the undo
  snapshots where this version cannot clear them.
- **Settings → Data** no longer says that clearing removes unreadable items where that kind cannot be
  cleared.
- **Settings → Data** says when there is saved data of a kind that this version does not know, and what
  removes it.
- In the web app, **Settings → Data** reads whether the browser keeps the saved data each time you
  open Settings. It did so once per page, so a change you made in the browser was not shown. It
  also says so when it cannot be read, and an older answer no longer takes the place of a newer one.
  The answer is shown as soon as it arrives, and while the browser still waits for your own answer
  to whether FireCraft may keep its data, the section says what holds until then.
- The guide page *Your data* lists every kind of data that FireCraft keeps, with what each holds, how
  long, and how to keep less. It named three kinds and said that no data of a project is kept, while
  undo snapshots, the activity log, the query history and saved filters can hold it.
- The guide page *Command line* lists what every command expects for `--confirm`, the kinds of data that
  `data.clear` takes, and the commands that change a project. The help of `--confirm` names the
  resources of a connection and automatic counts too. The README no longer says that the web app can
  save credentials under a passphrase, which this version does not offer.

### Security

- A Google account that you sign out stays signed out. A sign-in that was ending at the same moment,
  or the question whether to replace the account's access that was still open, could save it again.
  Nothing is saved now, the question ends with the account, and FireCraft says why.
- A new Google account is not kept when its OAuth client was removed or replaced while FireCraft asked
  whether to keep it, and an account is renewed only with the client it was signed in with. FireCraft
  says that the client must be supplied again.
- The sign-in with a Google account stops listening for the browser's answer after five minutes in any
  case. A program on the same computer that kept connecting could hold it open longer, and an answer
  that arrived after the five minutes could still be taken.
- What is saved is erased from memory once it is encrypted also when it is written again under a new
  key, as an update of the saved data does. Before, a copy of the credentials saved on this device
  stayed in memory that FireCraft had let go of.
- The web app opened over plain HTTP, other than at `localhost` or a loopback address such as
  `127.0.0.1`, no longer asks the host for `canonical-origin.txt`. It keeps nothing there and says
  so, now also where the browser was told to trust the address and at names such as `app.localhost`,
  and it does not send you to the site's main address any more. What an earlier version saved at
  such an address stays in your browser and is not opened any more. Open the app at
  `http://localhost` with the same port, or over `https://`, and add your connections again there.
  Remove the old data in the browser's settings for that site.
- The desktop app and the CLI no longer follow a link at FireCraft's own folder, the one that holds
  the saved data, as they already did not at the folder in it. If you moved that folder and left a
  link in its place, your saved data is not opened until the folder itself is there again; nothing
  in it is changed, and the app and the guide say what to do. Links further up, as where a whole
  profile was moved, are followed as before.
- The desktop app writes no log file through such a link either. The log is then kept in memory
  only, and begins with a line that says so.
- The name of a connection from a settings file is kept with a mark for every line break and hidden
  character and cut at 200 characters, and so are its group and its label. Before, a name could put
  a line of its own into a question of FireCraft, or be so long that the end of the question was cut
  off. Connections that you imported earlier are shown in the same way, and the name to type for a
  confirmation is the one that is shown. A name that you type with such a character, or that is
  longer, is refused with the reason.
- Several spaces in a row, and spaces of an unusual width, count as one space in such a name, and a
  character that draws nothing is marked, also between two spaces, so that blanks cannot push the end
  of a name onto a line of its own. A name that you type with them is refused.
- A name of a bucket that hides a character or has a run of marks on one letter is refused with the
  reason when you add the bucket or mark it read-only. It was taken, and its read-only mark was
  gone at the next start. So is a name with a blank or a mark that draws nothing, typed or in a
  settings file, for it would look like another. A mark that an earlier version saved with such a
  name stays in force. An export cannot hold it and says how many it left out, a copy made at an
  import takes it over, and a bucket whose name is what it is shown as gets a mark of its own.
  A resource that you added by hand with such a name is no longer listed, and a settings file with
  one is refused.
- A default database that you type is refused with the reason when no database can have its ID. It
  was saved, and then opened nowhere. In one from a settings file a character that draws nothing is
  marked and spaces around it are left out, so that it does not look like another database.
- A letter in such a name keeps at most eight accents or other marks on it. A run of a hundred of
  them made a text that was not wrapped and left its place. A name that you type with more is
  refused.
- A name that begins with a Hebrew or an Arabic letter no longer takes a sentence of FireCraft
  around it out of sight: every line of a text is drawn from the left.
- Long addresses of emulators no longer push the end of the warning that their traffic is not
  encrypted out of what is shown.
- A settings file that names an account that cannot be an e-mail address is refused, so that no
  sentence can stand where FireCraft shows the account that a connection claims.
- `connections.confirm_gcloud_location` without a location runs only the program that was confirmed,
  also when another one appears earlier on the `PATH` in that moment.
- A request made with a connection's credential carries that connection's project, project
  number and resources, and the adapter that sends it refuses a Firestore path of another project,
  a Realtime Database instance or a Cloud Storage bucket that is not one of the connection's;
  each redirect is judged again.
- Such a request is also refused when a part of its address holds an encoded slash, backslash or
  dot segment where a project, instance or bucket is named, which could hide another one.
- The confirmation of a change to how long, or how much, saved data is kept names everything that
  is deleted at once, by kind, undo snapshots included; the review of an import and the clearing
  of the settings say it too.
- `firecraft-cli run` refuses a private key, a token or a client secret given in `--params` on
  the command line, where other programs can read it; give it with `--params-file` or on
  standard input. Each such parameter is marked in its command's schema.
- The location of the Google Cloud CLI is confirmed with its path exactly as FireCraft shows it,
  whole even when a list cuts it; a path with a hidden or direction-changing character is refused
  before it is looked at, so nothing that only looks like it can confirm it.
- Signing out a Google account named by its address is confirmed with the address as every
  listing shows it, cleaned of control and bidirectional characters, and with nothing else: the
  address as Google sent it, or one that only looks like it, confirms nothing.
- Only the store's own write of a rotated refresh token can release the access token that waits
  for it: a check of the sources refuses any other implementation of that proof outside the
  test kit.
- The confirmed location of `gcloud` is kept on this device only, sealed with the credentials:
  it is never in an exported or synced file, never set by an import, cleared with the
  credentials, and a program changed since it was confirmed is not started until you confirm it
  again. The token `gcloud` prints is kept in memory only, and nothing the program writes is
  shown, logged or stored.
- Redirects never carry a request body or an unlisted header to another origin, and never cross
  between a Google host and the local machine.
- Independent security reviews of the network code and of the workflows, with their findings
  fixed; what the pipeline cannot enforce by itself is stated in the threat model.
- The layering check follows the desktop networking libraries through other crates and refuses
  the networking features of the `windows` crate, and the lint configuration bans Unix domain
  sockets and named pipes outside the adapters. What neither check sees is stated in the
  architecture specification.
- Every dependency was read for a web-page renderer and a JavaScript engine, and none embeds or
  binds one; the facts of each now say so, `cargo xtask rules` refuses a new dependency whose facts
  do not, and the pull request template asks it of each new dependency. `cargo xtask rust-only`
  also refuses JavaScript bound into or evaluated from Rust code outside the test kit
  (`inline_js`, `module` and `raw_module` in `#[wasm_bindgen]`, `link_to!`, `js_sys::eval` and the
  `Function` constructors that take JavaScript text).
- The lint configuration bans starting a program (`std::process::Command::new` and the
  constructors of `process-wrap`) everywhere but the two adapters that start `gcloud` and the
  system's opener. The test kit, `xtask`, the engine's build script and the tests that start a
  program each carry an allowance that says why.
- The packaged desktop app's self-test also fails when the test kit's endpoint redirection and
  egress record are compiled into the desktop adapter or the ports without the app's own test
  feature, and names which. `cargo xtask rules` refuses a lock file with another version of the
  derive macros whose generated code was reviewed for the log facility, named in the workspace
  manifest, and a serde or schemars attribute key in the product that was not reviewed.
- `firecraft-cli --version` says in a line of its own when the test kit's endpoint redirection is
  compiled in, and packaging refuses a CLI whose answer holds more than the four lines of a
  release build.
- The reader of release archives bounds its memory by the sizes the entries declare.
- Log messages, fact names and error codes can be built only from text written in the source
  code, so a value met at run time cannot reach a log through them; the check that enforces it
  also reads raw identifiers, macro-filled traits and attributes, and included files. A crash
  writes a note with the version, the platform and a source location, and never the error's
  message.
- The CLI writes no log file, limits the size of its parameters, refuses a key given twice and
  escapes control characters, format characters and line separators in text it prints back. It
  reads a map key as an integer only when it is written as JSON writes one: `"01"`, `"-0"` and
  `"+1"` are refused, so that two spellings cannot name one key.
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
- The reader of the packaged archives accepts only what its own writer produces.
- The temporary directories of tests are private to their owner on macOS and Linux.
- `cargo xtask package` can record the SHA-256 of what it built and compare a set of files with
  such records by exact name. The macOS disk image must hold exactly the files that were signed.
- `package verify web` compares the header samples byte for byte with the ones made for the
  origin they name, and refuses samples whose origins differ or cannot be read. The archive
  reader checks every local header against the central directory, requires the entries to fill
  the archive exactly and in order, and refuses comments, extra fields, encryption and data
  descriptors.
- The web build's page is held to an allow-list of elements, attributes and `meta` values, and
  a second character set is refused. The build-path search also finds single components that
  are percent-encoded and the verbatim form of a network share's path.
- The web smoke tests send the archive's own headers from the same code that writes the
  samples, check that those headers alone keep another origin from framing the app, check the
  import map's integrity without the preload, and fail instead of skipping in a browser
  without Trusted Types.
- The source rules refuse an implementation of the log-text trait or of serde's traits that a
  macro assembles from pieces, look-alike configurations of property tests, and failure files
  that tests leave behind. Property tests follow every redirect hop exactly as the
  specification states it and draw the size-limit, DNS-label and commit-length boundaries on
  purpose.
- A request names whether it goes to a real project, an emulator or the application's own
  services, and a host of another kind is refused before it is looked up. A token or key in a
  URL's query is refused, in a request and in a redirect, and a token answer or probe answer
  whose announced size is over its limit is refused before it is read.
- Each network exchange is logged with its method, the host, the path with its project and
  other identifiers replaced, the status, the duration and the sizes, and nothing else. Proxy
  settings in the environment are shown by a test to have no effect.
- An independent security review of the vault, the store and the `gcloud` runner, with its
  findings fixed. `gcloud` is started by the real path that was examined, on every system, so
  that a link changed after the check starts nothing else; on Windows a program whose real path
  is not on a drive letter is refused. A key that a save replaces is deleted with the write that
  replaces it. A renewed credential is written only when the stored one is still the one that
  was read, and a renewal for a connection that was removed meanwhile is dropped. What a
  started program printed, and a sealed signing key, are erased in full when they are let go.
  A copy left by an earlier migration is not taken for the copy of this one, and FireCraft logs
  each time it narrows the access rights of a file it found.
- The safety gate learns each connection's read-only setting from the saved connection and
  forgets a removed connection at once, so that a write to it is refused as unknown; a removed
  connection's tokens are discarded with it. A key or token given to a command is erased once
  used and never appears in an error, the log or a command's output.
- A Google sign-in saves nothing until the user keeps the account, and no request can use its
  access token before then; declining deletes the refresh token without revoking it and names
  the Google Account page. A refresh token that Google rotates is stored before the new access
  token is used, and a request whose scope was not granted is not sent. Only signing out
  revokes: Google is asked first, with ten seconds to answer, and the account and its
  connections are deleted whatever the answer. A client used by a signed-in account is not
  replaced or removed, and a client is never part of a settings export.
- Erase all data now also removes the store's database file, the copy kept while saved data is
  updated and every log file with the notes of earlier crashes, after the keys and the records;
  the file that keeps a second instance out stays. The confirmation says so.
- A setting this version does not know is left out of an import and counted, never stored; one a
  newer version stored is still kept.
- A connection is always tested before it is saved: the adding commands no longer take a
  parameter that skipped the test. Called without an environment tag they check the credential,
  send nothing and save nothing.
- A file's name, as the system or the browser gives it, is shown and spoken with its control
  characters made visible and cut to a fixed length.
- A character that must not be shown as it is now appears as a white square, which the app's own
  fonts draw; they have no glyph for the replacement character used before.
- Removing a pasted token removes every connection it was copied to, and they are grouped as one
  credential; the confirmation counts them all.
- A service account key is kept, and the result says why, while some saved connections cannot be
  read and one of them may use it.
- Only a test the user runs, from the interface or the CLI, ends the pause after a failed
  renewal; a script or an automation client waits as before.
- The web app keeps its data only at the site's canonical address: a deployment names it in
  `canonical-origin.txt`, and the app opened at another address of the same site goes there and
  keeps nothing where it was. A deployment without that file keeps its data where it is served.
  The page carries the release's version.
- Importing a settings file shows, for each connection it would add, every emulator address that
  connection names, service by service, and warns of one on another computer reached without
  encryption, before **Add** is chosen.
- Looking for sign-in suggestions does not look up a path on the network: a value of
  `GOOGLE_APPLICATION_CREDENTIALS`, or a folder of the Application Default Credentials, given as
  `\\server\share\…` or one of its device or verbatim forms counts as no file, so no server is
  contacted. A drive letter mapped to a share cannot be told apart and is still looked at.
- The web app uses a key it finds in its browser storage only when script cannot read it: a key
  stored as extractable is refused as a damaged one, never used and never replaced.
- A change that weakens a protection is confirmed before it is saved: a retention period changed,
  a limit lowered or the capture of undo snapshots turned off, with the setting's key; a
  connection's environment tag or read-only state changed, with the connection's name. The CLI
  takes `--confirm` more than once, for a reset that changes several.
- Removing a connection also deletes its query history, known names, usage history, open tabs,
  undo snapshots and the filter values of views saved on it, and its activity entries when asked
  (`deleteActivity`). The confirmation says how many changes can then no longer be undone.
- Deleting saved data that cannot be read, or an OAuth client, also deletes the copy kept while
  saved data is updated.
- The interface asks before a change that weakens a protection: saving another environment tag or
  read-only state of a connection, and resetting settings, name each such change with its old and
  new value first. Cancel keeps what was edited and saves nothing.
- The desktop app saves the names and usage counts still waiting when its window closes, and the
  usage history of the desktop and web apps counts its days in the system's time zone.
- A confirmation holds only for what is saved when the change is written. A change confirmed, or
  found to need no confirmation, before something else changed the same connection or setting is
  refused and asked again, for `connections.update`, `settings.set`, `settings.reset`, imports and
  the removal of the passphrase; nothing is saved then.
- Replacing a saved credential asks again when anything its question showed is no longer so when it
  is confirmed, the account and the kind of credential included. `connections.check_credential`
  also answers the kind of credential saved now (`old_method`).
- A question the interface asks closes, or is asked anew with the values as they are, when what it
  is about changes meanwhile; a press on a question that did not show a change yet confirms
  nothing. It names the data that lowering a limit deletes at once, and says that lowering the
  size limit of the saved data costs undo snapshots first.
- Removing the web passphrase counts every saved credential it deletes, those that cannot be read
  or that no readable connection names included, and `vault.status` names the connections it can
  read (`saved_credentials`, `unnamed_credentials`).
- Below the root of its address the web app no longer reads the saved service account keys when it
  is unlocked, nor cleans them up; and erasing all data drops them from the page's memory at once.
- Importing settings and clearing the saved settings say how much saved data the new periods and
  limits delete at once, by kind, before you confirm; when that grew meanwhile, nothing is deleted
  and the question is asked again.
- A reset of settings says once how it ended, and names the settings that were not reset when only
  a part of it could be saved. While nothing can be saved, a reset says that it holds for the
  session, and settings that are read from the saved data cannot be changed.
- A locked tab whose passphrase another tab set or removed says so and can try again.
- The privacy statement says what browsing Firestore sends and brings back, that no document is
  ever saved, and every kind of data that is. Tests hold it to the requests the app can send.
