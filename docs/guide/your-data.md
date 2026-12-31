# Your data

FireCraft has no server and no account. What it keeps, it keeps on your device, encrypted. This
page says what that is, where it is, and how to clear it, erase it, or move your settings to
another device.

**Settings → Data** shows all of it on your own device.

## What FireCraft keeps

FireCraft keeps three kinds of data:

| Kind | What it holds | Kept |
| --- | --- | --- |
| **Settings** | Your choices in **Settings**: theme, density, interface scale, motion, time zone, clock, finding emulators at start and the emulator ports, and how the switcher groups connections | Until you change them |
| **Connections** | Each connection's name, project ID, hosts, environment tag, read-only mark, colour, group, notes and principal (an e-mail address), and a reference to its credential | Until you remove them |
| **Credentials** | Service account keys. For Google sign-in: the OAuth clients you supplied (name, client ID and secret) and, for each signed-in account, its refresh token, its client, its Google identifier and address, and the scopes granted. For the Google Cloud CLI: the location of the program you confirmed, with its owner, mode, size and modification time | Keys until no connection uses them; Google sign-ins until you sign out; clients until you remove them; a Google Cloud CLI location until its last connection is removed |

The web app keeps settings and connections, but no credential: see
[In the web app](#in-the-web-app).

### What FireCraft never keeps

- Data read from your projects. This version reads none beyond the connection test, whose answers
  are neither shown nor kept.
- Access tokens, including a token you pasted. They are held in memory only.
- Anything that the Google Cloud CLI keeps.

## Where it is kept

| Platform | Saved data | Logs |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\FireCraft\store\` | `%LOCALAPPDATA%\FireCraft\logs\` |
| macOS | `~/Library/Application Support/io.github.georgemilroy.firecraft/store/` | `~/Library/Logs/FireCraft/` |
| Web | An IndexedDB database named `firecraft`, private to the site that served the app | In memory only |

On Windows the folder is the local one, which a roaming profile does not copy to other machines.

The key that protects the saved data is held by your operating-system account: in Windows
Credential Manager, or in the macOS login keychain, under the name
`io.github.georgemilroy.firecraft` and the account `device-key/v1`. It stays on this device: it is
not synchronised with other devices.

On Linux this version keeps no credentials, connections or settings, because it has no key store
there yet. It can add no connection. It writes logs to `~/.local/state/firecraft/logs` (or under
`$XDG_STATE_HOME`), and makes a store folder that holds nothing of yours,
`~/.local/share/firecraft/store` (or under `$XDG_DATA_HOME`).

## How it is protected

- Every value FireCraft saves is encrypted with AES-256-GCM. Nothing is written in plain text.
- In the desktop app, the encryption keys are derived from one random 256-bit key held in the
  keychain (above). Without that key, the saved data cannot be read, by anyone, FireCraft
  included. There is no way to recover it.
- In the web app, the keys are made by the browser's own cryptography, as keys that the page's
  script can use but never read.
- A copy of the store taken to another computer cannot be read there: the key stays behind.
- The logs are plain text, so they hold nothing of yours: no token, no key, no identifier of yours
  and no data from a project. A line about a request records only its method, host, path
  template, status, duration and sizes.

## Settings → Data

Open **Settings** and choose **Data**. For each kind of data it shows how many items are saved,
their size, and how long they are kept. It also lists any saved item that cannot be read; such an
item is left untouched until you clear it.

### How much is kept

**Settings → Data** also sets how long the activity log is kept and how large it may grow, how many
items and how much data one change keeps for **Undo**, and the size limit of everything saved. When
a lower number would delete saved entries at once, FireCraft first says which kinds are deleted, and
changes nothing until you confirm. A copy of your data kept before an update is then deleted too,
and FireCraft says so. The same holds when you reset settings to shorter periods or lower limits.

### Clearing one kind

Each kind has its own button, and asks first:

- **Clear settings**: every setting goes back to its default. Your connections and credentials
  stay as they are.
- **Clear connections**: every saved connection is removed from this device. Your settings and
  credentials stay as they are.
- **Clear credentials**: every saved key, Google sign-in and OAuth client is removed from this
  device; connections that used one will ask for it again. Your settings and connections stay as
  they are.

Clearing credentials deletes Google sign-ins from this device without asking Google to end them.
The confirmation names the page of your Google Account where you remove FireCraft's access,
<https://myaccount.google.com/permissions>.

A kind that this version of FireCraft does not read as it is stored cannot be cleared on its own:
a newer version may read it, and only **Erase all data** removes it, together with everything else
that FireCraft saved. The activity log and its undo snapshots change together: while FireCraft does
not read one of them, it does not clear the other either.

None of this can be undone.

To put only your settings back to their defaults, without clearing them, **Settings** also offers
a reset of all settings or of one section.

### Erasing everything

**Erase all data** removes everything FireCraft saved on this device and the key that protects
it, as if FireCraft had never run here:

- your settings, connections and credentials;
- the key that protects them;
- the copy of the saved data kept while it is updated to a new version;
- the log files, with the notes of earlier crashes.

To confirm, type `erase`. FireCraft then starts as it did the first time. This cannot be undone, and
an erasure that has begun cannot be cancelled either: it goes on to its end and says what it did, on
the command line also after Ctrl+C. One that was cut short, as when the computer lost its power,
can leave data that nothing can read. Choose **Erase all data** again to finish it.

If the keychain does not answer in time, nothing but the key can be gone yet, and FireCraft cannot
tell whether it is. Your saved data then stays closed until the keychain has answered, so that
nothing new is saved under a key that may still be removed. Answer the keychain if it asks
something, then choose **Try again**: your data opens as before, or FireCraft says that the key is
not in the keychain. In that case choose **Erase all data** again to finish.

In the web app, it deletes the site's database with its keys, and lets go of the credentials held
in the page. A browser may keep the deleted bytes on disk until it compacts its storage.

Google sign-ins erased this way are not ended at Google: remove FireCraft's access on the page of
your Google Account named above.

## Exporting and importing settings

Under **Export and import**:

- **Export settings** writes a settings file, `firecraft-settings.json` by default, where you
  choose. It holds your settings and your saved connections, in your order, and never a
  credential, so you can bring them to another device. The section says how many connections the
  file will hold before you choose where to save it.
- **Import settings** reads such a file and shows what would change before anything does. Nothing
  changes until you import; imported settings replace the ones you have.

A connection in the file holds its name, project, sign-in method, environment tag, read-only
state, the account it acts as, its quota project, emulator addresses, group, colour, notes,
default database and how many requests it runs at once. It never holds a key, a token, a client
secret, a Google sign-in, the confirmed location of the Google Cloud CLI, the dates it was added
or last used, or anything of the key that protects your saved data.

When you import, tick the sections to bring in. Each connection of the file is listed with its
name, project, method and tag, and nothing is chosen for it at first:

- one that is not saved here: **Add** or **Skip**;
- one that is saved here: **Skip**, **Replace** (the saved one takes the file's values) or
  **Add as a copy** (a new connection whose name ends in "(copy)").

**Import** waits until each listed connection has a choice. A replace lists each difference, and
asks you to tick, one by one, other emulator addresses, another environment tag, read-only turned
on or off, and a dropped link to its credential: a replace keeps the credential only when the
method, the project and the account stay the same. The credential itself stays saved either way.
A change of the resources of a connection names what is added and what is taken away, each with its
kind. When there are more names than a line has room for, a button below it, such as
**Show all 41 that are added**, lists every one of them, a hundred at a time.

A connection that is added or copied comes without its credential: give it its key, paste a
token, confirm the Google Cloud CLI's location or sign in again before it can be used. Until then
it sends nothing. After the import, the section says how many connections were added, copied,
replaced and left out, with a button to Home, which lists what each one needs.

A change that makes a protection weaker is marked **Less safe**, and you apply each one on its
own, with "Apply this change to" and the setting's name. Sections of the file that this version
does not import are listed as skipped.

FireCraft refuses a file, and changes nothing, when it is larger than a settings file may be,
nested too deep, not JSON, not a FireCraft settings file, written by a newer version of FireCraft,
when it gives a setting a value it cannot have, or when a connection in it is not one FireCraft
could save: two with the same ID, more than 1,000, an account that is not an e-mail address, or a
value that typed input would refuse. The message names the connection by its place in the file. An
import saves everything you chose at once, or nothing.

A name, a group or a label in the file that holds a line break or another character that cannot be
seen is taken with a mark, □, in its place. Spaces that follow each other, and spaces of an unusual
width, become one ordinary space, a letter keeps at most eight accents or other marks on it, and a
text of more than 200 characters is cut. So a name cannot push a part of itself onto a line of its
own with blanks that you do not see; a long name still continues on the next line where the window
is narrow. When you type such a name yourself, FireCraft changes nothing in it: it refuses the name
and says why.

The name of a bucket or a database that was added by hand or marked read-only is never changed:
with such a character FireCraft refuses the file. The default database is cleaned as a name is,
and a blank one becomes `(default)`. An
earlier version took such names. A resource that you added by hand with one is no longer listed. A
read-only mark that was saved with one stays in force on this device, and the export says how many of those marks are not in the file. If you
import the file here, a replaced connection keeps them and a copy gets them too; on another device
they are missing.

A connection that is well formed but that this platform cannot use does not stop the import. In
the web app, that is a connection to an emulator on another computer, which a web page cannot
reach. It is listed with the others, with the reason in place of its choices, and it is left out;
the rest of the file is imported as you chose. The desktop app can import it.

## In the web app

The web app keeps your settings and connections in the browser, for its site only. It differs
from the desktop app in four ways.

### Credentials last for the session

A service account key or a pasted token is held only in the page's memory. When you close or
reload the tab, it is gone, and the connection asks for it again. When that is true of every
connection, **Home** says "Every connection needs its credential again": give each its credential
with **Replace credential**, from its menu. Their settings are kept.

To keep a service account key in the browser, set a passphrase first, under **Settings → Data**.
Then tick **Save on this device** when you add the key, or choose **Save on this device…** on the
connection's overview. FireCraft does not hold the text of a key once it was read, so it asks for the
key again, with your passphrase. The key is encrypted under the passphrase, and is ready again each
time you unlock FireCraft. A pasted token is never saved.

The state of the passphrase is always shown in the status bar: whether there is none, or whether
what is saved is locked or unlocked. It leads to **Settings → Data**.

### Persistent storage

When you first save something, the web app asks your browser to keep its data even when the
browser runs short of space. **Settings → Data**, under **Keeping data in this browser**, shows
the answer:

- The browser keeps FireCraft's data even when it runs short of space.
- The browser has not agreed: it may clear what FireCraft saved when it runs short of space.
  Export your settings to keep a copy.
- The browser does not say.

Firefox asks you whether to allow it. Safari and most Chromium-based browsers, such as Chrome and
Edge, decide by themselves from how you use the site, without asking.

In Safari, whether or not it agreed, the browser deletes a site's saved data after seven days of
use in which you did not open the site. Open FireCraft at least once a week, or export your
settings.

### When the web app saves nothing

In these cases the web app keeps nothing, and what you change lasts until the tab closes. **Home**
says which applies, and no connection can be added.

| What **Home** says | Why |
| --- | --- |
| FireCraft saves nothing in this browser | The page was not opened over a secure connection, or the browser does not offer the page a database, protected keys, or a way to tell whether another tab uses your saved data |
| This address is not the site's main address, and FireCraft is taking you there | The site that serves the app names another address as its main one. See [Hosting the web app yourself](self-hosting.md#5-one-address-or-several-canonical-origintxt) |
| It could not read which address is the site's main one | Data saved at another address would not be found at the main one. Reloading the page tries again |

### Another tab

Only one tab, or one copy of FireCraft, changes your saved data at a time. Another one says
"Another FireCraft is using your saved data": what you change there lasts until it closes. Close
the other one, then try again. Starting the desktop app a second time shows the window that is
open and opens no other.

## When saved data cannot be opened

If FireCraft cannot open what it saved, it says why, changes nothing, and offers **Try again**:

- the key that protects it is not in this device's keychain, the keychain is locked, refused
  FireCraft the key, or did not answer in time. After an answer that never comes, close FireCraft
  and start it again;
- the key on this device does not open it, as happens when it was copied from another computer;
- it was written by a newer version of FireCraft: use that version, or update this one;
- it is damaged in a way this version cannot read.

**Erase all data** starts again with nothing saved, but it is a separate action that you choose
yourself: FireCraft never offers it as the answer to the failure, because nothing saved can be
recovered without the key.

Requirements: LOC-001, LOC-002, LOC-007, LOC-010, LOC-016, LOC-017, LOC-040, LOC-042, LOC-045,
LOC-051, SEC-007, SEC-076, SEC-077, SEC-092, SEC-125.
