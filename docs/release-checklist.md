# Release checklist

**Milestone:** M1. This checklist holds every requirement due by M1 that is checked by hand from a
written script: those whose Verify cell names `M` ([REL-042](specs/013-delivery.md)). `cargo xtask
specs` fails when such a requirement has no entry here, and when an entry names a requirement that
is not checked by hand. When a later milestone's requirements are refined, raise the milestone
above and add their entries.

## How to use it

**No release is made at present.** How releases are built is open since GitHub Actions was switched
off ([ADR-0020](decisions/0020-no-github-actions.md), SEC-084); the steps below hold once the owner
has decided it.

Run it after the release process has made the draft release, and before the draft is published
(step 4 of the release process in [Delivery](specs/013-delivery.md#7-the-release-process)). Use the
files of the draft release, never a build of your own.

1. Download from the draft every file you need, and `SHA256SUMS`. Check each download against
   `SHA256SUMS` as the release notes say (Windows: `Get-FileHash <file> -Algorithm SHA256`; macOS:
   `shasum -a 256 <file>`). Do not go on with a file whose checksum differs.
2. Use a computer or virtual machine where you can lose the FireCraft data: a separate user
   account is best. Several entries remove saved data or keychain items. Never use a computer
   whose FireCraft holds connections you need.
3. Do each entry on every system its **Systems** line names. Where an entry needs data, use only
   test data: the emulators, the project `demo-project`, made-up names. Never a real key or a real
   person's details, except where an entry says the owner's own account.
4. For each entry, write down what its **Record** line asks, with the date, the version of
   FireCraft, the system and its version, and who did it.
5. Keep the result as the release's evidence: one file per requirement at
   `docs/evidence/<requirement ID>/<date>.md`, or `<date>-<n>.md` (n from 2) when that day already
   has one, in the form of the records already there (what was examined, the method, the result,
   by whom; QA-038). Never change a record once it is committed: a new check is a new file. An entry that fails keeps the release from
   being published until it is fixed or the failure is accepted in writing.
6. Keep the completed checklist itself with the release (REL-040): a copy of this file with what
   each entry found written under it, attached to the release as
   `release-checklist-<version>.md` before the draft is published. The entries that name no
   requirement of their own are kept there and nowhere else.

The words in **bold** are what FireCraft or the system shows. "The emulators" means the Firebase
Local Emulator Suite, started on the same computer with `firebase emulators:start` in a folder of
your own (the [Firebase documentation](https://firebase.google.com/docs/emulator-suite) says how to
install it).

## The desktop apps

### PRD-062 · The macOS app starts on macOS 11 and 12

**Systems:** macOS 11 (Big Sur) and macOS 12 (Monterey), each on a Mac or a virtual machine; on
Apple silicon and on Intel if you have both.

1. Download `FireCraft-<version>-macos-universal.dmg` and check it against `SHA256SUMS`.
2. Open the disk image and drag **FireCraft** to **Applications**.
3. Open FireCraft from **Applications**. The system refuses it the first time because it is not
   notarized: allow it the way the system offers (on these versions, Control-click the app, choose
   **Open**, then **Open** again). Write down what the system showed.
4. FireCraft's window opens on **Home**. Open **Settings**, then **About**: the version is the
   release's.
5. Open **Terminal** and run
   `/Applications/FireCraft.app/Contents/MacOS/firecraft-cli --version`. It prints
   `firecraft-cli <version>`.
6. Quit FireCraft with **Cmd+Q**.

**Record:** the macOS version, the processor (Apple silicon or Intel), what the system showed at
step 3, and whether steps 4 and 5 worked. If the app does not start, the error shown and the end
of `~/Library/Logs/FireCraft/firecraft.log`. The download page must keep saying that these versions
are untested.

### SEC-002 · One keychain item holds the device key, under FireCraft's name

**Systems:** Windows 11 and macOS 15, each in a user account where FireCraft has never run.

1. Install FireCraft from the draft (Windows: the setup program; macOS: the disk image, as in
   PRD-062) and start it.
2. Add a connection to the emulators (**Add connection**, **Emulator**), so that FireCraft saves
   something. Quit FireCraft.
3. Windows: open **Credential Manager** (search for it in the Start menu), then **Windows
   Credentials**. Under **Generic Credentials**, find the entries whose name contains
   `io.github.georgemilroy.firecraft`. macOS: open **Keychain Access**, choose the **login**
   keychain, and search for `io.github.georgemilroy.firecraft`.
4. There is exactly one such item. On macOS its account is `device-key/v1`. There is no item whose
   name contains `.test.` (those belong to test builds only) and none named for `self-test/v1`.
5. On macOS, check that the item is in the **login** keychain and not under **iCloud**.

**Record:** the names of the items found (exactly as shown), how many there were, and on macOS
the keychain that holds the item.

### LOC-062 · No new device key while a store exists

**Systems:** Windows 11 and macOS 15, in a user account where you can lose the FireCraft data.

On Windows:

1. Start FireCraft, add a connection to the emulators named `key-check`, and quit.
2. In **Credential Manager**, remove the FireCraft item found in SEC-002. The store is still on
   the disk, in `%LOCALAPPDATA%\FireCraft\store\`.
3. Start FireCraft. It says that the saved data cannot be read, names the cause (the item is not
   found), offers to try again, and changes nothing. **Erase all data** is offered only as a
   separate action.
4. Quit FireCraft without erasing. In **Credential Manager**, no new FireCraft item was written.
5. Start FireCraft again and choose **Erase all data**, confirming as it asks. FireCraft returns to
   its first start, and a new item appears in **Credential Manager**.

On macOS (the experiment of KC-093, with an earlier release):

1. Install the previous release, start it, add a connection to the emulators named `key-check`,
   and quit.
2. Drag the new release over it in **Applications**, and start it. If macOS asks whether
   FireCraft may use its keychain item, choose **Deny**.
3. FireCraft says that the saved data cannot be read, names the cause, offers to try again and
   changes nothing. Quit it.
4. In **Keychain Access**, there is still exactly one FireCraft item, the same as before.
5. Start FireCraft again. When macOS asks, choose **Always Allow**. The connection `key-check` is
   listed. Quit and start once more: write down whether macOS asks again.

**Record:** on each system, what FireCraft said at step 3 (the words, or a screenshot), whether a
second item was ever written, and on macOS each prompt that appeared and whether **Always Allow**
was remembered.

### SEC-122 · The CLI gives up on a keychain that does not answer

**Systems:** macOS 15. Windows' keychain does not ask the user, so this entry does not apply
there.

1. Install the new release and start FireCraft once, so that the keychain item exists. Add a
   connection to the emulators and quit.
2. Open **Terminal** and run
   `/Applications/FireCraft.app/Contents/MacOS/firecraft-cli run connections.list`.
3. If macOS asks whether `firecraft-cli` may use the item, do not answer for 35 seconds. The CLI
   ends by itself after about 30 seconds with the error `keychain_unavailable`, saying that the
   keychain did not answer in time. Then answer **Deny** to the prompt if it is still open. Run
   `echo $?`: it prints `1`.
4. Run the command of step 2 again and choose **Deny** at once. The CLI ends at once with
   `keychain_unavailable`, naming the cause. `echo $?` prints `1`.
5. Run it again and choose **Allow**. The connection is listed.
6. If macOS never asked, write that down: steps 3 and 4 then cannot be done on this build.

**Record:** whether macOS asked, how long the CLI waited at step 3, the error text and exit code
at steps 3 and 4, and whether step 5 listed the connection.

### REL-011 · The portable archive runs without installing

**Systems:** Windows 11, in a user account where FireCraft is not installed.

1. Download `FireCraft-<version>-windows-x64.zip`, check it against `SHA256SUMS`, and unpack it
   into a new folder, for example on the desktop.
2. Write down what the folders `%LOCALAPPDATA%\FireCraft` and `%LOCALAPPDATA%\Programs\FireCraft`
   hold (nothing, if FireCraft never ran here), and list the unpacked folder's files.
3. Start `FireCraft.exe` from the unpacked folder. If Windows shows **Windows protected your PC**,
   choose **More info** and **Run anyway**, as the release notes say.
4. Add a connection to the emulators, change the theme in **Settings**, export the settings to a
   file in your **Documents** folder, and quit.
5. In a terminal, in the unpacked folder, run `.\firecraft-cli.exe --version`: it prints
   `firecraft-cli <version>`.
6. Compare: the unpacked folder holds exactly the files it held at step 2; FireCraft's data is in
   `%LOCALAPPDATA%\FireCraft\` (`store` and `logs`); the exported file is where you chose; nothing
   was added under `%LOCALAPPDATA%\Programs`, in the Start menu or in **Settings**, **Apps**. If you
   want to see every file written, run Microsoft's Process Monitor during step 4 with a filter on
   the process `FireCraft.exe` and the operation `WriteFile`; what Windows itself writes about a
   program it started (for example under `C:\Windows\Prefetch`) is not FireCraft's.

**Record:** whether the app started, every place FireCraft wrote outside `%LOCALAPPDATA%\FireCraft`,
the system's temporary folder and the exported file, and the output of step 5.

### REL-012 · An update keeps the store and the keychain item, without administrator rights

**Systems:** Windows 11 and macOS 15, each with the previous release installed for a normal user
who is not an administrator.

1. Start the previous release, add a connection to the emulators named `release-check`, and quit.
2. Install the new release over it the way a user would. Windows: run the new
   `FireCraft-<version>-windows-x64-setup.exe`; no administrator prompt (UAC) appears, and it
   installs into `%LOCALAPPDATA%\Programs\FireCraft`. macOS: drag the new app over the old one in
   **Applications** and choose **Replace**.
3. Start FireCraft. The connection `release-check` is listed and opens without a message that the
   saved data cannot be read. On macOS, if the system asks whether FireCraft may use its keychain
   item, write down the prompt and choose **Always Allow**.
4. Check that the keychain item still exists, once (as in SEC-002).
5. Remove `release-check`.

**Record:** the versions before and after, the system, whether any prompt appeared (administrator,
keychain), and whether `release-check` was listed after the update.

### REL-056 · The Windows installer's shortcuts and last page

**Systems:** Windows 11, for a user where FireCraft is not installed.

1. Run `FireCraft-<version>-windows-x64-setup.exe`.
2. The installer offers a desktop shortcut (a choice you can tick or leave). Tick it.
3. On its last page it offers to start FireCraft. Leave that ticked and finish: FireCraft starts.
4. Quit FireCraft. The Start menu has a **FireCraft** entry that starts it. The desktop has a
   **FireCraft** shortcut that starts it.
5. Uninstall FireCraft from **Settings**, **Apps**. The Start menu entry and the desktop shortcut
   are gone.

**Record:** each offer as worded on the installer's pages, and whether steps 3 to 5 worked.

### UX-007 · The window behaves as on the platform

**Systems:** Windows 11 and macOS 15.

On Windows:

1. Start FireCraft. The window has the system's title bar with minimize, maximize and close.
2. **Win+Up** maximizes it, **Win+Down** restores it, **Alt+F4** closes it.

On macOS:

1. Start FireCraft. The menu bar shows a **FireCraft** menu with **About**, **Hide** (**Cmd+H**),
   **Hide Others**, **Show All** and **Quit** (**Cmd+Q**). Try each.
2. **Cmd+M** minimizes the window to the Dock. Click it in the Dock: the window comes back and
   answers clicks and keys at once.
3. **Cmd+W** closes the window.

The record of 2026-12-20 was made with the program before this one, whose window another toolkit
drew. UX-007 needs a new record, made with the new program, before that ships.

**Record:** each step that did not behave as written, with what happened instead.

### UX-368 · The window comes back where it was

**Systems:** Windows 11 and macOS 15.

1. Start FireCraft, move the window and change its size, and quit. Start it again: it opens at the
   same place and size.
2. Maximize it and quit. Start it again: it opens maximized, and restored it has the size it had.
3. On Windows, maximize it, minimize it, and close it from its button in the taskbar. Start it
   again: it opens maximized.

**Record:** each step that did not behave as written, with what happened instead, and the scale of
the screen.

### SEC-033 · Paste from another program, and copy out of FireCraft

**Systems:** Windows 11 and macOS 15, with the desktop app of the draft.

1. In Notepad (Windows) or TextEdit (macOS), open the key file of a service account made for this
   check in a project that holds nothing, select all of it and copy it. The offer of step 3 is
   made for a pasted key or client secret that FireCraft accepted, not for a pasted token, so a
   made-up text will not do.
2. In FireCraft, open **Add connection**, choose the service account key, choose to paste it,
   click into the field and paste with **Ctrl+V** (Windows) or **Cmd+V** (macOS). FireCraft
   accepts the key and shows its project and account.
3. When FireCraft offers to clear the clipboard, accept. Paste in Notepad or TextEdit: nothing is
   pasted. FireCraft says that a clipboard history may still hold what was copied.
4. Cancel the connection, and delete the key in the Google Cloud console. Select some text that FireCraft shows and is not secret (for example a
   connection's name in its settings) and copy it with **Ctrl+C** or **Cmd+C**. Paste it in
   Notepad or TextEdit: it is the same text.
5. Try to copy from a masked field (one that shows dots): nothing is copied.

**Record:** what happened at each step, and the words FireCraft showed about the clipboard
history at step 3. No automatic test can do this check: a test may not read or write the
clipboard of the computer it runs on.

### PRD-017 · The desktop app starts and keeps working on local data without a network

**Systems:** Windows 11 and macOS 15, with the desktop app of the draft.

1. Turn the network off: Wi-Fi off and the cable out, or the virtual machine's network adapter
   disconnected. Check in a browser that no page loads.
2. Start FireCraft. Its window opens as usual, on **Home** or on the first-run screen, and shows
   no error about the network.
3. Open **Settings** and change the theme. Quit FireCraft and start it again: the theme you chose
   is still set.
4. Open **Add connection**, choose the pasted token, and give the token `ya29.not-a-real-token`
   and the project `demo-project`, tagged **Development**. FireCraft saves the connection, and its
   test says for each service that the network could not be reached. It does not say that the
   token is wrong: it could not ask.
5. Remove the connection `demo-project`. Turn the network on again.

**Record:** what the window showed at step 2, whether the theme was kept at step 3, and the words
of the test's result at step 4.

## The web app

### REL-031 · The site serves the newest release only, and shows its version

**Systems:** the deployed site, after the deploy of step 5 of the release process, in Chrome,
Edge, Firefox and Safari.

1. Open the site's address (the canonical origin, for example `https://<site>.web.app`).
2. FireCraft starts. Open **Settings**, then **About**: the version is the release's.
3. From the previous release's web archive, take the name of its script (the file
   `app-<hash>.js` in its `site` folder). Open `https://<site>.web.app/<that name>`: the site
   answers that it has no such file (404). The previous release is not served.
4. On the release page of the previous version, its web archive can still be downloaded.

**Record:** the version shown in each browser, and the answer at step 3.

### SEC-073 · About shows where the page came from

**Systems:** the deployed site, in Chrome, Edge, Firefox and Safari; and one copy you host
yourself from the web archive, following the [self-hosting guide](guide/self-hosting.md).

1. Open the site, then **Settings**, **About**.
2. Under **Where this page came from**, **Served from** is exactly the origin in the browser's
   address bar (for example `https://<site>.web.app`), and **Build hash** is the commit the
   release's tag points at (the start of it matches).
3. The text below says that an altered copy could show other values here, and how to check what
   you run.
4. Do the same on the copy you host: **Served from** is that copy's own origin.

**Record:** the values shown in each browser and on the self-hosted copy, and the commit of the
tag.

### REL-033 · The web archive runs from another static host

**Systems:** one static host other than Firebase Hosting (for example a web server of your own, or
another hosting service), over HTTPS, in Chrome and one other browser.

1. Follow the [self-hosting guide](guide/self-hosting.md) from the start, as a new user would:
   check the archive, put its files on the host, send the headers, and open the site.
2. FireCraft starts. In the browser's developer tools, on the **Network** tab, the page's answer
   carries `Content-Security-Policy` and the other headers the guide lists, and the `.wasm` file
   is sent as `application/wasm`. The **Console** shows no security policy error.
3. Add a connection to the emulators and reload the page: the connection is still listed.
4. Write down every step of the guide that was unclear, wrong or missing for this host.

**Record:** the host, the browsers, whether the app started, and the guide's problems found at
step 4 (each becomes an issue).

## The release as a whole

### SEC-084 · The draft release holds checked files with their checksums and attestations

**Systems:** the draft release on GitHub, from any computer.

1. Download every file of the draft and `SHA256SUMS`.
2. Check every file against `SHA256SUMS` (on Linux or macOS:
   `sha256sum --check SHA256SUMS`, or `shasum -a 256 -c SHA256SUMS`). Every line says `OK`, and
   `SHA256SUMS` lists every file of the draft and nothing else.
3. Every artifact has a build provenance attestation and a software bill of materials. Check the
   provenance of each artifact with GitHub's CLI:
   `gh attestation verify <file> --repo georgemilroy/firecraft`. Until a release process
   makes them (none exists, ADR-0020), this step fails, and so does the entry.
4. The run of the release process that made the draft passed every step, the owner's approval
   among them, and the draft was made from the commit the tag points at.

**Record:** the result of steps 2 and 3 for each file, and where the run that made the draft is recorded.

### QA-034 · Every tier-1 platform is checked on the built artifacts

**Systems:** Windows, macOS and the web (Chrome, Edge, Firefox and Safari): every tier-1 platform.

1. Confirm that every other entry of this checklist was done on the artifacts of the draft
   release (by file name and checksum), not on a build made elsewhere.
2. Confirm that each system and browser above appears in at least one entry's record.

**Record:** for each platform, the artifact used (file name and SHA-256) and the entries done on
it.

### QA-035 · An exploratory session on every tier-1 platform

**Systems:** Windows, macOS and the web.

1. Write a charter before you start: what the milestone delivers (for M1: first start, adding each
   kind of connection, the list of projects on **Home**, emulators, **Settings**, **Settings →
   Data**, **Erase all data**, settings export and import, the privacy statement), what to look
   for (anything confusing, wrong, slow, lost or unsafe), and how long (about an hour per
   platform).
2. On each platform, use the app freely along the charter, as a new user would, with test data
   only. Take notes as you go.
3. Open an issue for every finding before the milestone is closed.

**Record:** the charter, the time spent on each platform, and the list of issues opened.

### QA-110 · The release gates hold

**Systems:** none; this is read from the records.

1. `cargo xtask trace` on the tagged commit shows every requirement of the milestone verified.
2. `cargo xtask ci` passed on that commit, and so did the proofs that no machine makes by itself
   (spec 012, section 10): the gate on macOS and Linux, the web smoke tests in Firefox and Safari, the
   keychain contract tests, the fuzz targets and the cross-origin canary.
3. The security review before the release (QA-044) is recorded under its section below, "The
   review of everything since the previous release", and under `docs/evidence/QA-044/`, with no
   open finding of high or critical severity.
4. Every entry of this checklist was done on every system it names, and passed.
5. The performance budgets due by this milestone hold, as their benchmarks report.

**Record:** each of the five, with the file that shows it.

## Other checks before the release

These are not requirements checked by hand, but the release needs them done. They are here so that
they are not forgotten.

### Google sign-in with the owner's own client (OA-15, OA-16)

**Systems:** the desktop app of the draft, on Windows or macOS, with the owner's Google account.

1. Before the release: OA-15 is done, and its answers are in the knowledge register as Observed
   (KC-362, KC-363 and KC-394). If it is not done, the release does not offer Google sign-in
   (the exit criteria of M1 in [Delivery](specs/013-delivery.md#m1--connections--preview-01)).
2. OA-16: with the OAuth client made for OA-15, sign in once from **Add connection**, add one
   project, sign in a second time, then sign the account out.

Record what happened at each step, whether the second sign-in returned a refresh token (FireCraft
says so if it did not, KC-366), and which project a refused request named, if one was refused
(KC-395).

### The console link to a project's service accounts (KC-184)

**Systems:** any browser where the owner is signed in to the Google Cloud console.

1. Open `https://console.cloud.google.com/iam-admin/serviceaccounts?project=<project ID>` with a
   project the owner has.
2. The page that opens is the service accounts page of that project (its name shows at the top).
3. Do the same with a second project: the page follows the address, not the project opened last.

Record the result, and update KC-184 in the knowledge register from Inferred to Observed, or say
what the console did instead.

### The known problems are current (REL-013)

**Systems:** none; read `packaging/known-problems.md` and the draft's notes.

1. Read the list against the open issues, the latest results of the checks and the knowledge
   register's Open entries. Remove what is fixed; add what a user would meet.
2. In the draft release's notes, the section **Known problems** says the same.

Record the list as published, or `None known.`

### The review of everything since the previous release (QA-044)

Needed before every release. The result is written under this section of the completed checklist,
which is kept with the release.

**Systems:** none; read the commits of the release's range against the threat model, sections 2
to 4 and 13 of [Security and privacy](specs/003-security-privacy.md).

1. Name the range: from the previous release's tag to the commit the new tag points at
   (`git log --oneline v<previous>..<commit>`). The first release has no previous release, so its
   range is the whole history up to that commit (`git log --oneline <commit>`), not only the last
   stage.
2. Read every change of the range (`git diff v<previous>..<commit>`; for the first release, every
   file at that commit) against the threats of section 3. For each threat of that table, write down
   whether the range touches it and what was read for it.
3. Write down each finding with its severity (low, medium, high or critical) and its state: fixed,
   with the commit that fixes it, or open.
4. No finding of high or critical severity is open. One that is open keeps the release from being
   published (QA-110, step 3).

**Record:** under this section of the completed checklist: the range (its first and last commit, or
"the whole history up to" the tag's commit), who reviewed it, the threats looked at with what was
read for each, and every finding with its severity and its state. Record the same as a dated review
under `docs/evidence/QA-044/`, in the form of the records there.

### The threat model matches the release (SEC-100)

Needed before every release that raises the minor version, and whenever a trust boundary, a
credential type or an allow-listed host has changed since the last review.

**Systems:** none; read sections 2 to 4 and 13 of
[Security and privacy](specs/003-security-privacy.md) and the code of the tagged commit.

1. Every credential the code holds, stored or in memory only, is listed under A1 with where it is
   held.
2. Every host the code may contact is on the egress allow list, and every page it opens is named
   there as opened in the browser.
3. Every boundary the code crosses is in section 4 with the threats that cover it: the programs it
   starts, the sockets it listens on, the files it reads from shared places, and what the web
   build reads from its host and keeps in the browser.
4. Every control a threat names is in the code, or is marked with the milestone it arrives in.
5. Every risk of section 13 still says what the code does.

Record a dated review under `docs/evidence/SEC-100/`, in the form of the records there, naming the
commit read. A result of fail keeps the release from being published until the specification is
amended and the review repeated.

### If the release turns out to be harmful (QA-112)

Follow [Withdrawing a harmful release](guide/withdrawing-a-release.md). A published release is
never deleted.

### The deployed site's headers and its canonical origin (REL-032, REL-034)

**Systems:** the deployed site, from any computer with `curl`.

1. `curl -sI https://<site>.web.app/` shows `content-security-policy` naming
   `https://<site>.web.app/app-<hash>.js` and ending with `frame-ancestors 'none'`,
   `x-frame-options: DENY`, `cross-origin-opener-policy: same-origin`,
   `x-content-type-options: nosniff`, `referrer-policy: no-referrer`,
   `strict-transport-security` and `cache-control: no-cache`.
2. `curl -s https://<site>.web.app/canonical-origin.txt` prints exactly the canonical origin, and
   `curl -sI` of the same address shows a plain text type, not `text/html`.
3. Open `https://<site>.firebaseapp.com/`, the site's second default address. Write down what
   happens: the page should either send you to the canonical origin or not start; it must not
   start and keep data there.

Record the headers as received and what step 3 showed.

### The site serves the release's files and nothing else (REL-036)

Needs the Firebase project and its Hosting site, which do not exist yet (OA-3). Until they do,
this entry cannot be done, and the release is not deployed.

**Systems:** the folder that was deployed and the deployed site, from any computer with `curl`;
the site in Chrome and one other browser.

1. List the files of the Hosting release: the folder `target/package/work/hosting/site` that
   `cargo xtask package hosting --origin <canonical origin> --archive FireCraft-<version>-web.zip`
   made from the draft's web archive, and that was deployed. It holds exactly the files of the
   archive's `site/` folder and `canonical-origin.txt`, and nothing else.
2. For each file of that list, `curl -s https://<site>.web.app/<file>` and compare its SHA-256 with
   the file in the folder (on Linux or macOS, `curl -s <address> | shasum -a 256`). Every one is
   the same. Fetch the page itself at `https://<site>.web.app/` too: it is the same as
   `index.html`.
3. Open the site in the browser, with the developer tools' **Network** tab open, and reload the
   page. Every request the page makes is for a file of the list at step 1, at the site's own
   origin. None goes to another host, and none to a path under `/__/`, where Hosting serves files
   of its own on every site (KC-099).

**Record:** the list of step 1, the result of the comparison at step 2, and the requests seen at
step 3 in each browser.

### The web checks on a preview channel before the release (REL-035, REL-032)

Needs the Firebase project, its Hosting site and the deploy identity, which do not exist yet
(OA-3). Until they do, this entry cannot be done.

**Systems:** a preview channel of the app's site, from any computer with `curl`, in Chrome, Edge,
Firefox and Safari.

1. Create a preview channel of the site for this release, for example `rc-<version>`, and read its
   address, of the form `https://<site>--<channel>-<hash>.web.app` (KC-101). A channel expires
   after 7 days unless it is given another time (KC-101): finish this entry before then, or make
   it again.
2. Make the files for the channel's own origin, never for the live site's:
   `cargo xtask package hosting --origin https://<site>--<channel>-<hash>.web.app --archive
   FireCraft-<version>-web.zip`, with the draft's web archive. Check that
   `target/package/work/hosting/site/canonical-origin.txt` holds the channel's address, not the
   live site's (REL-035).
3. Deploy that folder to the channel, and not to the live site, as the deploy identity of OA-3
   (with the Firebase CLI, `firebase hosting:channel:deploy <channel> --project <project ID>`, run
   in `target/package/work/hosting`, where the made `firebase.json` is).
4. At the channel's address, do step 1 of "The deployed site's headers and its canonical origin"
   with the channel's address in place of `https://<site>.web.app`: every header REL-032 names is
   there, and the policy names the script at the channel's address. Do its step 2 too: the file
   names the channel's address.
5. At the channel's address, in each browser above, do steps 1 and 2 of REL-031, steps 1 to 3 of
   SEC-073 and steps 2 and 3 of the entry for REL-036, each with the channel's address in place of
   the site's. The app starts, keeps its data at that address, and sends no one to the live site.

**Record:** the channel's address, the commit of the archive deployed to it, the headers as received
at step 4, and the result of each check at step 5 in each browser.
