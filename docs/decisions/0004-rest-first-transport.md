# ADR-0004 · REST first; gRPC only where REST cannot do the job

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

Google's services can be reached over REST with JSON or over gRPC. The official admin libraries are
not available for Rust in a form that also runs in the browser, and the browser build cannot open
raw gRPC connections.

The knowledge checks established that:

- every administrative operation FireCraft needs for its four core services exists in REST: Firestore documents,
  queries and aggregations (KC-030), Identity Toolkit user management (KC-050 to KC-055), the
  Realtime Database including streaming by server-sent events (KC-060 to KC-062), and the Cloud
  Storage JSON API (KC-070, KC-071);
- these endpoints, and the OAuth token endpoint, answer cross-origin requests from a browser
  (KC-003, KC-014, KC-016);
- the one thing REST cannot do is Firestore's real-time `Listen`, which exists only over gRPC or an
  undocumented browser transport (KC-032).

## Decision

Implement every service client against the **REST APIs**, through the single `HttpClient` port, so
that the same client code runs on desktop and in the browser. Do not depend on third-party Rust
SDKs for these services. Add **gRPC only for Firestore live updates, on desktop, in stage M7**; the
web build refreshes by polling.

## Consequences

- One transport, one place to enforce the egress allow list, TLS policy, retries and redaction.
- The web build has feature parity for everything except Firestore live updates.
- We own the request and response types. They are pinned by golden files and contract tests, which
  is more work than using an SDK and gives exact control over what is sent.
- JSON is larger and slower to parse than protocol buffers. Streaming parsers and virtualized views
  keep this within the performance budgets; it is measured in M2.
- Firestore live updates arrive in M7, and are never real-time on the web unless Google documents
  a browser transport. The gRPC client is a second transport on desktop: it gets the same egress
  allow list, TLS policy and redaction as the `HttpClient`, and its own deep security review.
- Reliance on undocumented cross-origin behavior of the token endpoint (KC-003) is guarded by a
  nightly canary (QA-053).

## Alternatives considered

- **gRPC everywhere on desktop, REST on the web.** Rejected: two client implementations to keep in
  step, for a speed gain the product does not need.
- **Community Rust SDKs for Firestore and Google Cloud.** Rejected: they target servers, pull in
  heavy native-only dependencies, do not compile for the browser, and would put code we have not
  reviewed between the user's credentials and the network.
- **A small proxy server to give the browser gRPC.** Rejected outright: FireCraft has no server.

## Revisions before acceptance

This record was changed in place while it was Proposed. Each change is listed here, so that the
owner accepts the record knowing what it first said.

- 2026-12-19: the record first added gRPC for Firestore live updates "on desktop, after 1.0", and
  said that the web build has feature parity "for everything in 1.0" and that live updates "are not
  in 1.0". After the owner decided that 1.0 reaches full parity with the five tools, in stages, the
  record was changed to add gRPC in stage M7, with the web build at parity for everything except
  Firestore live updates. The rule of the registry asks for a superseding record in such a case;
  none was written.
