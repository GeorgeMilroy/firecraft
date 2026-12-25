# Service account key

A service account key file lets FireCraft act as that service account. It works in the desktop
app and in the web app.

## When to use it

Use a key when the other methods do not fit: for example in the web app, or for a project where
you work as a service account rather than as yourself.

A key is long-lived and powerful: whoever holds the file can act as the service account until the
key is deleted. Give the account the least-privileged role it needs. Where you can, use the
Google Cloud CLI sign-in, a Google account or a temporary access token instead. See
[Connections](connections.md#choosing-a-way-to-connect).

## What you need

- A JSON key file of a service account, which you create in the Google Cloud console.
- The roles the service account needs on the project. FireCraft acts with them, and your Security
  Rules do not apply to it. The connection test names a role when one is missing: see
  [Testing a connection](connections.md#testing-a-connection).

## 1. Create the key

**Add connection** says, at this step:

> To create a key: open Service accounts in the Google Cloud console and choose the project;
> choose a service account, or create one with the least-privileged role it needs; under Keys,
> choose Add key, then Create new key, as JSON. Then bring the file here.

Beside it, **Open in your browser** opens the console's service accounts page, and **Copy the
address** copies its address. Google's own instructions are on its page about creating and
deleting service account keys: <https://docs.cloud.google.com/iam/docs/keys-create-delete>.

## 2. Add the connection

1. On **Home**, choose **Add project**.
2. In **Add connection**, choose **Use a service account key**.
3. Give the key in one of three ways:
   - **Choose a key file**;
   - drop the file on the window;
   - paste its text into **Key file text** and choose **Use the pasted key**. What you paste stays
     hidden and is erased once the key is used.
4. FireCraft reads the key and shows **Project in the key** and **Service account**. Nothing is
   saved yet.
5. **Project ID**: leave it empty to use the project named in the key, or type another project
   that the service account can reach.
6. Give the connection a **Name** (or leave it empty for the project ID), choose its
   **Environment** tag, and tick **Read-only** if you only want to look.
7. Choose **Add and test**. FireCraft tests the connection to each service, then saves it.

If you pasted the key, it is still in the clipboard, and in its history where your system keeps
one. Choose **Clear the clipboard**. A clipboard history that your system keeps may still hold the
key: clear it there.

### A key that the desktop app found

If the environment variable `GOOGLE_APPLICATION_CREDENTIALS` names a key file, the desktop app
offers it under **Found on this computer**: choose **Use the key file found**. FireCraft has not
read it yet; it reads it when you choose **Read this key file**.

### Why a key file is refused

FireCraft names one reason, and the line and column where there is one. It never quotes the file.

- It is larger than 65,536 bytes (64 KiB), the most a key file may be.
- It nests deeper than 16 levels.
- It is not JSON, or an object in it names a member twice.
- Its field `type` is not `service_account`, so it is not a service account key. If it is an
  OAuth client file, the desktop app takes it to [Google sign-in](google-sign-in.md).
- Its field `project_id`, `client_email` or `private_key` is missing, empty or not text.
- Its field `private_key` is not an RSA private key of 2,048 to 8,192 bits in PKCS #8 PEM form.

## What FireCraft keeps

- In the desktop app, FireCraft keeps the key itself, encrypted, in its store on your device.
  It keeps no reference to the file and never reads it again. The file is not changed or
  deleted: delete it, or keep it where only you can read it.
- In the web app, the key is kept for this session only, as a key that the page's script
  cannot read. After the page is reloaded, the connection asks for it again: give it with
  **Replace credential**. To keep it, tick **Save on this device**: see
  [Credentials last for the session](your-data.md#credentials-last-for-the-session).
- FireCraft signs a request for an access token with the key and sends it to Google. The key itself
  never leaves your device. Access tokens are kept in memory only.

The key serves every connection you add with it: choose **Add another project** in a connection's
menu to reach another project with the same service account.

## Replacing the key

After you rotate a key, open the connection's menu and choose **Replace credential**, then give
the new key. The connection keeps its settings. If the new key belongs to another service account,
FireCraft names both and asks first. The old key is deleted from this device when no other
connection uses it. In the web app that includes a key saved in the browser: the new one is kept for
the session until you choose **Save on this device** on the connection's overview.

## Ending it

- **Remove** in a connection's menu removes that connection. The key is destroyed with the last
  connection that uses it.
- **Remove key and its connections** destroys the key on this device with every connection that
  uses it, in one confirmed action.

Neither revokes the key at Google. To revoke it, delete the key from its service account in the
Google Cloud console. Until then it stays valid for anyone who has a copy of the file.

Requirements: CON-010, CON-012, CON-014, CON-054, CON-100, CON-101, CON-109, SEC-013, SEC-033,
SEC-076.
