# Connections

A connection is one Firebase project, or one set of emulators, reached with one credential,
together with your settings for it: its name, its environment tag and whether it is read-only.
One credential can serve several connections, for example two projects that the same service
account can reach.

This page says how to choose a way to connect, and what you can do with a connection once it
exists. Each method has a page of its own with its steps.

## First: FireCraft acts with your credential's permissions

FireCraft acts with the IAM permissions of the connection's credential in Google Cloud. Your
Security Rules do not apply to anything FireCraft reads or writes.

FireCraft is an administration tool, not one of your app's users: it calls Google's APIs as the
service account, the Google account or the token you give it. So FireCraft can read and change
whatever that credential is allowed to, whatever your rules say.

Give a credential only the roles it needs, and use the read-only mark (below) where you only want
to look.

## Choosing a way to connect

On **Home**, choose **Add project**. **Add connection** opens and lists every method, with what
each needs. A method this platform does not offer is shown with the reason.

| Method in **Add connection** | Desktop app | Web app | What you need | How long it works |
| --- | --- | --- | --- | --- |
| **Use a service account key** | Yes | Yes | A key file of a service account | Until the key is deleted at Google |
| **Sign in with a Google account** | Yes | Not yet: it arrives in the web version in a later release | Your Google account and an OAuth client that you create once, in a Google Cloud project of your own | Until you sign out, or Google ends the grant |
| **Use the Google Cloud CLI sign-in** | Yes | No: a web page cannot start programs on your computer | The Google Cloud CLI on this computer, signed in to your account | As long as the Google Cloud CLI is signed in |
| **Use a pasted access token** | Yes | Yes | An access token you obtained yourself | About an hour; then you paste the next one |
| **Connect to the emulators** | Yes | Yes, emulators on this computer only | The Firebase emulators running | While the emulators run |

How to choose:

- To try FireCraft without risk, connect to the emulators. See [Emulators](emulators.md).
- If you already use the Google Cloud CLI, its sign-in needs no new secret: FireCraft keeps
  no credential of it. See [Google Cloud CLI](google-cloud-cli.md).
- To sign in as yourself without the Google Cloud CLI, use Google sign-in in the desktop app.
  See [Google sign-in](google-sign-in.md).
- In the web app, where your organisation does not allow service account keys, paste an
  access token. See [Pasted access token](access-token.md).
- A service account key works everywhere, but it is long-lived and powerful: whoever holds
  the file can act as the service account until the key is deleted. Prefer the other methods
  where you can. See [Service account key](service-account-key.md).

FireCraft does not use the Firebase CLI's sign-in, because that CLI gives no short-lived token.
Use the Google Cloud CLI sign-in or a service account key instead.

### What the desktop app finds on your computer

When you open **Add connection** in the desktop app, and at first run, FireCraft may show
**Found on this computer**:

- the Google Cloud CLI, with its application default sign-in (**Use the Google Cloud CLI
  found**);
- the service account key file that the `GOOGLE_APPLICATION_CREDENTIALS` environment variable
  names (**Use the key file found**).

To list them, FireCraft runs nothing and reads no file's contents: it only checks that the files
exist. Each is used only once you choose it and confirm it in the next step.

## Adding a connection

Whatever the method, adding ends the same way:

1. You choose the project. With a user's credential you can list the projects your account can
   reach, or type a project ID yourself, including a Google Cloud project that is not listed.
2. You give it a **Name** (leave it empty to use the project ID).
3. You choose its **Environment** tag. Nothing is preselected, and nothing is saved until you
   choose one. (An emulator connection is always Local, so this step is skipped for it.)
4. You may tick **Read-only: refuse every change to this project's data**.
5. You choose **Add and test** (or **Keep and test**, **Add and open**). FireCraft tests the
   connection, then saves it. If Google does not know the project for this credential, nothing
   is saved and FireCraft says so.

The connection then appears on **Home**, under **Projects**.

To add another project with a credential you already have, open the connection's menu on
**Home** and choose **Add another project**. The new connection uses the same credential and gets
its own tag.

## The environment tag

Every connection carries one tag: **Production**, **Staging**, **Development** or **Local**. The
tag is shown, as text with an icon and a colour, wherever the connection appears: on **Home**, in
the connection switcher and on its overview.

- **Production** is shown with a flame icon, in the danger colour. When you change a connection
  to Production, FireCraft says: "Saving marks it Production: its tag and colour warn wherever
  its data is shown."
- **Local** is the tag of emulator connections only. An emulator connection is always Local, and
  its tag cannot be changed. A real project cannot be tagged Local.

You can change the tag of a real project later, in the connection's settings.

## Read-only

A connection marked **Read-only** refuses every change to its project's data. FireCraft refuses
the change before anything is sent to Google.

Read-only is enforced by FireCraft, not by Google. With a Google sign-in, a Google Cloud CLI
sign-in or a pasted token, the credential itself still allows writing: anyone who uses it outside
FireCraft can still write. With a Google sign-in, what the account granted belongs to the account,
and every connection of the account shares it.

