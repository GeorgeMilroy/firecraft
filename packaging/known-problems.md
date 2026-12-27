# Known problems of the next release

Every release's notes have a section **Known problems** (REL-013), and `cargo xtask release-notes`
copies it from this file: everything below the line `---`, as it is. Nothing above that line is
copied.

How to keep it:

- Write for a person who uses FireCraft, not for a developer: what they will meet, on which system,
  and what they can do about it. No requirement or register IDs below the line.
- One list item (`- `) per problem. A problem that is fixed comes out in the same change as the fix.
- When no problem is known, the text below the line is exactly `None known.`, on a line of its own.
  An empty text is refused, so that a file cut short is never read as "nothing known".
- Before each release, read it again against the open issues, the latest results of the
  checks and the knowledge register's Open entries. `cargo xtask release-notes rehearsal` writes the
  notes a release made now would carry, and fails on a file without its text.

Where each item comes from, today: the unsigned builds (REL-014); macOS 11 and 12 untested
(PRD-062); the keychain after an update on macOS (KC-093); Linux without a key store (KC-178 and
`PRIVACY.md`); Safari and the emulators (KC-305); Safari's deletion after seven days (KC-339,
KC-341 and `PRIVACY.md`); Safari after a reload (the runs of
the web tests in Safari until 2026-12-27; nothing has run them there since, ADR-0020).

---

- **The Windows and macOS builds are not signed.** Windows and macOS warn you before the first
  start, and on Windows 11 Smart App Control can block FireCraft with no way to allow it. The
  section "These builds are not signed" below says what you will see and what to do.
- **macOS 11 and 12 are untested.** FireCraft is built to start on macOS 11 and later. It
  was last tested on macOS 15, and newer builds are not tested on a Mac at present. If it does not start on your version, please report it.
- **macOS may ask about the keychain after an update.** After you replace FireCraft with a new
  version, macOS may ask whether FireCraft, or the command-line program `firecraft-cli`, may use
  the key it saved. This has not yet been tried on a Mac. The section "What FireCraft keeps in your
  keychain" below says what each answer does.
- **On Linux the desktop app saves nothing.** There is no Linux download yet. A build made from the
  source code on Linux has no keychain to keep its key in, so it cannot save or add a connection.
- **Safari may not reach the emulators.** The web app is served over HTTPS, and Safari may refuse
  its requests to the Firebase emulators on your computer (`http://127.0.0.1` or
  `http://localhost`). To work with the emulators, use the desktop app.
- **Safari may not keep the web app's data.** Safari deletes a site's saved data after seven days
  of use in which you did not open the site, and may do so even when it agreed to keep the data.
  Your connections and settings in the web app are then gone, and you add them again.
- **Safari may lose the web app's data when you reload the page.** The automated tests of the web
  app in Safari found that, after a reload, the saved connections were not read back. This is being
  investigated. Until it is fixed, use the web app in Chrome, Edge or Firefox, or the desktop app,
  if you need your connections to stay.
