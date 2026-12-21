# FireCraft user guide

This guide is for people who use Firebase and have just installed FireCraft or opened its web app.
Each page answers one question and stands on its own: open the page for the step you are at.

Names in bold are the names the screens show.

## What this version does

This version connects FireCraft to your Firebase projects and to the Firebase emulators. You can
add connections, see them on **Home**, test them, change their settings, and manage what FireCraft
keeps on your device. Browsing and editing the data of a project (collections, users, files and
databases) comes in a later version: today the workspace of an open project says so.

## The pages

| Page | Read it when you want to |
| --- | --- |
| [Connections](connections.md) | Choose how to connect, tag a connection, make it read-only, test it, fix one that needs attention, replace or remove its credential |
| [Google sign-in](google-sign-in.md) | Sign in with your Google account in the desktop app, with an OAuth client of your own |
| [Service account key](service-account-key.md) | Connect with a service account's key file |
| [Google Cloud CLI](google-cloud-cli.md) | Connect with the sign-in of the Google Cloud CLI (`gcloud`) on your computer |
| [Pasted access token](access-token.md) | Connect for about an hour with an access token you obtained yourself |
| [Emulators](emulators.md) | Connect to the Firebase emulators on your computer, or on another one |
| [Your data](your-data.md) | Know what FireCraft keeps on your device, clear it, erase it, export and import your settings |
| [Command line](command-line.md) | Run FireCraft's commands from a terminal or a script with `firecraft-cli` |
| [Hosting the web app yourself](self-hosting.md) | Serve the web app from your own address |

## Where to begin

The first time FireCraft starts, it shows **Welcome to FireCraft**. From there:

- **Connect to the emulators** is the risk-free way to try FireCraft: the emulators run on your
  computer with data of their own, so nothing you do can change a real project. See
  [Emulators](emulators.md).
- **Add project** connects a real project. See [Connections](connections.md) to choose a method.
- **Skip** (or Escape) goes to **Projects** on **Home**, which offers the same ways to begin.

Before you connect a real project, read the first section of [Connections](connections.md):
FireCraft acts with the IAM permissions of your credential in Google Cloud, and your Security
Rules do not apply to it.

Requirements: PRD-003, UX-165.
