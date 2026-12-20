# ADR-0007 · Service account, `gcloud`, pasted token, emulator and Google sign-in with the user's own client first; one-click sign-in later

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

An admin tool needs OAuth access tokens for the user's projects. There are several ways to get
them, and the knowledge checks changed what is practical:

- **Service account key.** Works on desktop and, because the token endpoint answers cross-origin
  requests (KC-003), in the browser too. The key is long-lived and powerful.
- **The user's existing `gcloud` sign-in.** The Google Cloud CLI can print a short-lived token for
  the signed-in account (KC-009). Nothing secret needs to be stored. Desktop only.
- **A token the user pastes.** The same short-lived token can be printed on any machine and pasted
  into FireCraft. Nothing is stored and nothing needs registering; it lasts about an hour. It works
  in the browser as well.
- **"Sign in with Google."** The most convenient, and the most constrained:
  - It needs an OAuth client registered in a Google Cloud project. For the scopes an admin tool
    needs, a client offered to the public must pass Google's verification; unverified, it shows a
    warning and stops at 100 users for the life of its project, and verification can take months
    (KC-006). Verification asks for a home page and a privacy policy on a verified domain, a
    demonstration video, and Google's own sign-in button (KC-379, KC-383), which PRD-041 does
    not allow.
  - Google's terms say that developer credentials, client IDs included, "may not be embedded in
    open source projects", and its policies forbid committing them to a public repository, while
    its own overview says that a desktop app's client is embedded in its source (KC-381). The
    hosting service blocks such a pair when it is pushed and reports it to Google (KC-382).
  - A client that a user creates for themselves is free of all of this. In Google's "Personal
    mode" it needs no review, shows no warning, and is not subject to the user cap or the
    seven-day expiry; it admits only the account that created it, so each further account needs a
    client of its own (KC-377).
  - On desktop the flow is sound: authorization code, PKCE, loopback redirect, refresh token, in
    the system browser (KC-004, KC-385). A desktop app's grant cannot be widened one scope at a
    time (KC-174), and revoking it ends the account's grants to the client's whole project
    (KC-388).
  - In a browser with no backend, the choices are a Google-hosted script that may not be bundled,
    or the legacy implicit flow; both give one-hour tokens with no refresh (KC-005). Loading a
    third-party script contradicts SEC-071.
- **The emulator.** No credential at all (KC-020).

Registering and verifying an OAuth client is an action only the project owner can take, in their
own Google Cloud account (OD-2).

## Decision

From M1, FireCraft connects by **service account key** (desktop and web), by the **`gcloud`
sign-in** (desktop), by a **temporary access token** that the user pastes (desktop and web), to
**emulators**, and on desktop by **Google sign-in with an OAuth client the user supplies**
([CON-080, CON-129](../specs/005-connections.md)): the user creates the client once, in a Google
Cloud project of their own, and FireCraft lists the projects of the account that signs in.

FireCraft ships no OAuth client of its own. **One-click sign-in**, with a client that FireCraft's
owner registers and Google verifies, is the owner's decision (OD-2) and ships only once that client
is verified (CON-082); its ID and secret are never committed. Google sign-in in the browser build
stays in M11 (CON-081).

## Consequences

- 1.0 does not wait on a verification process the project does not control.
- No shared OAuth client means no shared secret in the binary and no 100-user ceiling to hit.
- Desktop users who already use `gcloud` get a zero-setup, zero-stored-secret path, which the
  interface recommends over a service account key for people (SEC-013).
- People without `gcloud` can sign in with Google after creating an OAuth client, which is done
  once in Google's console and is more than one click. The other way is a service account
  key, which puts a long-lived and powerful secret in play. The vault design (ADR-0005) and the
  warnings exist for both.
- Google sign-in keeps a refresh token and a client secret in the vault, which the `gcloud` method
  does not need; the interface still recommends `gcloud` to people who have it (SEC-013).
- Google sign-in is built from Google's documentation and tested against stand-ins. The first
  sign-in with a real account is the owner's (OA-15).
- Web users have the service account key, kept for the session unless they set a passphrase
  (SEC-076, SEC-078), and the pasted token, which needs no key at all and suits organizations that
  do not allow service account keys. The web build says plainly that the desktop app is the safer
  place for production keys (SEC-074).
- A pasted token cannot be renewed by FireCraft. Long jobs on such a connection pause when the
  token stops working and continue when the user supplies the next one (CON-028).
- FireCraft never reuses another application's OAuth client, and never reads another tool's stored
  refresh token into its own storage (SEC-010).

## Alternatives considered

- **Ship a FireCraft OAuth client unverified.** Rejected: a warning screen on first contact and a
  hard stop at 100 users is not a foundation for a public tool, and the client would sit in a
  public repository against Google's terms (KC-381).
- **Wait with Google sign-in until a FireCraft client is verified.** Rejected on 2026-12-20: it
  ties the most asked-for way of connecting to a process the project does not control, when a
  client of the user's own works today.
- **Reuse the OAuth client of an existing CLI to refresh its stored token.** Rejected: it means
  acting as another application without its publisher's agreement. Asking the CLI itself for a
  token is the legitimate equivalent.
- **Self-signed service account tokens, skipping the token endpoint.** Documented only for some
  APIs and not for the Realtime Database (KC-002). Kept as a possible fallback, not the design.

## Revisions before acceptance

This record was changed in place while it was Proposed. Each change is listed here, so that the
owner accepts the record knowing what it first said.

- 2026-12-20: the record said that Google sign-in was "specified but not scheduled". The
  specification schedules it for M11 (CON-080 to CON-082), and the record now says so. The order in
  which its two forms arrive is unchanged.
- 2026-12-20: the owner asked for sign-in with a Google account that lists the account's Firebase
  projects. Desktop sign-in with a client the user supplies moved from M11 to M1, and the title
  and the decision changed with it; until then the title ended "Google sign-in later". The facts
  were checked again the same day (KC-004 to KC-006, KC-174, KC-175, KC-360 to KC-394): they
  added Google's "Personal mode", its terms on credentials in open source and its rule on the
  sign-in button to the context, and corrected what the record assumed about widening a grant.
  One-click sign-in and the browser build stay where they were.
