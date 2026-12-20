# ADR-0007 · Service account, `gcloud`, pasted token and emulator first; Google sign-in later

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
    needs, an app must pass Google's verification before public use; unverified, it shows a
    warning and stops at 100 users for the life of the client, and verification can take months
    (KC-006).
  - On desktop the flow is sound: authorization code, PKCE, loopback redirect, refresh token
    (KC-004).
  - In a browser with no backend, the choices are a Google-hosted script that may not be bundled,
    or the legacy implicit flow; both give one-hour tokens with no refresh (KC-005). Loading a
    third-party script contradicts SEC-071.
- **The emulator.** No credential at all (KC-020).

Registering and verifying an OAuth client is an action only the project owner can take, in their
own Google Cloud account (OD-2).

## Decision

For 1.0, FireCraft connects by **service account key** (desktop and web), by the **`gcloud`
sign-in** (desktop), by a **temporary access token** that the user pastes (desktop and web), and to
**emulators**. Google sign-in is specified ([CON-080 to
CON-082](../specs/005-connections.md)) and scheduled for M11, after 1.0's other methods. It comes first as
"bring your own OAuth client", which needs no verification by the project, and as a one-click
option only once a FireCraft-owned client has been verified.

## Consequences

- 1.0 does not wait on a verification process the project does not control.
- No shared OAuth client means no shared secret in the binary and no 100-user ceiling to hit.
- Desktop users who already use `gcloud` get a zero-setup, zero-stored-secret path, which the
  interface recommends over a service account key for people (SEC-013).
- People without `gcloud` must create a service account key, which is more setup than one click
  and puts a long-lived secret in play. The vault design (ADR-0005) and the warnings exist for
  this.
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
  hard stop at 100 users is not a foundation for a public tool.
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
