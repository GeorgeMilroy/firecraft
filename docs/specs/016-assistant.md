# 016 · Assistant

| | |
| --- | --- |
| Status | Outline |
| Version | 0.2 |
| Last updated | 2026-12-19 |

> **Rests on OD-12.** The assistant is included because 1.0 offers everything the compared tools
> offer (OD-9). Its form here, a model endpoint the user configures, local first, with every send
> shown before it leaves, is the default assumed under OD-12, which awaits the owner's answer
> (OA-10). If the owner declines, this specification is withdrawn.

## 1. Purpose

Several tools now let a person ask for a query in plain words, have code written or fixed, get a
schema or sample data suggested, or fill a vector field with embeddings. This document specifies
how FireCraft offers the same help without breaking its first principle: nothing leaves the device
unless the user sees it and sends it, and only to a model endpoint the user chose.

## 2. Scope

| Milestone | Delivers |
| --- | --- |
| M12 | Everything in this document |

Out of scope: a model shipped inside FireCraft or downloaded by it, a model catalog fetched from
anywhere other than the user's own endpoint, and any FireCraft service that relays requests.

## 3. Model endpoints

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-001 | The assistant MUST be off until the user adds a model endpoint. With no endpoint it makes no request and its features say how to add one. | M12 | U, UI |
| AST-002 | The user MUST be able to add an endpoint of one of these kinds: a local server on a loopback address speaking the OpenAI-compatible chat API (KC-191); a remote provider speaking that API; the Anthropic Messages API; or the Google Gemini API (KC-192). FireCraft MUST NOT ship any endpoint preconfigured. | M12 | U, UI |
| AST-003 | A local endpoint MUST keep everything on the device: requests go to loopback only, and the interface marks such an endpoint "On this device". | M12 | U, UI |
| AST-004 | A remote endpoint MUST be added explicitly, with its exact host shown and confirmed, and MUST be marked "Leaves this device" wherever it is chosen. Its host joins the egress allow list for the assistant's requests only, and no other part of the app may reach it (section 9). | M12 | U, UI, R |
| AST-005 | An endpoint's API key MUST be kept in the vault as a secret (SEC-001): never shown again, never in settings exports, settings sync or FireCraft files, and on the web only under a passphrase or for the session (SEC-076). | M12 | U, E |
| AST-006 | The model list MUST come from the endpoint's own list method when it has one, fetched only when the user asks, or be typed by the user. | M12 | C, UI |
| AST-007 | **Test endpoint** MUST send one fixed request that contains no project data, show the host it goes to before sending, and report success or the error category (ARC-050). | M12 | UI |
| AST-008 | The user MUST choose, per conversation, the endpoint and model, and MAY set separate defaults for chat, code and embeddings. | M12 | UI |

## 4. What leaves the device

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-020 | Nothing MUST be sent to a model endpoint except as the direct result of a user action. No feature sends in the background, on a timer, or when a view opens. | M12 | U, R |
| AST-021 | Before each send to a remote endpoint, FireCraft MUST show exactly what will leave: the destination host and model, the instructions, the conversation, every context item and tool result, and the size, with the option to remove any item. The send goes only when the user confirms it. | M12 | U, UI |
| AST-022 | The preview MUST offer to mask personal data before sending, using the masking of personal data (M10), and show the masked payload as it will be sent. | M12 | U, UI |
| AST-023 | For a local endpoint the preview MAY be turned off in Settings; it is on by default. For a remote endpoint it MUST NOT be possible to turn it off. | M12 | UI |
| AST-024 | Context the assistant adds from the current view (the connection, path, query, selected items, field names) MUST be listed as removable items in the preview, and MUST include document contents only when the user includes them. | M12 | UI |
| AST-025 | Each send MUST count against a per-conversation limit on the bytes and items of project data it carries, shown in the preview; raising the limit is a deliberate setting. | M12 | U, UI |
| AST-026 | The privacy statement (SEC-093) MUST describe the assistant: what it can send, to which endpoint, and when. | M12 | R |

