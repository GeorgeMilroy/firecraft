# Pasted access token

You can connect by pasting an OAuth access token that you obtained yourself. It works in the
desktop app and in the web app, for about an hour, and FireCraft never saves it.

## When to use it

- In the web app, when your organisation does not allow service account keys.
- For a short piece of work, when you would rather not leave any credential on the device.

## What you need

- An OAuth access token for your Google account. For example, if you use the Google Cloud CLI,
  `gcloud auth application-default print-access-token` prints one for your Application Default
  Credentials (Google's reference:
  <https://docs.cloud.google.com/sdk/gcloud/reference/auth/application-default/print-access-token>).
  The field in FireCraft gives `gcloud auth print-access-token` as its example.
- The ID of the project.
- Permission to use the project as a quota project (see
  [The quota project](connections.md#the-quota-project)).

## The steps

1. On **Home**, choose **Add project**. In **Add connection**, choose **Use a pasted access
   token**.
2. Paste the token into **Access token**. It stays hidden, is kept in memory only, and is erased
   from the field once it is used.
3. Type the **Project ID**.
4. Optionally type a **Principal label (optional)**: it is shown in place of "Unknown (pasted
   token)". FireCraft does not check it.
5. Give the connection a **Name**, choose its **Environment** tag, and tick **Read-only** if you
   want.
6. Choose **Add and test**. FireCraft tests the connection, then saves it.

FireCraft refuses the token when nothing was pasted, when it is longer than an access token may
be, or when it does not have the form of an access token. Paste the token alone, without quotes or
other words.

## What FireCraft keeps

- The connection's settings are saved.
- The token is kept in memory only and never saved: not in the store, not in the logs, not in a
  settings export. FireCraft never sends it anywhere to inspect it; it sends it only to Google's
  services with your requests.
- FireCraft does not know whose token it is. When the connection is saved, its principal is shown
  as "Unknown (pasted token)", or as your label followed by "(pasted token, not checked)". On
  **Home** and in the switcher it is shown as "Account not known", or as your label followed by
  ", as you named it". When the switcher groups connections by credential, each pasted token is
  a group of its own, under that name.

Read-only is enforced by FireCraft alone with this method: the token itself still allows writing.

With a pasted token, the connection test reports the Realtime Database as **Listing works**:
whether the token can read the data is not known yet, and it is not denied.

## When the token runs out

A token lasts about an hour, and FireCraft never renews it. When Google stops accepting it, the
connection shows **Needs attention** and asks for the next token. Its settings and tabs are kept.

1. Obtain a new token as before.
2. Choose **Paste token** in the connection's menu or on its overview, and paste it.

After FireCraft restarts, or the web page is reloaded, the connection shows **Credential needed**:
paste a token again the same way.

## Ending it

- **Remove** in the connection's menu removes the connection; its token is discarded with it.
- **Remove token and its connections** discards the token with every connection that holds it in
  this session, for example a duplicate or another project you added with it.

The token stops working by itself when it expires. To end it sooner, revoke the sign-in that
issued it.

Requirements: CON-026, CON-027, CON-028, CON-029, CON-109.
