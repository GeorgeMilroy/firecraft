# Hosting the FireCraft web app yourself

FireCraft's web app is a set of static files: a page, a script, a WebAssembly module and an icon.
Any web server or hosting service that can serve files over HTTPS can serve it. This guide says
how, from the web archive that each release publishes.

Why you might: a copy you host yourself, from an archive you checked first, is the one way to know
which code runs in your browser. The page cannot prove that itself: what **About** shows under
**Where this page came from** comes from the same server as the page, and an altered copy could
show anything there (SEC-073).

## What you need

- The release's web archive, `FireCraft-<version>-web.zip`, and the release's `SHA256SUMS`, both
  from the release page on GitHub.
- A host that serves files over HTTPS, at the root of an address of its own. The app must be the
  only thing that address serves: every page of an address can read what the app keeps in the
  browser there, so never put FireCraft in a folder of a site that has other pages.
- Ideally, a host that lets you set the response headers it sends (see step 4).

## 1. Check the archive

Download the archive and `SHA256SUMS` into one folder, then compute the archive's SHA-256:

- Windows (PowerShell): `Get-FileHash .\FireCraft-<version>-web.zip -Algorithm SHA256`
- macOS: `shasum -a 256 FireCraft-<version>-web.zip`
- Linux: `sha256sum --check --ignore-missing SHA256SUMS`

Compare the result with the line of `SHA256SUMS` that names the archive. If they differ, do not use
the archive: download it again, and report it if it still differs.

A matching checksum shows that you have the complete file this release lists. It is not a
signature: whoever could replace the release's files could replace `SHA256SUMS` too.

## 2. Unpack it

The archive holds one folder:

| Path | What it is |
| --- | --- |
| `site/` | The files to serve: `index.html`, `app-<hash>.js`, `app-<hash>_bg.wasm`, `icon-<hash>.png` |
| `headers/_headers` | The response headers, in a form several hosts read |
| `headers/firebase.json` | The same headers, for Firebase Hosting |
| `headers/README.txt` | What each header is for |
| `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `THIRD-PARTY-LICENSES.txt` | The licenses; they are not served |

The `<hash>` in a file's name is taken from its contents, so a changed file has another name.

## 3. Put the files on the host

Copy the files of `site/`, and nothing else, to the root of your address, so that the page is at
`https://<your address>/` and `https://<your address>/index.html`. The folder is flat: there are no
subfolders. Do not add other files, scripts or analytics to it: the page's security policy refuses
any script that is not the release's.

The host must send each file with its media type (the `Content-Type` header):

| Files ending in | Media type |
| --- | --- |
| `.html` | `text/html; charset=utf-8` |
| `.js` | `text/javascript` |
| `.wasm` | `application/wasm` (required: the browser compiles the module while it downloads only with this type) |
| `.png` | `image/png` |
| `.txt` (only `canonical-origin.txt`, step 5) | `text/plain; charset=utf-8` |

## 4. Send the headers

The page declares its own security policy, but a policy written in a page cannot forbid other sites
from framing it, and must admit every script of its address. The same policy sent as a header can
do both, so send these headers if your host lets you.

The archive's samples are made for the placeholder address `https://firecraft.example`. Replace it,
everywhere it appears in `headers/_headers` (or `headers/firebase.json`), with your address exactly
as the browser's address bar shows it: `https://` and the host name, a `:port` only if it is not
443, no `/` at the end. If you leave the placeholder, the browser refuses the script and the app
does not start: it fails safe.

For **every path**, send:

```text
Content-Security-Policy: <the policy of headers/_headers, with your address>
X-Frame-Options: DENY
Cross-Origin-Opener-Policy: same-origin
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
Strict-Transport-Security: max-age=31536000
```

The policy changes with every release, because it names the release's files by their hashed names
and the hashes of the page's two small scripts. Always copy it from the archive of the release you
serve; never write it by hand and never reuse an older one. Leave out `Strict-Transport-Security` if
your host sends it already.

For **the page** (`/` and `/index.html`) also send:

```text
Cache-Control: no-cache
```

so that a browser asks the host again before it uses a stored copy, and never starts an old page
that names files you have removed.

For **the three hashed files** (`app-<hash>.js`, `app-<hash>_bg.wasm`, `icon-<hash>.png`) also send:

```text
Cache-Control: public, max-age=31536000, immutable
```

which is safe because a changed file gets a new name. And for the `.wasm` file:

```text
Content-Type: application/wasm
```