## 5. Tools and safety

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-040 | The tools the assistant may call MUST be registered commands (ARC-030), described to the model by their JSON Schema (ARC-035). No tool exists outside the registry. | M12 | U |
| AST-041 | Read tools and write tools MUST be switchable separately, per conversation. Read tools MUST start on and write tools off. | M12 | UI |
| AST-042 | The user MUST choose which connections and services a conversation may read. The model cannot widen that scope. | M12 | U, UI |
| AST-043 | The engine MUST refuse every `write` and `destructive` tool call on a Production connection, whatever the conversation's settings. | M12 | U, E |
| AST-044 | Every `write` or `destructive` tool call MUST go through the safety policy (SEC-050 to SEC-059, SEC-110, SEC-111) with an explicit confirmation that shows the exact change, states that the assistant proposed it, and cannot be approved in advance or remembered. The activity log records the change as proposed by the assistant. | M12 | U, E, UI |
| AST-045 | No tool MUST be able to send data anywhere: tools reach only the connection's own Google endpoints through their commands, and no tool may export to a file, open a URL, write to the clipboard, or change settings, connections, endpoints or the assistant's own scope. A command declared `interactive_only` (ARC-039) is never offered as a tool, so the assistant can neither change what protects the user nor obtain a credential (SEC-116). | M12 | U, R |
| AST-046 | Data read from a project MUST be treated as untrusted input to the model. It is passed as labeled data, never as instructions; and because labeling cannot stop a model from following text hidden in data, the controls that matter are structural: writes need the user's confirmation (AST-044), the scope is fixed by the user (AST-042), and no tool can send data out (AST-045). | M12 | R, U |
| AST-047 | Each turn MUST be bounded in the number of tool calls and in the reads they issue; reaching a bound stops the turn and asks the user. Tool reads are counted by the cost meter (PRD-016). | M12 | U, UI |
| AST-048 | Model output MUST be rendered as inert text (SEC-030). Code, queries and data the assistant proposes MUST be shown for the user to apply; nothing the model returns is run or written by itself. | M12 | U, UI |

