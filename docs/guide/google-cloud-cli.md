# Google Cloud CLI sign-in

If you already use the Google Cloud CLI (`gcloud`), the desktop app can connect with its
application default sign-in. You create no new secret, and FireCraft keeps no credential of it:
it asks `gcloud` for an access token each time it needs one.

## When to use it

- You work in the desktop app on Windows or macOS.
- The Google Cloud CLI is installed on this computer and you sign in with it.

The web app cannot use it: a web page cannot start programs on your computer.

## What you need

- The Google Cloud CLI, installed.
- Its application default sign-in. If you have none, run this in your own terminal:

  ```text
  gcloud auth application-default login
  ```

  It creates the Application Default Credentials that FireCraft uses. Google documents them on
  its page about Application Default Credentials:
  <https://docs.cloud.google.com/docs/authentication/application-default-credentials>.
- For a person's account: permission to use the connection's project as a quota project (see
  [The quota project](connections.md#the-quota-project)).

## The steps

1. On **Home**, choose **Add project**. In **Add connection**, choose **Use the Google Cloud CLI
   sign-in**. If the app found the Google Cloud CLI already, you can instead choose **Use the
   Google Cloud CLI found** under **Found on this computer**.
2. FireCraft looks for the program, without running it: in the folders of your `PATH`, and on
   macOS also in the usual Homebrew folders and in `google-cloud-sdk/bin` in your home folder.
   It shows the full path of what it found. If the path is a link, it also shows the file that
   actually runs.
3. Check the path. Running the program lets it act with your Google account, so confirm only the
   program you installed. If FireCraft found another one, or none, type the full path in
   **Another location** and choose **Use this location**.
4. Choose **Run this program**. FireCraft runs it once to read its version and print a token, and
   runs nothing else.
5. FireCraft shows the account that the token belongs to, or says that it is a service account.
   If the account could not be learned, it is shown as Unknown until a later token names it.
6. Choose the project: **List the account's projects** and pick one, or type its **Project ID**.
7. Give the connection a **Name**, choose its **Environment** tag, tick **Read-only** if you want.
8. Choose **Keep and test**. FireCraft tests the connection, then saves it. **Decline** saves
   nothing and leaves the Google Cloud CLI's sign-in as it was.

### When the Google Cloud CLI is not ready

FireCraft never starts a sign-in for you. It shows the command to run in your own terminal, with
**Copy the command**:

| FireCraft says | Run in your terminal |
| --- | --- |
| The Google Cloud CLI was not found on this computer | Install it, then `gcloud auth application-default login` |
| The Google Cloud CLI is not signed in | `gcloud auth application-default login`, then start again |
| The Google Cloud CLI printed no token | The command FireCraft shows, then start again |

FireCraft refuses a location that is not a local file only you can change, and a program that is
not the Google Cloud CLI. It says so when a group of users other than you can change the program or
its folder.

## What FireCraft keeps

- The location of the program you confirmed, with what it checked about the file. It is kept on
  this device only: it is never in a settings export.
- Nothing that the Google Cloud CLI keeps. Tokens are held in memory only.

Each time `gcloud` prints a token, FireCraft asks Google's token-information service once when it
expires and which account it belongs to. The privacy statement lists this call.

## When something changes

- You updated or reinstalled the Google Cloud CLI: The program changed since you confirmed
  it, so FireCraft does not run it: the connection needs attention. Choose **Confirm the location
  again** on its overview, and confirm it only if you updated it yourself.
- The Google Cloud CLI is signed in to another account: FireCraft does not use a token of
  another account than the connection's. Its overview names both. Sign the Google Cloud CLI in
  to the connection's account again in your terminal.
- The account was unknown and a token now names one: The overview asks whether to use it as
  the connection's account: **Use this account**, or **Keep waiting**.
- The sign-in expired: The connection needs attention. Run
  `gcloud auth application-default login` again, then test the connection.

With a Google Cloud CLI token, the connection test reports the Realtime Database as **Listing
works**: whether the token can read the data is not known yet, and it is not denied.

Read-only is enforced by FireCraft alone with this method: the token itself still allows writing.

## Ending it

- **Remove** in the connection's menu removes the connection. The remembered location goes with
  the last connection that uses it.
- To end the sign-in itself, run `gcloud auth application-default revoke` in your own terminal.
  It ends the sign-in for every program that uses it, not only FireCraft.

Requirements: CON-020, CON-021, CON-022, CON-023, CON-024, CON-125, CON-126, SEC-010, SEC-126.