Give each path each header once only. Some hosts, when two of their rules match one path and set
the same header, join the two values with a comma, which makes a header no rule wrote. The samples
are written so that no path gets a header twice.

Hosts that read a file named `_headers` at the site's root (Cloudflare Pages and Netlify, for
example) can use `headers/_headers` as it is, once your address is in it: copy it next to
`index.html`. On Firebase Hosting, use `headers/firebase.json`, whose `public` folder is `site`.

If your host cannot send headers at all, the app still runs under the policy in its page, with two
limits: another site can show it inside a frame, and any other script that your address serves
could run in it. Serve nothing else at that address.

## 5. One address, or several: `canonical-origin.txt`

Each address (each host name and port) has storage of its own in the browser. If your host serves
the same files at more than one address, for example two host names, the app opened at one does
not see what it saved at the other.

To prevent that, choose the one address the app should be used from, and put a file named
`canonical-origin.txt` next to `index.html`, holding that address on one line:

```text
https://firecraft.example
```

The app asks its own address for this file when it starts, before it opens anything:

- opened at the address the file names, it works as usual;
- opened at any other address, it keeps nothing there and sends you to the named one.

Opened over plain `http://`, the app does not ask for the file, keeps nothing and sends you
nowhere, even if you told your browser to trust the address. This computer, as `http://localhost`
or `http://127.0.0.1` with any port, is the exception: there the app asks, and keeps data if your
browser treats the address as secure. A name such as `http://app.localhost` does not count as this
computer. So have your host send visitors from `http://` to `https://` itself.

What an earlier version saved at such an address stays in your browser and is not opened any more.
Open the app at `http://localhost` with the same port, or over `https://`, and add your connections
again there. Remove the old data in the browser's settings for that site.

Write the address exactly as above: `https://`, a host name (not an IP address), lower case, a
`:port` only if it is not 443, nothing after it. Write the file when you first deploy, again
whenever you choose another address, and keep it when you deploy a new release (it is not part of
the archive). If your host serves the app at one address only, you do not need the file.

With a copy of the FireCraft repository, `cargo xtask package hosting --origin <your address>
--archive FireCraft-<version>-web.zip` writes the site, `canonical-origin.txt` and a
`firebase.json` for that address into `target/package/work/hosting/`, and refuses an address the
app would not read.

What the app makes of the answer for `/canonical-origin.txt`:

| The host answers | The app |
| --- | --- |
| The file, with the address of this page | Works as usual |
| The file, with another address | Keeps nothing here, and sends you there |
| "Not found" (404 or 410) | Takes its own address as the main one, as without the file |
| A page (`text/html`) in place of the file | The same: takes its own address as the main one |
| Anything else: an error (such as 403 or 500), a redirect, no answer, or text that is not an address of the form above | Keeps nothing at all, and sends you nowhere |

So a host set up to answer every unknown path with the page is fine: the app sees a page where the
file would be and treats its own address as the main one. But a file that the app cannot read
makes it keep nothing: no connections or settings are saved until the file is fixed. Never put the
file behind a login, a redirect or a rewrite, and serve it as plain text.

## 6. Check what you serve

1. Open your address. FireCraft starts on **Home**.
2. Open **Settings**, then **About**. **Served from** is your address, and **Build hash** is the
   start of the commit that the release's tag points at (shown on the release page).
3. In the browser's developer tools, on the **Network** tab, reload and select the page: its
   response headers are those of step 4. Select the `.wasm` file: its type is
   `application/wasm`. The **Console** shows no security policy error.
4. If you wrote `canonical-origin.txt`, open it in the browser: it shows your address. Then open
   the app at one of your other addresses: it sends you to the named one, or does not start (the
   header policy names the files on the main address only, so the browser refuses the script
   elsewhere).

## Updating to a new release

Check the new archive as in step 1. Replace all the files of `site/` with the new release's in one
deploy, together with its headers (the policy changes), and keep `canonical-origin.txt`. Remove the
old release's files: an address should serve only the newest release, so that an old version with a
known flaw cannot run against your data. What the app saved in your browser stays, because the
address is the same.

## What your host sees

Like any web host, yours receives the address of every visitor's computer and the files it asks
for. The app sends nothing to the host beyond asking for its own files and for
`canonical-origin.txt`, except where it was opened over plain `http://` at any address but
`localhost` or a loopback address: there it does not ask for that file. Your connections and
credentials stay in your browser, and the app talks to Google's services and your emulators
directly. See [PRIVACY.md](../../PRIVACY.md) for everything FireCraft sends.
