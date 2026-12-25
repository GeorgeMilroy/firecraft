# Google sign-in

In the desktop app for Windows and macOS you can sign in with your Google account and add any of
the Firebase projects it can reach. You sign in once per account; the account then stays on
**Home** until you sign it out.

## What you need

- The desktop app. The web app does not offer Google sign-in yet: see
  [Why the web app does not offer it](#why-the-web-app-does-not-offer-it).
- Your Google account.
- An OAuth client of the type "Desktop app", which you create once, in a Google Cloud project
  that you control.

FireCraft ships no OAuth client of its own. Each user supplies one. Whoever controls the Google
Cloud project of a client controls the client, so use one from a project of your own. A consent
page that names FireCraft therefore shows a client that someone created.

## 1. Create the OAuth client (once)

Google documents two ways. Choose one.

### For your own account only: Personal mode

A client in Personal mode needs no review by Google and shows no warning, but only the Google
account that created it can sign in with it. Each further account needs a client of its own. The
choice of Personal mode is permanent.

1. Open the Personal mode onboarding page of the Google Cloud console:
   <https://console.cloud.google.com/auth/overview/personal>.
2. Select or create a project. Google proposes the name `personal-mode-app`.
3. Choose "Desktop app".
4. Accept the terms and choose "Continue".
5. Choose "Download JSON", and keep the file.

### For an app that other accounts may use

1. Open the "Clients" page of the Google Auth Platform:
   <https://console.developers.google.com/auth/clients>.
2. Create or select a project.
3. If the console asks you to, register the app: an app name, a user support e-mail address, the
   audience and a contact e-mail address.
4. Choose "Create client", then "Desktop app", give it a name, and choose "Create".
5. Download the client's JSON file at once.

A client of an app whose publishing status is "Testing" shows a warning before you consent, and
makes you sign in again every seven days.

### In both cases

- Download the file when the client is created. Google shows and offers the full client secret
  only then; afterwards the console shows its last four characters.
- The APIs FireCraft calls may have to be enabled in a project, in the API Library
  (<https://console.cloud.google.com/apis/library>): the Firebase Management API, which lists
  your projects, and the API of each service you choose. When Google refuses a request for that
  reason, FireCraft names the API and the project Google's answer names, and shows where to enable
  it.

**Add connection** shows the same advice, with buttons that open these pages in your browser.

## 2. Give the client to FireCraft

1. On **Home**, choose **Add project**.
2. In **Add connection**, choose **Sign in with a Google account**.
3. Give the client in one of three ways:
   - **Choose the client file**, or drop the file on the window;
   - paste the file's text into **Client file text** and choose **Use the pasted client file**;
   - or type the **Client ID** (it ends in `.apps.googleusercontent.com`) and the
     **Client secret**, and choose **Use this ID and secret**.
4. FireCraft shows the client ID in full. Check it, give the client a **Name of the client**, and
   choose **Save the client**.

If you drop a client file where FireCraft asks for a service account key, it goes to this step
too.

What FireCraft refuses, with the reason:

- a client of the type Web application: create a client of the type "Desktop app";
- a service account key: choose **Use a service account key** to add it as a key;
- a client without a secret;
- a file larger than a client file may be, nested too deep, or not JSON.

The secret field and the pasted text stay hidden and are erased once used. If you pasted the
file or the secret, it is still in the clipboard: choose **Clear the clipboard**. A clipboard
history that your system keeps may still hold it; clear it there.

The client is kept on this device, encrypted, until you remove it. If you save more than one
client, signing in asks which one to use.

## 3. Choose what to allow

FireCraft lists what it will ask Google for, each service with the name of its scope:

| Service | Scope | What it allows |
| --- | --- | --- |
| **Your Firebase projects** | `firebase.readonly` | Lists the Firebase projects the account can reach, and reads each one's name. It is always asked for |
| **Cloud Firestore** | `datastore` | Reads and writes the databases and documents of Cloud Firestore in the account's projects |
| **Authentication** | `firebase` | Reads and manages the users of Authentication, and the other Firebase settings of the account's projects |
| **Realtime Database instances** | `firebase.readonly` | Lists the Realtime Database instances of the account's projects, without their data |
| **Cloud Storage buckets** | `firebase` | Lists the Cloud Storage buckets linked to Firebase, without the files in them |

In this version only the connection test uses the services, so only the list of projects is
selected to begin with. A service you do not choose now can be granted later (see
[Granting a service later](#granting-a-service-later)).

What you grant belongs to the Google account, not to one connection: every connection of the
account shares it. A read-only connection is kept from writing by FireCraft, not by Google.

## 4. Sign in in your browser

1. Choose **Continue in your browser**. FireCraft opens Google's page in your usual browser. It
   never shows a sign-in page itself, and it sees neither your password nor that page.
2. Sign in there and choose what to allow. Google's page lets you refuse any of the scopes.
   FireCraft waits up to five minutes; **Stop waiting** cancels.
3. Back in FireCraft, it shows the address that signed in and the client's name, and asks
   "Keep this account in FireCraft?"
   - **Keep this account**: FireCraft keeps the account, and **Home** lists it under
     **Google accounts**.
   - **Don't keep**: nothing is kept. The access you granted stays listed in your Google Account
     until you remove it there.

Nothing is saved until you decide. These end the sign-in with nothing saved, and **Add
connection** says which happened:

- you did not allow access on Google's page;
- no answer came from the browser within five minutes;
- the browser could not be opened;
- Google refused the OAuth client: check its ID and secret in the console, then supply the
  client again;
- Google's answer had no refresh token. Google may be keeping an earlier grant to this client:
  remove FireCraft's access in your Google Account, then sign in again to get a new one.

## 5. Add the account's projects

On **Home**, under **Google accounts**, each account shows its address and the name of its
client.

1. Choose **Show projects**. FireCraft lists the Firebase projects the account can reach.
2. Choose the button beside a project, named "Add" and the project (such as "Add demo-project").
   Choose its **Environment** tag, and choose **Add and open**. FireCraft tests it first.
3. Repeat for each project you want. Each becomes a connection that uses the account's sign-in,
   with a tag of its own.

If your project is not listed, choose **Type a project ID**. **Refresh the project list** lists
the projects again; a connection whose project is no longer listed is marked, never removed.

If the account did not grant the list of its projects, FireCraft says so and offers
**Grant access**, or typing a project ID.

## Granting a service later

Google adds nothing to an earlier grant of a desktop app: to grant one more service, FireCraft asks
Google again for everything the account has granted, together with the new one.

- When a connection's test shows a service as **Not granted**, choose "Grant access to" and that
  service on the connection's overview.
- When the account did not grant the list of its projects, choose **Grant access** on the
  account, on **Home**.

Your browser opens Google's page again. Sign in with the same account and allow the service.
If you sign in as another account, FireCraft refuses it and names both.

## When Google ends the sign-in

Google can end a sign-in by itself: for example when you remove FireCraft's access in your Google
Account, when the sign-in goes unused for six months, when a client in "Testing" reaches its
seven days, or when your organisation requires you to sign in again. The account and its
connections then show **Needs attention**, with **Sign in again**. Sign in again as the same
account; the connections keep their settings and tabs.

If Google refused the client, or the client is no longer on this device, the account offers
**Supply the client**.

## Signing out

Removing a connection, even the last one of an account, does not sign the account out. Only
**Sign out** does. It is on the account, on **Home**, and in the menu of each of its connections.

**Sign out** does this:

1. FireCraft asks Google to end the account's access first. That ends every sign-in of this
   account with any client of the same Google Cloud project, on any device.
2. The account's sign-in is destroyed on this device, whatever Google answers, with every
   connection that uses it.

The confirmation names the connections that go with it, says how many changes can no longer be
undone and whether a copy of your data kept before an upgrade is deleted too, and says so when
Google had already ended the access (then nothing is sent to Google). If Google does not confirm
that the access ended, FireCraft says so: remove FireCraft's access by hand on the page of your
Google Account where third-party access is listed, <https://myaccount.google.com/permissions>.

Clearing the saved credentials, and **Erase all data**, delete Google sign-ins from this device
without asking Google to end them. The confirmation names the page above.

## Removing an OAuth client

When you sign in with a saved client, **Remove this client** removes it from this device; its
secret is destroyed. FireCraft refuses while an account uses the client: sign those accounts out
first, from **Home**.

## Why the web app does not offer it

A web page with no server of its own gets no way from Google to renew a sign-in: each new access
token needs you again. The web app will offer Google sign-in in a later release. Until then,
**Add connection** in the web app says that this method arrives in the web version later. In the
web app, use a service account key or a pasted access token.

## See also

- Google's own documentation for creating a Desktop app client:
  <https://developers.google.com/identity/protocols/oauth2/native-app>.
- [Connections](connections.md): testing, tags, read-only, removing.
- [Your data](your-data.md): where the sign-in is kept.

Requirements: CON-080, CON-105, CON-106, CON-129, CON-130, CON-131, CON-132, CON-133, CON-134,
CON-135.
