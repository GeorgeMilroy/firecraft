# ADR-0009 · Firebase Hosting for the reference web deployment

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-19 |
| Accepted | 2026-12-19, by the project owner: the choice of host (OD-4). What analytics the project uses is still open (OD-11) |

## Context

The web build is a static site: one page, a WebAssembly module and its loader. It keeps keys and
saved data in the browser under the origin it is served from, so that origin must serve nothing
else ([spec 003](../specs/003-security-privacy.md), threat T13). Spec set 0.1 left the host open and
asked the owner to choose (OD-4).

The owner chose Firebase Hosting, and asked for analytics with it.

What the knowledge checks established about the host:

- a site gets host names of its own, `SITE_ID.web.app` and `SITE_ID.firebaseapp.com`, and both
  serve the same files; a project can hold several sites (KC-097);
- response headers, including a content security policy, are set in a file kept in the repository
  (KC-098);
- Google serves scripts and sign-in helper pages under a reserved path on every site, and offers no
  way to turn them off (KC-099);
- the host records visitors' IP addresses, and request logs are available to the owner on request
  (KC-100);
- previews get separate host names (KC-101), deploys can come from continuous integration
  (KC-102), and the no-cost plan has a monthly transfer allowance after which the site is switched
  off (KC-103).

About analytics: Google Analytics needs a script from Google's servers on the page, and Google
tells developers not to send events from client code any other way (KC-105, KC-106).

## Decision

Serve the reference web deployment from a **Firebase Hosting site that carries the app and nothing
else**, in a Firebase project kept for FireCraft's own hosting. One host name is canonical; the app
refuses to keep data under any other. The policy headers live in the repository.

**The app carries no analytics.** What "with analytics" should mean is an open owner decision
(OD-11). Until it is answered, the specifications assume the form that keeps the product's promises:
use of the hosted app is counted from the host's request logs, which need no code in the page, and a
separate project site on an origin of its own may use Google Analytics with consent.

## Consequences

- The app has an origin of its own without the owner buying a domain. A custom domain can be
  connected later and made canonical.
- One site answers at two host names, which are two origins with separate storage. The app must
  recognize the canonical one ([REL-034](../specs/013-delivery.md)).
- Google's helper files exist on the app's origin. The content security policy therefore names the
  app's own script files instead of trusting the whole origin (SEC-070, KC-107), and the remaining
  risk is stated in spec 003, section 13.
- The owner becomes the operator of a site that processes visitors' IP addresses, and the privacy
  statement has to say so (SEC-093, REL-037).
- Heavy use can exhaust the no-cost plan's transfer allowance. Long cache lifetimes reduce the risk;
  the paid plan is the owner's call.
- Anyone can still host their own copy from the release archive on any static host (REL-033). The
  self-hosted copy has none of the host-specific properties above.
- Putting Google Analytics inside the app would require loading third-party code on the origin that
  holds users' credentials and relaxing the content security policy, and would end the promise that
  the app sends nothing about its users anywhere. If the owner decides for it under OD-11, that is a
  new decision record that supersedes the second paragraph of this decision and amends principle 1
  of [spec 001](../specs/001-product.md).

## Alternatives considered

- **GitHub Pages under a dedicated organization.** Also gives an origin of its own and keeps
  hosting next to the code. It cannot send response headers, so the security policy would live in
  the page, where it cannot forbid framing (KC-094). Not chosen by the owner.
- **A custom domain on any static host.** The cleanest origin, at the cost of buying and renewing a
  domain. Still possible later on top of this decision.
- **No hosted copy, archive only.** Safest, and leaves the web build to people willing to host it.
  Rejected because a web version that works without installing anything is one of the product's
  goals.