A single Firestore database can be marked too: choose **Mark as read-only** in its menu in the list
of databases, or on its tab. Taking the mark away asks first. A database that you opened by its ID,
because the project's list did not show it, is taken off the list again in the same menu; the
database itself is not touched.

A common use: duplicate a Production connection and mark the copy read-only, for looking without
the risk of changing anything. See [Organising connections](#organising-connections).

## Testing a connection

The test sends one small read-only request to each service and reports, per service, whether it
can be reached. The answers are used for nothing else: they are not shown and not kept.

- On **Home**, open the connection's menu and choose **Test connection**.
- On a connection's overview, choose **Test again**.

Opening a connection sends nothing to its project. A connection that has not been tested since
FireCraft started shows "Not tested in this session".

The overview's **Connection test** lists each service with one of these results:

| Result | What it means |
| --- | --- |
| **Reachable** | The service answered the test |
| **Listing works** | Realtime Database only: its instances can be listed. With a pasted token or a Google Cloud CLI token, whether the token can read their data is not known yet; it is not denied |
| **Refused** | Google refused the request. FireCraft says why: a missing permission, or an API that is not enabled |
| **Not granted** | Google sign-in only: the account did not grant FireCraft this service. The button "Grant access to" and the service's name, on the overview, asks Google for it |
| **Failed** | No usable answer: FireCraft names the kind of problem and its code |

When Google refuses a request, FireCraft names the missing permission or the API, the principal
(the account or service account), the smallest predefined role it knows that grants the
permission, the steps in the Google Cloud console, and a command you can copy. FireCraft never
runs that command for you.

The roles FireCraft names for the test's requests:

| Service | Permission the test needs | Role |
| --- | --- | --- |
| Cloud Firestore | `datastore.databases.list` | Cloud Datastore Viewer (`roles/datastore.viewer`) |
| Authentication | `firebaseauth.users.get` | Firebase Authentication Viewer (`roles/firebaseauth.viewer`) |
| Realtime Database | `firebasedatabase.instances.list` | Firebase Realtime Database Viewer (`roles/firebasedatabase.viewer`) |
| Cloud Storage | `firebasestorage.buckets.list` | Cloud Storage for Firebase Viewer (`roles/firebasestorage.viewer`, a Beta role) |

Firebase Viewer (`roles/firebase.viewer`) holds all four.

### The quota project

Requests made with a user's credentials (a Google sign-in, a Google Cloud CLI sign-in of a person,
or a pasted token) name a quota project: the Google Cloud project that Google counts them
against. It is the connection's own project unless you choose another in its settings. Your
account needs the permission `serviceusage.services.use` on that project, which the role Service
Usage Consumer (`roles/serviceusage.serviceUsageConsumer`) grants; Firebase Viewer does not hold
it. When Google refuses a request for that reason, FireCraft names the role. A Google sign-in
connection can also send no quota project: its settings offer **None: send no quota project**.

## When a connection needs attention

A connection that cannot be used shows its state on **Home**, in the switcher and on its overview,
with the reason and the next step. Its settings and tabs are kept.

There are three states:

- **Needs attention**: its credential stopped working.
- **Credential needed**: its credential is not on this device.
- **Unavailable**: this version, or this copy of FireCraft, cannot use it.

### Needs attention

The reason is one of these:

- Google no longer accepts it: it was revoked, deleted or disabled.
- Google refused it: the key was deleted, or this computer's clock is wrong.
- Google refused its token twice in a row.
- Google ended or refused its sign-in (Google sign-in).
- The Google Cloud CLI is not signed in, printed no token, is no longer where it was confirmed,
  changed since you confirmed it, or is signed in to another account; or the account of its token
  could not be confirmed.

The step depends on the method:

| Method | What to do |
| --- | --- |
| Service account key | Supply the key again, or a new key of the service account, with **Replace credential**. If the reason names the clock, check this computer's clock first |
| Pasted access token | **Paste token** with a new token |
| Google sign-in | **Sign in again**, from its menu or its overview. If Google refused the OAuth client, **Supply the client** first |
| Google Cloud CLI, not signed in or no token | Run `gcloud auth application-default login` in your own terminal, then test it again |
| Google Cloud CLI, moved or changed | **Confirm the location again**, from its overview |
| Google Cloud CLI, another account | Sign the Google Cloud CLI in to the connection's account again; the overview names both accounts |
| Emulators | Test it again once the emulators run |

### Credential needed

| Reason shown | What to do |
| --- | --- |
| A pasted token is kept only while FireCraft runs | **Paste token**, from its menu |
| Its credential was kept for the session only, and the session ended (web app) | Give it again with **Replace credential**, from its menu |
| Its Google sign-in is not on this device | Supply its OAuth client and sign in, with **Sign in**, from its menu or its overview |
| The Google Cloud CLI it runs is not confirmed on this device | Confirm the program's location, from its overview |
| Its credential is not on this device | Give it with **Replace credential**, from its menu |

### Unavailable

