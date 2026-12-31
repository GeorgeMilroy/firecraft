# Your data

FireCraft has no server and no account. What it keeps, it keeps on your device, encrypted. This
page says what that is, where it is, and how to clear it, erase it, or move your settings to
another device.

**Settings → Data** shows all of it on your own device.

## What FireCraft keeps

FireCraft keeps these kinds of data. The names are those that **Settings → Data** shows, and the
periods and sizes are the defaults: see [How much is kept](#how-much-is-kept).

| Kind | What it holds | Kept |
| --- | --- | --- |
| **Settings** | What you choose in **Settings** | Until you change them |
| **Connections** | Each connection's name, project ID, hosts, environment tag, read-only marks, colour, group, notes and principal (an e-mail address), when it was added and last used, what else you set for it, and a reference to its credential | Until you remove them |
| **Credentials** | Service account keys. For Google sign-in: the OAuth clients you supplied (name, client ID and secret) and, for each signed-in account, its refresh token, its client, its Google identifier and address, and the scopes granted. For the Google Cloud CLI: the location of the program you confirmed, with its owner, mode, size and modification time | Keys until no connection uses them; Google sign-ins until you sign out; clients until you remove them; a Google Cloud CLI location until its last connection is removed |
| **Open tabs and panes** | The connection, database and path that each tab shows, and how it shows them; in panels, also the path you chose: document IDs, and names of collections and fields | Until you change or close them |
| **Saved queries** | The queries you save, with their names and the values in them | Until you delete them |
| **Query history** | The queries you ran, with the values you gave them, on which database and when. Never what they returned | 30 days, and the latest 100 of each database |
| **Known names** | The databases and the paths of collections FireCraft has seen, and when it last saw them. A path can hold document IDs | Until not seen for 30 days |
| **Activity log** | Each change made to a project: when, on which project and database and as whom, which documents, how it ended, and the values written | 30 days, and up to 500 MiB together with the undo snapshots |
| **Undo snapshots** | **Whole documents**, each as it was before FireCraft changed or deleted it, so that the change can be undone | As long as their entry in the activity log. Near the size limit of everything saved, those of the oldest changes are deleted first |
| **Usage history** | For each day, connection, database and path, how many documents were read, written and deleted, and how many bytes | 30 days |
| **Saved views and filters** | How you set a collection to be shown, in panels with the path you chose (document IDs, and names of collections and fields), and your filters with the values in them | Until you delete them |
| **Copy kept before an update** | All of the above, credentials included, as it was before a new version changed its form | Until the update has finished and every kind can be used again. Earlier when saved data is deleted, also by a clean-up |

So data from your projects is among it: the documents you change, and the values in your queries,
your filters and the activity log. To keep less:

- Clear a kind at any time: see [Clearing one kind](#clearing-one-kind).
- Shorten how long it is kept, or lower its size.
- Turn off the setting **Keep what a change replaces, for Undo** (`undo.capture`). FireCraft then
  keeps no document before a change and no values in the log, and no new change can be undone. The
  log still says which documents were changed. What was kept before stays until its entries
  expire, unless you clear it.

The web app keeps the same kinds, but no credential: see [In the web app](#in-the-web-app). Where it
is not at the root of its address, it keeps no saved queries, query history, undo snapshots or saved
views either, and no values in the activity log.

### What FireCraft never keeps

- Documents that you only read, and what a query returned. A whole document is kept only when
  FireCraft changes or deletes it, as an undo snapshot. Values that you write, in a new document
  too, are kept in the activity log.
- The answers of the connection test.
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

On Linux this version keeps none of this data, because it has no key store there yet. It can add no
connection. It writes logs to `~/.local/state/firecraft/logs` (or under `$XDG_STATE_HOME`), and
makes a store folder that holds nothing of yours, `~/.local/share/firecraft/store` (or under
`$XDG_DATA_HOME`).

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
their size, and how long they are kept. It also says how many saved items cannot be read. They are
left untouched until you clear that kind, where it can be cleared on its own.

### How much is kept

How long the query history, the known names, the activity log and the usage history are kept, how
large the log may grow, how many items and how much data one change keeps for **Undo**, and the size
limit of everything saved (1,024 MiB) are settings. Where **Settings → Data** shows no control for
them, the [command line](command-line.md) changes them. `firecraft-cli run settings.get` lists them,
and this turns off that documents are kept for undo:

```text
firecraft-cli run settings.set --params '{"key":"undo.capture","value":false}' --confirm undo.capture
```

When a lower number would delete saved entries at once, FireCraft first says which kinds are
deleted, and changes nothing until you confirm. A copy of your data kept before an update is then
deleted too, and FireCraft says so. The same holds when you reset settings to shorter periods or
lower limits.

A clean-up at each start, and once a day, deletes what is past these periods and sizes. It leaves
out a kind that this version cannot use as it is stored, and **Settings → Data** says so. When that
is the activity log, it leaves out the undo snapshots too. When it is the undo snapshots alone, it
still deletes the entries of the log that never had any, by the period and the size of the log but not
by the size limit of everything saved; an entry that has or had some stays. What is left out is kept
longer, also when everything saved is then above its limit.

### Clearing one kind

Each kind has its own button, and asks first:

- **Clear settings**: every setting goes back to its default. Your connections and credentials
  stay as they are. Data past the default periods is then deleted, and the question says how much.
- **Clear connections**: every saved connection is removed from this device. Your settings and
  credentials stay as they are.
- **Clear credentials**: every saved key, Google sign-in and OAuth client is removed from this
  device; connections that used one will ask for it again. Your settings and connections stay as
  they are.
- **Clear activity log**: every entry is removed, with the undo snapshots, so nothing already done
  can be undone.
- **Clear undo snapshots**: every document kept for undo is removed, so nothing already done can be
  undone. The entries of the activity log stay, and say so.
- **Clear tabs and panes**, **Clear saved queries**, **Clear query history**, **Clear known names**,
  **Clear usage history** and **Clear saved views** each remove that kind alone.
- **Delete the copy**, while one is kept: an update that has not finished can then no longer go back
  to it.

Clearing credentials deletes Google sign-ins from this device without asking Google to end them.
The confirmation names the page of your Google Account where you remove FireCraft's access,
<https://myaccount.google.com/permissions>.

None of this can be undone.

A kind that this version of FireCraft does not read as it is stored cannot be cleared on its own:
a newer version may read it, and only **Erase all data** removes it, together with everything else
that FireCraft saved. The activity log and its undo snapshots change together: while FireCraft does
not read one of them, it does not clear the other either. The page also says so when there is
saved data of a kind that this version does not know at all.

Such a kind also stops some of what you do:

- While FireCraft does not read the activity log, it changes no document: every change is written to
  the log before it is sent.
- While it does not read the undo snapshots alone, it changes no document of which it would have to
  keep one, and creates none: a new document gets one too, which says that there was nothing before.
  Turn off **Keep what a change replaces, for Undo** to make changes that cannot be undone.
- While it does not read a kind that can hold something of a connection, it removes no connection
  (see [Removing a connection or a credential](connections.md#removing-a-connection-or-a-credential)).
- While it does not read the known names, an import cannot replace a connection by one to another
  project, nor by an emulator in place of the real project or the other way round. You can still add
  that one as a copy.

To put only your settings back to their defaults, without clearing them, **Settings** also offers
a reset of all settings or of one section.

### Erasing everything

**Erase all data** removes everything FireCraft saved on this device and the key that protects
it, as if FireCraft had never run here:

- every kind of data in the table above;
- the key that protects them;
- the copy of the saved data kept while it is updated to a new version;
- the log files, with the notes of earlier crashes.

If you started FireCraft with another data folder (for example another `XDG_DATA_HOME`), the saved
data there uses the same key: erasing here makes it unreadable too.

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

The web app keeps what it saves in the browser, for its site only. It differs
from the desktop app in four ways.

### Credentials last for the session

A service account key or a pasted token is held only in the page's memory. When you close or
reload the tab, it is gone, and the connection asks for it again. When that is true of every
connection, **Home** says "Every connection needs its credential again": give each its credential
with **Replace credential**, from its menu. Their settings are kept.

The web app cannot save a credential in this version: **Save on this device** is shown when you add a
service account key, but it is disabled, because it needs a passphrase that a later version adds.
A pasted token is never saved.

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

In a private window the browser deletes everything FireCraft saved when you close the window,
whatever it answered here. Use an ordinary window, or export your settings first.

### When the web app saves nothing

In these cases the web app keeps nothing, and what you change lasts until the tab closes. **Home**
says which applies, and no connection can be added.

| What **Home** says | Why |
| --- | --- |
| FireCraft saves nothing in this browser | The page was not opened over a secure connection, or the browser does not offer the page a database, protected keys, or a way to tell whether another tab uses your saved data |
| This address is not the site's main address, and FireCraft is taking you there | The site that serves the app names another address as its main one. See [Hosting the web app yourself](self-hosting.md#5-one-address-or-several-canonical-origintxt) |
| It could not read which address is the site's main one | Data saved at another address would not be found at the main one. Reloading the page tries again |
| This page was opened over http, which is not encrypted | The address starts with `http://` and is not this computer as `localhost` or `127.0.0.1`. Open the app over `https://`, or as `http://localhost`. See [Hosting the web app yourself](self-hosting.md#5-one-address-or-several-canonical-origintxt) |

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
- it is damaged in a way this version cannot read;
- in the web app, the browser has no space left for this site: free some space first;
- FireCraft's own folder, or a folder or file in it, is a link to another place or has a second name
  elsewhere: see [below](#when-firecrafts-folder-is-a-link).

When you clear the site's data in the browser while the web app is open, the app says that your
saved data was closed in this tab. The same can happen when another tab erases it. It then saves
nothing more in that tab: reload it.

**Erase all data** starts again with nothing saved, but it is a separate action that you choose
yourself: FireCraft never offers it as the answer to the failure, because nothing saved can be
recovered without the key.

### When FireCraft's folder is a link

FireCraft does not follow a link in the place of its own folder, or of a folder or file in it, as
when you moved the folder to another drive and left a link. A link further up is followed, as where
your whole profile was moved. To open your saved data again:

1. Close FireCraft.
2. Remove the link, and not what it leads to. On Windows, in the Command Prompt,
   `rmdir "%LOCALAPPDATA%\FireCraft"` without `/S` removes only the link. On macOS and Linux, use
   `rm` with the link's name, without `-r` and without a `/` at the end.
3. Copy the folder itself back, in Explorer, Finder or your file manager, under its old name, so
   that `store` is again exactly [where it is kept](#where-it-is-kept).
4. Start FireCraft again. Delete the folder you copied from only when your saved data is there.

Do not start FireCraft, or run `firecraft-cli` on your saved data, before the folder is back: it
would begin with nothing saved. If that happened, close it, move the new folder aside, and put your
own in its place. Do not choose **Erase all data**: it removes the key that the data you moved needs.

Rarer cases:

- **The link is a folder in FireCraft's own.** Give that folder's path in step 2 instead.
- **The link is a file.** On Windows, use `del` with the file's path. Never use `del` on a link to a
  folder: it deletes the files the link leads to.
- **A drive is mounted at the folder**, on Windows. That counts as a link too. With FireCraft closed,
  copy the `store` folder on it to another place, take the drive's path away in Disk Management, and
  put `store` into the empty folder that is left.
- **A file in the folder has a second name elsewhere** (a hard link), on macOS and Linux. Close
  FireCraft, copy the file within its folder, and give the copy the file's name in place of the old
  one.

A log folder that is a link is not used either: the log is then kept in memory only.

Requirements: LOC-001, LOC-002, LOC-007, LOC-010, LOC-016, LOC-017, LOC-040, LOC-042, LOC-045,
LOC-051, LOC-069, SEC-007, SEC-076, SEC-077, SEC-092, SEC-125.
