# Withdrawing a harmful release

Use this page when a published FireCraft release turns out to be harmful: it loses or damages
people's data, exposes a credential, has a security vulnerability, or fails in a way that people
cannot avoid. It says who decides, what to do, in which order, and what never to do (QA-112).

Read the whole page once before you start. Every step is done by hand on GitHub or in the Firebase
console; nothing here is automated yet.

## Who decides

The project's owner decides whether a release is withdrawn, and does every step below: only the
owner can edit a release, publish a security advisory and deploy the web app (REL-041). Anyone may
report a harmful release: through a private security report when it may be a vulnerability (see
[`SECURITY.md`](../../SECURITY.md)), otherwise through an issue.

When in doubt, withdraw. Marking a release as withdrawn deletes nothing and can be undone by
editing its page again.

## What is never done

- **Never delete a published release, its tag, or any of its files.** Its files must stay
  downloadable from its page, so that people can check what they installed and return to an
  earlier version (REL-053), and nobody may move or delete a version tag (REL-003).
- **Never replace a file of a release**, not even with a fixed build under the same name. A fix is
  always a new version with a new tag.
- **Never reuse the withdrawn version number.**
- **Never deploy to the web app anything but the web archive of a published release.**
- **Never describe a vulnerability in public before its advisory says what to do.** Until then,
  say only that the release is withdrawn and which version to use.

## The steps, in order

### 1. Write down what you know

In a private security advisory if the cause may be a vulnerability, otherwise in an issue, write:

- the version that is harmful, and since when it is published;
- what is wrong, who is affected (Windows, macOS, the web app, the CLI) and what it does to them;
- the **last good release**: the newest published release that does not have the problem;
- what a person who installed the harmful version should do now (for example: install the last
  good release over it; do not use **Erase all data**; revoke a key that may have been exposed).

To open a private advisory: on the repository's page, open **Security**, then **Advisories**, then
**New draft security advisory**. A draft advisory is seen only by the maintainers.

### 2. Mark the release page as withdrawn

On the repository's page, open **Releases**, find the harmful release and choose **Edit**.

1. Change the title to `FireCraft <version> (withdrawn)`.
2. Put this at the very top of the notes, above everything else, filled in:

   ```text
   > **This release is withdrawn. Do not install it.**
   >
   > Withdrawn on <date>: <one sentence on what is wrong, with no detail of a vulnerability>.
   > Use FireCraft <last good version> instead: <link to its release page>.
   > If you installed this version: <what to do now>.
   >
   > The files below stay available so that you can check what you installed. They are not safe
   > to use.
   ```

3. Leave every file attached. Do not change the tag.
4. If GitHub shows the withdrawn release as **Latest**, open the last good release, choose
   **Edit**, tick **Set as the latest release**, and save it without other changes.
5. Save the withdrawn release. Open its page as a visitor would (a private browser window) and
   check that the warning is the first thing it shows and that every file is still listed.

### 3. Put the last good release back on the web app

The reference web app must serve the last good release instead of the harmful one.

**Not possible yet.** No reference web deployment exists: the Firebase Hosting site is still to be
created by the owner (OA-3), and the `deploy-web` job of the `release` workflow is still to be
written (see the note `TO ADD` at the end of `.github/workflows/release.yml`). Until both exist
there is nothing to roll back; skip this step, and say in the release's evidence that it was
skipped and why.

Once the site exists:

1. Open the Firebase console, the project that holds FireCraft's site, then **Hosting**.
2. In the site's release history, find the release that served the last good version, and choose
   **Roll back** on it. Hosting then makes a new release that serves that earlier version. The
   Firebase command-line tool has no rollback command (KC-104).
3. Open the site in a private browser window, then **Settings**, **About**: the version shown is
   the last good release's. Reload once more to be sure that the old page is not cached.
4. If the release history no longer holds that version, deploy the web archive of the last good
   release instead, from its release page. When the `deploy-web` job is written, it should be able
   to do this from an earlier release's archive, and this step will name it.

People who host the web app themselves from the archive are not reached by this step: the release
page's warning and the advisory are what tell them.

### 4. Publish an advisory when the cause is a vulnerability

When the cause is a security vulnerability, publish the advisory from step 1 once the release page
is marked (step 2), even if no fixed release exists yet. Do not wait for the fix: the advisory is
how people learn that they must stop using the version.

1. In the draft advisory, fill in the affected versions (the harmful one, and any earlier one that
   has the same flaw), the severity, and what to do now: install the last good release, and any
   step of their own (such as revoking a key).
2. Under the patched versions, name none yet if no fix is released. Say what you can about the
   flaw without helping someone use it.
3. Publish the advisory. Link it from the warning on the release page (step 2).
4. When the fixed release is published, edit the advisory to name it as the patched version, and
   add the details then, as [`SECURITY.md`](../../SECURITY.md) describes.

When the cause is not a vulnerability, no advisory is published: the release page and an issue
are enough.

### 5. Tell people

Open an issue titled `FireCraft <version> is withdrawn`, with the same words as the release page's
warning and a link to it (and to the advisory, if any), and pin it to the repository's issue list.
Close it when a release that fixes the problem is published.

### 6. Release a fix

Make the fix and release it as a new version through the whole release process, with its
checklist. Its changelog entry and its notes say that it replaces the withdrawn version and what
was wrong. The withdrawn release keeps its warning and its files for good.

### 7. Keep a record

Write down what was done, with the dates and the links (the release page, the advisory, the issue,
the Hosting release), and keep it with the release's evidence under `docs/evidence/QA-112/`, as
the release checklist describes for its own records.
