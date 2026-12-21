# Privacy

FireCraft runs on your device. It has no server of its own, no account, no telemetry, no
analytics and no crash reporting. This page lists everything that leaves your device: what, to
which host, and when.

The list is enforced, not promised. Every request FireCraft makes passes one check that refuses
any host not named here before a name is looked up or a connection is opened, and a test fails
when this page and that check disagree.

## What FireCraft sends

All of it goes straight from your device to Google over HTTPS. Nothing passes through a server
of FireCraft's, in the desktop app or in the web app.

| Host | What is sent | When |
| --- | --- | --- |
| `oauth2.googleapis.com` | With a service account key: a request for an access token, signed with the key. The key itself never leaves your device. | When you add or test a connection, and when a connection you use needs a new token |
| `oauth2.googleapis.com` | With a Google sign-in: the exchange of the code your browser brought back, later renewals of the access token, and the revocation when you sign out | When you sign in, while you use a connection of that account, and when you sign out |
| `oauth2.googleapis.com` | With a `gcloud` connection only: one token-information call for each token that your `gcloud` printed, to learn when it expires and which account it belongs to | When that connection needs a token |
| `firebase.googleapis.com` | Your access token and a request for the list of projects it can reach | When you list an account's projects, and in the connection test |
| `firestore.googleapis.com`, `identitytoolkit.googleapis.com`, `firebasedatabase.googleapis.com`, `firebasestorage.googleapis.com` | Your access token and one small read-only request per service | In the connection test, which runs when you add a connection and when you ask for it |
| `storage.googleapis.com`, `*.firebaseio.com`, `*.firebasedatabase.app` | Nothing in this version. These hosts are admitted for the Cloud Storage and Realtime Database screens, which later versions add | — |
| This machine (`127.0.0.1`, `::1`, `localhost`) | Requests to the Firebase emulators, carrying the emulators' own fixed admin token and never a credential of yours | In the desktop app once at start, to find running emulators, unless you turn **Find emulators at start** off; and when you look for, add, test or use an emulator |
| An emulator host you added (desktop app only) | The same requests as to an emulator on this machine, over plain HTTP unless you gave an `https` address. The app marks such a connection as not encrypted | Only after you add that host yourself |

A token you paste is used only as you would expect: it is sent to the Google services above with
your requests, and never anywhere else to inspect it.

This version does not check for new releases. When that arrives it will be off until you turn it
on, and it will be one request to `api.github.com` that carries nothing about you.

## What FireCraft opens in your browser

FireCraft never shows a sign-in page itself. To sign in with a Google account it opens Google's
page in your own browser. FireCraft sees neither your password nor that page. The address it
opens names the OAuth client you created, the access asked for, and an address on this machine
(`127.0.0.1`) where your browser returns with a one-time code.

Links in the app, such as the Google Cloud console page where an API is turned on or the page of
your Google Account where access is removed, also open in your browser, and only when you
choose them.

## What your system may send by itself

- To check a certificate, your operating system may ask the certificate's issuer whether it was
  revoked. That request is the system's own and carries nothing from FireCraft.
- Your system looks up the names of the hosts above with whatever DNS service it is set to use.

## What stays on your device

Your credentials, connections, settings and logs are kept on your device and encrypted. In the
desktop app the key that protects them is held by your operating-system account (Windows
Credential Manager, the macOS keychain). In the web app, what is saved is kept in your browser's
storage for the site, and credentials are held only until you close or reload the tab.

Logs record a request's method, host, path template, status, duration and sizes: never a token,
a key, or data read from a project. A crash leaves a note on your device and sends nothing.

**Settings → Data → Erase all data** removes all of it. It does not revoke a Google sign-in at
Google; the confirmation names the page of your Google Account where you do that.

## The hosted web app

The web app is a set of static files. Once it has loaded, it talks only to the hosts listed
above, from your browser. Its page sets no cookie and loads no script, font or image from
another site, and its content security policy admits connections only to its own origin, the
hosts above and this machine.

Whoever serves those files sees what every web host sees. The reference deployment is served by
Firebase Hosting, which uses the IP addresses of incoming requests to detect abuse and to
analyse usage, and keeps them for a few months.

Hosting can also keep a log of each request: the address requested, the status, the sizes, the
referrer, the browser's user agent, the IP address and the country and city derived from it,
for 30 days by default. That log is **not turned on** for the reference deployment. Should that
change, this page will say so first, with how long entries are kept and who can read them.

If you would rather not rely on any host, use the desktop app, or serve the files of a release
yourself.

## Changes

This statement changes with the app. Each release's notes say when a host, a request or a
stored item was added, and the specification behind this page is
[`docs/specs/003-security-privacy.md`](docs/specs/003-security-privacy.md).