## 6. Features

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-060 | A **chat** panel (shortcut in spec 006, section 10) MUST know the current view (connection, service, path, query, selection), offered as removable context (AST-024), and MUST show its answers as cards: text, JSON, a query, results, sample documents, a chart, and a question back to the user. | M12 | UI |
| AST-061 | **Plain-language query**: the user MUST be able to describe a query in words and receive a query for the current service, shown in the query builder for review before it runs. | M12 | UI, E |
| AST-062 | **Explain**: the user MUST be able to ask for an explanation of a query, a query plan (spec 007's explain) or an error shown by FireCraft. | M12 | UI |
| AST-063 | **Scripts**: the user MUST be able to have a script written, or a failing script or selected lines fixed (spec 014). Proposed changes MUST be shown as a diff (UX-114) and applied as one undoable edit in the editor. | M12 | UI |
| AST-064 | **Schema**: the user MUST be able to ask for a schema to be suggested from sampled documents, or for an improvement to an existing schema, shown for review in the schema tools of Firestore analysis. | M12 | UI |
| AST-065 | **Sample data**: the user MUST be able to have sample documents generated to a schema or a description, for review before any write, including as literal input to a pipeline query. | M12 | UI |
| AST-066 | **Indexes**: the user MUST be able to ask for index suggestions for a query or a set of queries, shown beside the index review of spec 007 and created only through its commands. | M12 | UI |
| AST-067 | **Naming**: the user MUST be able to ask for a name for a saved query, a saved job or a dashboard, when saving it. | M12 | UI |
| AST-068 | **Charts**: the user MUST be able to ask for a chart of a result, receiving a chart definition for the chart component (DSH-060) that they can apply, change or add to a dashboard. | M12 | UI |
| AST-069 | **Structure sampling**: when a feature needs the shape of the data, the assistant MUST sample within a read budget the user sees and can change (default at most 10 documents per collection and 2,000 reads in all), and MUST send only field names and types unless the user includes values. | M12 | U, UI |

## 7. Embeddings

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-080 | The user MUST be able to turn text into a query vector for vector search (Firestore analysis), with the endpoint, model and dimensions shown, through the same preview as AST-021. | M12 | UI |
| AST-081 | **Fill a vector field**: the user MUST be able to compute embeddings of a source field for the documents of a query and write them to a target field as vector values, as a job (JOB) with a plan, a preview of the first items and a resumable checkpoint. Dimensions MUST be validated against the limit of 2,048 (KC-034) before anything is sent. | M12 | C, E |
| AST-082 | Before a fill starts, one confirmation MUST show the number of documents, the source field, a sample of the text that will leave, the endpoint and the estimated size; the job then sends in batches without asking again. | M12 | UI |
| AST-083 | A fill MUST be treated as a user action, not as an assistant tool call: it follows the ordinary safety policy for its effect (a `write`, or `destructive` when it overwrites existing values), including Production confirmations (SEC-052). | M12 | U, E |

## 8. History and logs

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-090 | Conversations MUST be kept in the local store, encrypted like every record (LOC-010), in a record family of their own. Keeping them MUST be switchable off, retention MUST default to 30 days, and the user MUST be able to delete one conversation or all. | M12 | U, UI |
| AST-091 | Every request sent to a model endpoint MUST be recorded in a **request log**: time, endpoint host, model, sizes, the confirmation that allowed it, and the exact payload. The log opens by the shortcut in spec 006, section 10, follows the retention of AST-090, and can be cleared. | M12 | U, UI |
| AST-092 | Every tool call MUST appear in the conversation with its command, parameters and outcome. | M12 | UI |
| AST-093 | Conversations and the request log MUST NOT appear in diagnostics, settings exports, settings sync or FireCraft files. | M12 | U |

## 9. Egress and platforms

Model endpoints are hosts outside the allow list of SEC-020, which exists so that data reaches only
Google endpoints for the user's own projects. The assistant needs a narrow exception.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-100 | The `HttpClient` MUST allow a user-added model host only for requests issued by the assistant's own port, so that no other command can reach it. Adding a host is shown, confirmed and listed in Settings, like an emulator host (CON-035). | M12 | U, R |
| AST-101 | Where a platform cannot reach an endpoint kind, the assistant MUST say so and why (ARC-022), and the platform capability matrix MUST list the difference. | M12 | W, UI |
| AST-102 | The CLI MUST offer the assistant's commands; a send MUST require a flag that confirms it, and a dry-run MUST print the exact payload instead of sending. | M12 | E |

| Capability | Desktop | Web | Cause |
| --- | --- | --- | --- |
| Local endpoint on loopback | Yes | Only if the local server allows the web app's origin (KC-191) | Browsers apply cross-origin rules to loopback calls |
| Remote endpoint the user adds | Yes | Not in the reference web deployment; a self-hosted build may add hosts to its policy (ASQ-1) | The web build's Content Security Policy is fixed when it is built (SEC-070) |
| API key saved | Vault | Under a passphrase, or for the session (SEC-076) | No OS keychain in the browser |

## 10. Commands

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| AST-110 | The commands below MUST be registered (ARC-030). Commands marked `external` send data to a model endpoint, with the effect of that name defined in spec 002, section 6. | M12 | U |

| Command | Effect | Runs as | Confirm |
| --- | --- | --- | --- |
| `assistant.endpoints.list` / `assistant.endpoints.save` | local | call | none |
| `assistant.endpoints.delete` | local | call | required |
| `assistant.endpoints.test` | external | call | the send preview |
| `assistant.models.list` | external | call | the send preview |
| `assistant.send` | external | call | the send preview (AST-021) |
| `assistant.conversations.list` / `assistant.conversations.get` | local | call | none |
| `assistant.conversations.delete` | local | call | required |
| `assistant.log.list` | local | call | none |
| `assistant.log.clear` | local | call | required |
| `assistant.embeddings.create` | external | call | the send preview |
| `assistant.embeddings.fill` | external and `write` or `destructive` | job | AST-082 and the safety policy |

## 11. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| ASQ-1 | The web build's Content Security Policy fixes the hosts it can reach (SEC-070), so a remote endpoint added at run time cannot be reached from the web. Default assumed: the reference web deployment supports local endpoints only, and a self-hosted build may add provider hosts to its own policy. Still open: whether the reference deployment should instead name a fixed list of provider hosts, widening its policy for every user, and which providers accept direct browser calls at all (KC-192). | M12 |
| ASQ-2 | Should Vertex AI in the user's own Google Cloud project, reached with the connection's own credential, be an endpoint kind? It keeps data in the user's project but adds a regional Google host to the allow list. | M12 |
| ASQ-3 | Which wire protocols are enough? The OpenAI-compatible API covers most local servers and many providers; Anthropic and Gemini have their own (KC-191, KC-192). | M12 |
| ASQ-4 | How is the cost of a send in tokens estimated and shown without a tokenizer per model? | M12 |