This version of FireCraft cannot use this kind of connection yet, or this copy cannot reach the
network, or its saved credential is of another kind than the connection. Its settings are kept.
In the last case, replace the credential from its menu.

When every connection needs attention, **Home** says "No connection can be used as it is". Open
one to test it again.

A connection whose project was not in the last list of projects its credential can reach is
marked **Not in the last project list**. The project may have been deleted, or the account may
have lost access. The connection is kept; remove it yourself if the project is gone for good.

## Changing a connection's settings

Open the connection's menu on **Home** and choose **Settings**, or choose **Connection settings**
on its overview. Then choose **Save**.

| Setting | What it is |
| --- | --- |
| **Name** | Shown on **Home**, in the switcher and on tabs |
| **Environment** | Its tag (see above) |
| **Read-only** | Refuse every change to this project's data |
| **Colour** | One of eight colours, shown beside the environment tag, never in its place |
| **Default database** | The Firestore database opened first; the project's first one is called `(default)` |
| **Quota project** | For user credentials: this connection's project, another project, or none |
| **Request concurrency** | How many requests it sends at once: 1 to 64 |
| **Automatic counts** | Count the documents of the first 50 collections when they are listed, and those of a query once it stays unchanged for a second. Each count is billed as at least one read, so this is off until you turn it on |
| **Notes** | Free text, for you |

The project and the hosts are fixed when a connection is created, so that its requests never go
anywhere else. To reach another project, add a connection for it.

## Organising connections

From a connection's menu on **Home**:

- **Duplicate** makes a copy that shares the original's credential.
- **Move up** and **Move down** change its place.
- **Move to group…** puts it in a group; **Remove from group** takes it out. Groups are one level
  deep, and a connection is in one group at most. A group's own menu has **Rename group** and
  **Remove group**; removing a group keeps its connections.

**Search projects** on **Home** matches a name, a project ID, a tag or an account.

The connection switcher (**Choose a connection**) can **Group by** **Your groups** or by
**Credential**, which shows the account or service account as the heading.

## Replacing a credential

You can give an existing connection a new credential, for example after rotating a key. Its
settings and tabs stay. The action is in the connection's menu and on its overview, and is named
for the kind of credential:

| Method | Action |
| --- | --- |
| Service account key | **Replace credential** |
| Pasted access token | **Paste token** (supplying the next token is not a replacement and asks nothing) |
| Google sign-in | **Sign in again**, **Sign in**, or **Supply the client** |
| Google Cloud CLI | **Confirm the location again** |

If the new credential belongs to another principal than the old one, or if either is not known,
FireCraft names both and asks before it replaces anything: **Replace the credential** or
**Cancel**. A service account key that no other connection uses is deleted when the new
credential is saved.

## Removing a connection or a credential

**Remove**, in the connection's menu, removes the connection and its settings from this device.
The confirmation, **Remove connection**, says what happens to its credential:

- a pasted token is discarded with it;
- a service account key is destroyed with it when no other connection uses it;
- a Google sign-in stays until you sign the account out;
- otherwise no credential is removed.

It also says how many changes made with the connection can no longer be undone, and that the copy of
the saved data kept while it was updated to a new version is deleted. The activity log keeps its
entries of the connection unless you choose to delete them too.

To remove a credential together with every connection that uses it, open a connection's menu:

- **Remove key and its connections** destroys the service account key on this device;
- **Remove token and its connections** discards a pasted token;
- **Sign out** removes a Google account (see [Google sign-in](google-sign-in.md)).

The confirmation lists the connections that go with it. None of this can be undone.

Removing a connection also deletes what FireCraft saved for it: its query history, known names, usage
history and undo snapshots, its open tabs, and its values in saved filters. While this version of
FireCraft does not read one of these kinds, or the activity log, as it is stored, it removes no
connection, because something of it would stay behind. It names the kind and asks nothing. A newer
version may read it; see [Clearing one kind](your-data.md#clearing-one-kind).

### What removing does, and does not do, at Google

Removing deletes FireCraft's copy only. It does not revoke anything at Google, except **Sign out**.
The overview of each connection, under **Credential**, says how to revoke its credential where it
was issued:

| Method | To end the credential at Google |
| --- | --- |
| Service account key | Delete the key from its service account in the Google Cloud console. Until then it stays valid |
| Google sign-in | **Sign out** asks Google to end the access. Otherwise remove FireCraft from the third-party access of your Google Account |
| Google Cloud CLI | Run `gcloud auth application-default revoke` in your own terminal. It ends the sign-in for every program that uses it, not only FireCraft |
| Pasted access token | It stops working by itself when it expires. To end it sooner, revoke the sign-in that issued it |
| Emulators | Nothing to revoke: FireCraft holds no credential for the emulators |

Requirements: CON-001, CON-002, CON-003, CON-023, CON-053, CON-054, CON-060, CON-061, CON-062,
CON-101, CON-103, CON-107, CON-108, CON-109, CON-112, CON-124, CON-126, SEC-050, SEC-051.
