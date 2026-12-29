# 012 · Quality engineering

| | |
| --- | --- |
| Status | Approved |
| Version | 0.2 |
| Last updated | 2026-12-27 |

## 1. Purpose

FireCraft holds production credentials and changes production data. A defect can cost a user their
data, so quality is built into how every change is made, not inspected at the end. This document
defines the gates each change passes, the test strategy, where the checks run, and what "done"
means.

## 2. Principles

1. **Specs are the oracle.** A test proves a numbered requirement. A change with no requirement
   behind it is either a spec change first or not needed.
2. **Evidence, not assertion.** Every gate leaves a record with the change: what was checked,
   how, and the result. "Looks fine" is not a result.
3. **Real behavior over mocks.** Remote behavior is tested against the Firebase Local Emulator
   Suite, and the differences between emulator and production are tracked.
4. **Fast feedback, then deep checks.** Minutes for a change; hours for fuzzing,
   live-API and mutation runs.
5. **Honest reporting.** A check that did not run is reported as not run. A test is never weakened
   to make a check pass.
6. **The same gates for everyone.** Gates may be carried out by people or by automated tools. Either
   way the evidence is recorded, and every change gets a review that is independent of its author,
   at the time QA-101 sets.

**While there is one maintainer**, that maintainer's changes are pushed directly to `main` instead
of arriving by pull request
([ADR-0016](../decisions/0016-direct-pushes-with-recorded-reviews-while-there-is-one-maintainer.md)).
A change is then the commits pushed together. Its commit messages hold what its author would write
in a pull request, and a [review record](../reviews/README.md) holds its review. The requirements
below that differ in that case say so; the table of section 3 describes a pull request. Changes
from anyone else still arrive by pull request, and the arrangement ends when a second maintainer
joins, or earlier if the owner asks.

## 3. The gates at a glance

| # | Gate | Question it answers | When | Blocks merge |
| --- | --- | --- | --- | --- |
| 1 | **Knowledge check** | Is everything we assume about the outside world actually true? | Before design; at review | Yes |
| 2 | **Cross-PR analysis** | Does this change collide with, duplicate or silently depend on other work? | Before review; again before merge | Yes |
| 3 | **Functional validation** | Does the real application do what the requirement says, including when things go wrong? | Before review | Yes |
| 4 | **Security review** | Does this change keep every promise in the security spec? | Every PR; deep review on triggers | Yes |
| 5 | **End-to-end testing** | Do whole user journeys work through the shipped interfaces against real services? | Every PR; every platform at release | Yes |
| + | **Automated test suites** | Unit, property, contract, UI, accessibility, performance, fuzz, mutation, migration | `cargo xtask ci`, and by hand what section 10 names | Yes, per section 9 |

## 4. Gate 1: knowledge check

A specification built on a wrong assumption produces correct code for the wrong behavior. The
knowledge check makes assumptions explicit and verified. Its record is the
[knowledge register](../research/knowledge-register.md).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-010 | Every fact about an external system that a specification or change relies on (an endpoint, a limit, an error, a platform behavior, a library guarantee) MUST have an entry in the knowledge register with its status, a primary source where one exists, and the date checked. Code MUST rely only on entries whose status is Verified or Observed. A specification MAY cite an entry that is Inferred or Open; the entry then names the milestone by which it must be settled (QA-013). The change lists the entries it relies on: in its pull request, or, while there is one maintainer, in its commit messages (ADR-0016). | M0 | R, U |
| QA-011 | An entry with status Observed (true by experiment, not by documentation) MUST be guarded by an automated test that fails if the behavior changes, where a test can observe it. Where none can, as for a fact about a library's ecosystem or another project, the entry MUST be checked again at the start of each milestone that depends on it. | M0 | R, U |
| QA-012 | `cargo xtask kc` MUST report entries that are Inferred, Open or older than 180 days, with the requirements that cite them. It fails when a requirement due in a completed milestone (QA-037) cites an entry that is not Verified or Observed, or when an entry carries a status other than the five the register defines. | M0 | U |
| QA-013 | At the start of each milestone, every open question marked "Knowledge check needed" in the specifications due in that milestone, and every Inferred or Open register entry that the milestone's requirements cite, MUST be resolved into a Verified or Observed entry before the requirements that depend on it are implemented. | M0 | R |
| QA-014 | When implementation shows that a register entry is wrong, the entry MUST be corrected first and marked Contradicted with the date, and every specification citing it MUST be reviewed in the same change: one pull request, or, while there is one maintainer, commits pushed together (ADR-0016). | M0 | R |
| QA-015 | Before starting a change, its author MUST record the specification sections read, the requirement IDs addressed, and the result of searching issues, pull requests and recent commits for the same work: in the pull request, or, while there is one maintainer, in the commit messages of the change (ADR-0016). | M0 | R |
| QA-016 | A knowledge check by experiment MUST use synthetic data and no real credentials wherever the fact can be established without them, and MUST record the method so that it can be repeated. | M0 | R |

## 5. Gate 2: cross-PR analysis

Changes are reviewed one at a time but they land together. This gate looks sideways.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-020 | Before review and again before merge, each pull request MUST be compared with every open pull request and every commit merged to `main` since its branch point. While there is one maintainer (ADR-0016), a change pushed directly is compared before it is pushed, and again at its review, with every open pull request, every other change not yet pushed, and every commit that reached `main` since it began. Either comparison is for: the same files or symbols; the same requirement IDs; the same commands, store schemas, tokens or translation keys; dependency changes; and behavior the other change relies on. The findings go in the pull request, or in the review record of a change pushed directly (QA-101). | M0 | R |
| QA-021 | `cargo xtask cross-pr` MUST do the mechanical part: list the open pull requests to `main` that touch the same crates and files as the current branch, read through the host's API or from a file; detect collisions in the registries (QA-022), failing when another open pull request appends an identifier that this one appends; and print a report, which the maintainer reads before merging a pull request. An error or a rate limit of the API is reported as not run, never as an empty report. | M1 | U |
| QA-022 | Identifiers that two changes could claim at once MUST be allocated where a collision shows up in Git instead of in production. Command IDs and store schema versions live in append-only registry files, `registries/commands.txt` and `registries/store-schemas.txt`, one identifier per line, checked against the merge base. Requirement IDs, register IDs and decision-record numbers are allocated in the documents themselves, where `cargo xtask specs` rejects duplicates (QA-036). | M0 | U |
| QA-023 | When two open changes alter the same behavior, their order MUST be decided explicitly. An open change is an open pull request, or, while there is one maintainer, work not yet pushed to `main` (ADR-0016). The later one is rebased and its functional validation repeated. | M0 | R |
| QA-024 | A pull request MUST be merged only when its checks have passed on the result of merging it with the current `main`. While there is one maintainer (ADR-0016), a change MUST be pushed directly only when the full local gate, `cargo xtask ci`, has passed on the exact commit that is pushed. A check that could not run, because a tool, a report or the Git history is missing, fails the gate. Two proofs may be missing, and the gate names them with the reason as "not proven here": the contract tests that change the machine (`keychain`), which never run on a maintainer's own machine unasked, and the web smoke tests where no WebDriver is installed. Requirements of a completed milestone that wait only for these stay unverified in the trace matrix, and the gate names them in the same way. No other machine repeats the checks after the push (ADR-0020), so a commit of `main` on which the gate is found to fail MUST be repaired before any other change is pushed. | M0 | R |
| QA-025 | A change that departs from a decision record MUST come with a new decision record that supersedes it. | M0 | R |
| QA-026 | At the end of each milestone an integration review MUST read the milestone's merged changes together, looking for what no single review could see: duplicated helpers, diverging patterns, dead code, inconsistent wording. Findings become issues. | M1 | R |

## 6. Gate 3: functional validation, and traceability

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-030 | Every test MUST name the requirement IDs it proves, using the `covers` marker that the `testkit` crate provides. `cargo xtask trace` reads the markers, joins them with the test results and builds the matrix from requirement to tests to result. It fails when a requirement due in a completed milestone (QA-037) lacks a passing test of each kind its Verify column names. A requirement with a passing test of every kind is not judged, and does not count as verified, while another of its tests waits for a report that is absent. While there is one maintainer, it also refuses to complete a milestone while a commit made since the previous one is covered by no review record (QA-101, ADR-0016). Requirements verified by review (R) or manual script (M) need an evidence record instead (QA-038). | M0 | U |
| QA-031 | For each requirement a change implements (a pull request, or, while there is one maintainer, commits pushed together, ADR-0016), its author MUST show the behavior on the real application or CLI against the emulators: a command transcript, or for interface changes the snapshot images of the change in both themes. | M1 | R |
| QA-032 | Functional validation MUST cover the failure paths the requirement implies: permission denied, offline, conflict, invalid input, cancellation, and a read-only or Production connection where the safety policy applies. | M1 | R, E |
| QA-033 | Each acceptance scenario in a specification MUST exist as an end-to-end test that carries the scenario's name. A check lists each scenario that is not due yet, or that a test of another kind plays (a browser test for a scenario of the web app), with the reason, and fails when such a scenario gains a test of its name, so that the list cannot outlive its reasons. | M1 | U |
| QA-034 | Validation MUST run on a built artifact for at least one tier-1 platform per pull request, and on every tier-1 platform at each milestone's exit. | M1 | M |
| QA-035 | Each milestone MUST end with an exploratory session against a written charter, on every tier-1 platform. Findings become issues before the milestone closes. | M1 | M |
| QA-036 | `cargo xtask specs` MUST check the specifications themselves: unique and well-formed requirement IDs, a milestone and a Verify code on every requirement, working links between documents, that every cited requirement, register entry and decision record exists, and that every line written as a table row stands in a table that GitHub draws: under a header row and a separator line with as many cells as the header. | M0 | U |
| QA-037 | Which milestones are completed MUST be recorded in `docs/specs/milestones.toml`, changed only by the pull request that closes a milestone, or, while there is one maintainer, by the commit that closes it (REL-007, ADR-0016). The tools take "due" and "completed" from that file and from nowhere else. | M0 | U |
| QA-038 | A requirement verified by review (R) or by manual script (M) MUST have a dated evidence record at `docs/evidence/<requirement ID>/<date>.md`, or `docs/evidence/<requirement ID>/<date>-<n>.md` (n from 2) for a further check on the same day, stating the version or commit examined, the method, the result and who carried it out. `cargo xtask trace` takes the newest record as the requirement's result, and refuses a record whose content differs from the commit that added it. | M0 | U |
| QA-039 | `cargo xtask parity` MUST check the [parity matrix](../research/parity-matrix.md): every row cites requirements that exist or carries a recorded owner decision, and no cited requirement is left at `Later`. It reports, for each stage, how many rows are verified. The gate runs it with the specification checks (QA-036). | M0 | U |

## 7. Gate 4: security review

The controls are defined in [Security and privacy](003-security-privacy.md). This gate is how they
are kept.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-040 | Every change MUST answer the security checklist in the pull request template: in its pull request, or, while there is one maintainer, in its review record (QA-101, ADR-0016). | M0 | R |
| QA-041 | A change that meets a trigger in SEC-101 MUST receive a deep security review that is independent of its author in the sense of QA-101, recording the threats considered, the tests added, and whether the threat model needs updating. Changes that received this review without a second person are listed for the outside review of SEC-102. | M0 | R |
| QA-042 | The local gate, `cargo xtask ci`, MUST run before every push and on every pull request before it is merged: dependency advisories, licenses and sources (SEC-080), with an advisory database fetched for that run, failing when it cannot be fetched; secret scanning (SEC-086); static analysis (SEC-088); and the tests that prove the egress allow list (SEC-020) and log redaction (SEC-040). | M0 | U |
| QA-043 | Every fixed vulnerability MUST gain a regression test that fails without the fix. | M0 | R |
| QA-044 | Before each release, the whole difference since the previous release MUST be reviewed against the threat model, and the result recorded in the release checklist. A release does not ship with an open high or critical finding. | M1 | R |
| QA-045 | Fuzz targets for every parser of external input (SEC-061) MUST run nightly. A crash or hang is filed as a security issue. **Unmet since 2026-12-27:** nothing runs them every night ([ADR-0020](../decisions/0020-no-github-actions.md)). They can be run by hand, and the ordinary tests run the same harnesses over the saved inputs. | M1 | P, U, R |
| QA-046 | The end-to-end suite MUST fail if any request leaves for a host outside the allow list, as shown by the egress record that test builds write (SEC-090, QA-057). | M1 | U, E, C |

## 8. Gate 5: end-to-end testing

End-to-end tests drive the shipped interfaces (the CLI binary, the real interface, the web build)
against real services running locally. They run on test builds, which differ from release builds
only by the test-kit feature (QA-057); the packaged release artifacts are checked separately
(QA-054).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-050 | End-to-end tests MUST run against the Firebase Local Emulator Suite, started by the test harness with a `demo-` project ID and no real credential. The emulator version is pinned and changed by pull request. The harness MUST start the CLI in an environment built from an allow list, with its home, configuration, cache and temporary directories inside the suite's own directory, so that no token, proxy setting, endpoint override or stored credential of the person running the tests reaches it. The home directory of the Java emulators is set inside the suite's directory as well, because Java does not take it from the environment (KC-229). It MUST NOT download: before starting it checks that every emulator file the pinned CLI needs is present with the size and SHA-256 of the pinned CLI's own list, and it fails if the CLI starts a download (SEC-081). | M1 | U, C |
| QA-051 | Every command MUST have at least one end-to-end test through the CLI binary. Every command that can have a `write` or `destructive` effect MUST also have a test that the safety policy stops it where it should. | M1 | E |
| QA-052 | From M2, every acceptance scenario of a specification due in M2 or later that involves the interface MUST be driven through the real interface and the real engine, with the desktop HTTP adapter and the emulators of QA-050 and the stand-ins of QA-057, headlessly, acting and asserting through the accessibility tree. The test kit provides that harness, beside the interface tests' fake of the emulators, which stays for the interface tests of QA-065. A scenario of the web app is played by a browser test instead (QA-033). | M2 | UI, E |
| QA-053 | The web build MUST be smoke-tested on every pull request in a headless browser: it starts, logs no errors, keeps its Content Security Policy, connects to an emulator and runs the connection test. From the milestone that delivers each service, the smoke test also completes one read and one write for that service. The smoke tests run inside `cargo xtask ci` in the browser the machine offers, and MUST be run once more in Firefox and in Safari on macOS; a test that a browser cannot carry out is named there as not applicable, never as passed. A nightly canary MUST additionally probe every allow-listed Google host, including the token endpoint, with credential-free cross-origin preflight requests, guarding KC-003 and KC-014. **Unmet since 2026-12-27:** nothing runs the smoke tests in Firefox or Safari, and nothing runs the canary every night ([ADR-0020](../decisions/0020-no-github-actions.md)); `cargo xtask wasm smoke --browser` and `cargo xtask canary` do so by hand. | M1 | W, U, R |
| QA-054 | Packaged artifacts MUST be smoke-tested on Windows and macOS: install or unpack, start with `--self-test`, which checks the renderer, the store, a keychain round trip and a loopback request, confirms that the test-kit feature is absent (ARC-091), and exits with status zero. The store and keychain checks run only on a machine made for the run, which asks for them (`FIRECRAFT_SELF_TEST_SYSTEM`), from each packaged artifact and in the gate's desktop row; on any other machine the self-test reports them as not asked, so that it never touches a developer's keychain. A failed check ends the self-test with exit code 16 before the window opens. The renderer check, which exists from M0 (PRD-002), passes only when the frame read back holds the test's marker and the app's own drawing: at least a tenth of the frame in the theme's canvas colour and at least 32 other colours, each farther than the dithering tolerance from the canvas colour and from one another; the verdict logs both counts (`canvas_permille`, `colours_off_canvas`). The keychain round trip writes, reads and deletes an item of its own under the account `self-test/v1` of the release service (SEC-002); it never reads or writes `device-key/v1`, and the store the self-test checks is a temporary one that it removes. On macOS, after the self-test on a runner, `package verify dmg` deletes the self-test's item and fails if a self-test that passed had left one. A test build's self-test, run with every Google host routed to a closed port, ends at its first check and sends nothing beyond its own loopback request. **Unmet since 2026-12-27:** no such machine exists, and nothing makes or tests the packages regularly ([ADR-0020](../decisions/0020-no-github-actions.md)). | M1 | E, U, R |
| QA-055 | End-to-end tests MUST be hermetic and safe to run in parallel: each uses its own project ID and leaves nothing behind. Stopping MUST end only processes the harness started, identified by something the operating system maintains: a job object on Windows; on macOS and Linux the process ID together with its start time, for processes descended from the CLI. A process whose identity cannot be confirmed is reported and never ended. When the CLI exits before the suite is ready, the processes it started are still stopped: on macOS and Linux the harness records the tree at every look, while a child can still be traced to the CLI. A start is tried again, on other ports, only when the CLI reports that a port was taken. That nothing is left MUST be proven by a check that shares no code with the harness. | M1 | U, C |
| QA-056 | The emulator and its runtime are test tooling only. They MUST NOT become dependencies of the application (ARC-001). | M0 | R |
| QA-057 | The `testkit` crate MUST provide stand-ins, on loopback, for the Google endpoints that no emulator offers: the token endpoint, project listing, and recorded error responses for permission, quota and disabled-API failures. For M1 the stand-ins MUST include successful probe answers for the Firestore database listing, the Identity Toolkit `accounts:batchGet`, the linked-bucket listing and the database-instance listing; 401 answers; the `invalid_grant` variants and `disabled_client`; the token-information answer; for Google sign-in (CON-080) the authorization page's redirect with a code, with a refusal and with no answer at all, the exchange of the code, the renewal with its refusals, and the revocation answering both ways (KC-360, KC-366 to KC-368, KC-389), with a stand-in browser, which is an `Opener` that shows the address to the stand-in authorization page (in process, or, in a test build of the CLI, by fetching it from the stand-in of the token endpoint's host) and delivers its redirect to the listener, or sends nothing, another `state` or a silent connection first, as a test asks, and with the five-minute wait driven by the test's clock; and a stand-in `gcloud` program that prints recorded outputs and exit statuses. A compile-time `testkit` feature of the HTTP adapter redirects those hosts to the stand-ins, writes an egress record of every request, redirected or not (its method, its host, and the names, never the values, of the headers the caller set and of its query parameters; the adapter's own fixed headers are not listed), and fails a request whose record cannot be written; the engine's own `testkit` feature registers a no-op `write` command for testing the safety policy. The web build's requests are made and recorded by the browser: the web smoke test fails on a request to another origin (SEC-071), and the browser tests answer Google's endpoints inside the page, through a `fetch` that the probe replaces. A loopback CONNECT proxy joins the stand-ins in M2, with the proxy feature. From M2 the crate also provides a small Firestore in memory for the tests of what reads and changes documents without an emulator: it answers and applies commits as the emulator was seen to, and a commit that is not well formed changes nothing and is refused. In a build with this feature the CLI opens Google's sign-in page in the stand-in browser, which fetches the page from the stand-in of the token endpoint's host and acts as the user as the variable `FIRECRAFT_TEST_SIGN_IN` says, and the variable `FIRECRAFT_TEST_WAIT_LIMIT_MS` makes a longer wait pass in that many milliseconds, and not before the stand-in browser has done all the test asks of it, or has given up, while the clock moves on to the wait's end. The contract and end-to-end tests that reach Google's endpoints or their stand-ins run on builds with this feature; the keychain contract tests and the desktop self-test, which reach neither, run without it (the self-test on the release binary, PRD-002); release builds MUST NOT include it or name either variable (ARC-091). Every recorded response cites the register entry it was taken from, which exists and is not Open, unless the response is a placeholder that says so in what it prints. | M1 | U, R, C |
| QA-058 | The emulator harness of QA-050 MUST be proven on Windows and macOS during M0, by starting the pinned emulators, completing one request and stopping them, so that no feature work waits on it. The gate proves it on Windows. **Unmet since 2026-12-27:** no machine proves it on macOS ([ADR-0020](../decisions/0020-no-github-actions.md)). | M0 | C, R |

## 9. The rest of the test strategy

| Layer | What it proves | Where it runs |
| --- | --- | --- |
| Unit | Logic in `model` to `engine`, using fakes; no network, no sleeping | Every PR |
| Property | Invariants over generated inputs: codecs, paths, query validation, batching, backoff, and that no outside input makes the code panic (ARC-004). Each states a rule written independently of the code it tests, and the same commit runs the same cases (QA-074) | Every PR |
| Golden files | The exact bytes of requests and file formats | Every PR |
| Contract | Each client method against the emulator: accepted, parsed, errors mapped | Every PR |
| Live contract | The same contracts against a real test project, to catch emulator drift | Nightly |
| Interface | Every screen and state through the accessibility tree, plus image snapshots | Every PR |
| Accessibility | Names and roles, contrast, keyboard reachability | Every PR |
| End-to-end | Whole journeys (section 8) | Every PR |
| Web smoke | Section 8 | Every run of the gate; other browsers and the canary by hand |
| Benchmark | The budgets in ARC-060 to ARC-067 | `main`; before release |
| Fuzz | Parsers of external input | Nightly |
| Mutation | Whether the tests would notice a bug | Weekly |
| Migration | Every released store version opens in the current build | Every PR |

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-060 | Unit tests MUST be deterministic: no network, no real clock, no sleeping, no shared state. They use the fakes of ARC-020. | M0 | U |
| QA-061 | Property tests MUST cover at least, each from the milestone in which its subject is due: the encryption envelope, path parsing and formatting, and the single token renewal and retry of CON-052 (M1); retry and backoff bounds, with the backoff itself (ARC-052), Typed JSON round trips (JOB-040) and query validation against documented limits (M2); and batch sizing (JOB-031, M3). The paths of M1 are the store's keys, the emulator addresses and the location of the Google Cloud CLI; the paths of documents and other resources follow with M2. | M1 | P |
| QA-062 | The serialized form of every request and file format MUST be pinned by golden files. A change to a golden file is called out in the pull request. | M2 | U |
| QA-063 | Every client method MUST have a contract test covering success, pagination and each mapped error category: against the emulator for what the emulator can produce, and against the test kit's recorded responses (QA-057) for what it cannot, such as permission, quota and disabled-API errors. | M2 | C |
| QA-064 | Once the owner provides a dedicated test project (OD-5), the contract tests MUST also run nightly against it, on `main` only, with credentials that never reach code from a fork. Until then, known differences between emulator and production are tracked in the knowledge register as risks. Where such a run takes place is open while nothing runs on GitHub (ADR-0020). | M7 | C |
| QA-065 | Every screen and component state MUST have an interface test and image snapshots in both themes at the four widths of UX-046, at the default density. The component gallery (UX-082) covers both densities. Where the project's own code draws the pictures, tests MUST show that it draws what the toolkit asked for: text and marks whole, and curves and shadows close to those of a real renderer. A snapshot may change only with before-and-after images in the pull request. | M0 | UI, U |
| QA-066 | Accessibility MUST be tested automatically on every screen: the tree walk of UX-120, the contrast test of UX-064, and a keyboard traversal that reaches every control and can leave every overlay. | M0 | UI |
| QA-067 | Benchmarks for ARC-060 to ARC-067 MUST run on `main` on a fixed class of runner, and before each release on the reference machines. Exceeding a budget fails the run. A regression of more than 10% against the recorded baseline that stays within its budget raises a warning, which is answered in an issue. The reference machine is named, with its hardware, in the evidence record of the first measurement on it (QA-038); until one is available, a release records the runner's figures as such and says that they are not the reference machine's. No runner exists since 2026-12-27 (ADR-0020), so until a class of machine is named here the benchmarks run on the reference machines only. | M2 | B |
| QA-068 | Mutation testing MUST run weekly on `model`, `auth`, `store` and the safety policy, with a tool that a decision record names before the first run. Every mutant that survives in the safety policy, the codecs or the cryptographic envelope MUST, before the next release, be killed by a test or recorded as equivalent, with the reason, in the [test ledger](../quality/test-ledger.md). Nothing runs weekly by itself since 2026-12-27 (ADR-0020); how the run is started is decided with the tool. | M2 | U, R |
| QA-069 | Line and branch coverage MUST be measured on every commit of `main` with cargo-llvm-cov (ADR-0015) and reported for each area of the table in `cargo xtask coverage`. Layers L0 to L4 hold at least 85% of lines; the safety policy, the codecs (the modules that turn outside bytes into values and back, which that table names), `auth` and the encryption envelope hold at least 95% of branches. A drop of more than one point against the recorded baseline needs a reason stated in the baseline, which also records which floors fail the run. Branch figures are reported as not measured while the report holds no branch counts (KC-413). A coverage profile that cannot be read, or is empty, fails the run, which gives no figure: what a lost profile counted is not known, so no figure without it is judged or recorded. The run says how many are empty and names them; those that cannot be read the tool's own lines name. Coverage is a floor, never the goal. **Unmet since 2026-12-27:** nothing measures it on every commit ([ADR-0020](../decisions/0020-no-github-actions.md)); `cargo xtask coverage` does so by hand. | M1 | U, R |
| QA-070 | A test that fails and then passes without a change is a defect. It MUST be quarantined within one working day in the list of quarantined tests of the [test ledger](../quality/test-ledger.md), with an issue, and fixed or removed within 14 days. Checks MUST NOT be retried automatically to hide it. | M0 | R, U |
| QA-071 | Test data MUST be synthetic: generated names, `example.com` addresses, keys created when the test runs (SEC-086). Real data and real credentials never enter the repository or a log that is published. | M0 | R, U |
| QA-072 | A test MUST NOT be deleted, skipped, ignored or weakened to make a check pass. Removing a test is its own pull request, or, while there is one maintainer, a commit of its own with nothing else in it (ADR-0016), that names the test and the reason, and the test is added, with the commit and the reason, to the list of removed tests of the [test ledger](../quality/test-ledger.md); a rename or a rewrite that still proves the same thing is not a removal. | M0 | R |
| QA-073 | Commands and code samples in the documentation MUST be executed by tests, and links checked. | M13 | U |
| QA-074 | Property tests MUST take their configuration from the test kit alone (`firecraft_testkit::property::config`), which fixes the seed, stores no failure files and bounds shrinking in steps and in time, well inside the time after which the test runner ends a test, so that the same commit runs the same cases and a failure prints its minimal input in time. `cargo xtask rules` MUST refuse a `proptest!` block without that configuration, a test runner or a configuration built outside the test kit, and a tracked failure file. The kit's `config` is named by its full path, or through `property` or `config` imported from the kit and bound to nothing else in the file; proptest's macros and runner items are not renamed on import, and outside the kit nothing that serves a runner (`new_tree`, `run_one`, `ValueTree`) is used. `cargo xtask ci` checks after the tests that they left no `proptest-regressions` file. Each generator has a plain test showing that it reaches every outcome it is meant to reach. A defect that a property finds MUST be pinned by a named unit test of that input (QA-043). | M0 | U, R |

## 10. Where the checks run

Nothing of this project runs on GitHub's machines, by the owner's decision of 2026-12-27
([ADR-0020](../decisions/0020-no-github-actions.md)). The checks run on the machine that pushes:

| What | When | Contains |
| --- | --- | --- |
| `cargo xtask ci` | Before every push, on the exact commit, and on a pull request before it is merged | Format, Clippy, layering, spec lint, rules, secret scan, unit, property, golden, contract, interface, accessibility and end-to-end tests, the emulator tests, WebAssembly build and size, web smoke in the browser the machine offers, release builds, the desktop self-test, trace, and the dependency check with a fresh advisory database |
| By hand, on no schedule | When someone starts it | `cargo xtask coverage`, `canary`, `package`, `wasm smoke --browser firefox` or `safari`; the fuzz targets; `cargo xtask keychain`, only with the word of the machine's owner |

What no machine proves today: macOS and Linux (build, tests and packages); Firefox and Safari; the
keychain and drive-letter contract tests on every system; code scanning; coverage; fuzzing, the
cross-origin canary and the advisory check between pushes. A requirement that rests on one of these
keeps its aim, says that it is unmet, and is not counted as verified. The record says how each can be
done by hand.

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-090 | The required checks MUST run, on a machine that the author of a change does not control, for every pull request and every commit of `main`, and MUST be required for merging. While there is one maintainer (ADR-0016), a direct push takes the gate of QA-024 instead. **Unmet since 2026-12-27:** the owner decided that nothing runs on GitHub ([ADR-0020](../decisions/0020-no-github-actions.md)), so only the gate of QA-024 runs, on the maintainer's machine. A check whose subject does not exist yet is not added as a step that passes without checking. A check that is in the gate and could not run is never counted as passed, and fails the gate but for the two proofs that QA-024 names. | M0 | R |
| QA-091 | The checks MUST run on Windows and macOS and build for WebAssembly. Linux x64 MUST also be built and tested from M0, as section 7 of spec 001 commits. **Unmet since 2026-12-27:** the gate runs on Windows and builds for WebAssembly; no machine builds or tests macOS or Linux ([ADR-0020](../decisions/0020-no-github-actions.md)). | M0 | R |
| QA-092 | The required checks SHOULD finish within 20 minutes at the median. A sustained overrun is treated as a defect. **Unmet:** the gate builds and tests the whole workspace, with the release and browser builds, the emulator suite and the desktop self-test, one after the other on one machine, and takes far longer; the table that `cargo xtask ci` prints at its end gives the time of each row. | M1 | R |
| QA-093 | `cargo xtask ci` MUST run every required check on the machine it is started on, so that the outcome is known before pushing. Every automated proof (the ordinary tests, the emulator tests, the web smoke tests and the desktop self-test) runs as a row of it, before the row that builds the trace from their reports. A row ends as passed; as failed, also when it could not run because a tool, a report or the Git history is missing; as not proven here, for the two rows and the one cause each that one short list in the code gives with its reason (QA-024), and for the row of the trace when requirements of a completed milestone wait only for the reports of those two, which it names and keeps unverified; this is never counted as passed, is named again at the end and fails under `--strict`; or as not applicable, for a proof that cannot be made on this platform yet, which is listed in one table with its reason and the milestone that ends it, is never counted as passed, never fails, and is not held against the requirement on that platform; a test that did run is judged even where its proof is not applicable, and an entry whose ending milestone is completed is an error. A row runs its tools without the variables of the caller's environment that could change what it proves, which one list in the code names: the settings of the test runner and of property tests, the flags of the compiler, rustdoc and Clippy, another compiler or a program around it, Cargo's aliases and build and profile settings, and `UPDATE_SNAPSHOTS`; what changes only speed, place or debug information is kept. The gate does not start while `UPDATE_SNAPSHOTS` is set, or under another toolchain than the pinned one, and fails when, after the rows that run tests, a tracked file is not as it was when the run began, or one is new that git does not ignore. A test binary that the row of ordinary tests leaves out is run by a row of its own, and every test in it is marked ignored. | M0 | U |
| QA-094 | Workflows MUST follow SEC-083. A change to a workflow MUST be its own pull request, or, while there is one maintainer, a commit of its own with nothing else in it (ADR-0016), and receive a deep security review (SEC-101). There is no workflow since 2026-12-27 (ADR-0020). A workflow comes back only by a decision that replaces that record, and together with a check that holds every script, action and value of the workflow files to a table, as the one that went with them did. | M0 | R |
| QA-095 | While [ADR-0020](../decisions/0020-no-github-actions.md) stands, the repository MUST hold no workflow, no action and no Dependabot configuration, whatever the case of its name; `cargo xtask workflows`, a row of the gate, fails when it does. Whether Actions is switched off in the repository's settings is the owner's to see (OA-14); the check does not claim it. | M0 | U |

## 11. Pull requests and the definition of done

A change is **done** when all of these are true:

- it implements named requirements, and nothing else;
- the five gates are recorded as passed, or as not applicable with the reason where a gate's
  tooling is not yet due: in the pull request, or, while there is one maintainer, in the commit
  messages and the review record (ADR-0016);
- the tests its requirements name exist, pass on every tier-1 platform (today only Windows and the web are tested, section 10), and appear in the trace matrix;
- new user-visible actions are registered commands with a headless-parity row (ARC-034);
- sizes, colors and text come from tokens and the translation layer (UX-062, ARC-070);
- documentation, specifications and the changelog reflect the change;
- it has passed a review independent of its author (QA-101).

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-100 | A pull request MUST meet the definition of done above before it is merged. While there is one maintainer (ADR-0016), a change MUST meet it before it is pushed, except for the proofs that section 10 names as missing and for its independent review where QA-101 lets that follow the push. | M0 | R |
| QA-101 | Every pull request MUST be reviewed before it is merged by a reviewer independent of its author: a person, or an automated reviewer, that took no part in writing the change. The findings, and how each was resolved, are recorded in the pull request. While there is one maintainer (ADR-0016), a change pushed directly MUST be reviewed in the same sense: before it is pushed when it meets a trigger of SEC-101, and otherwise before the stage that contains it is completed. The findings, and how each was resolved, are then recorded in a review record under `docs/reviews/`, one file per review, which names the commits it examined and is never edited afterwards. The latest record that names a commit decides whether it is covered. A change to a specification or decision record MUST also be approved by the project owner, with one delegation while OD-8 and OD-10 stand: the refinement of a stage's own requirements (REL-006) is approved by the independent review and reported to the owner with the stage's result (REL-007). A change that weakens a principle of spec 001 or a control of spec 003, that takes an open owner decision, or that changes a decision record always waits for the owner. While the project has one maintainer, that maintainer's own changes are reviewed by an independent automated review, and this limit is stated among the remaining risks of [spec 003](003-security-privacy.md#13-risks-that-remain). | M0 | R |
| QA-102 | Pull requests MUST be squash-merged. The title follows Conventional Commits and becomes the commit message. | M0 | U |
| QA-103 | A change the user can notice MUST add an entry to `CHANGELOG.md`. | M0 | R |
| QA-104 | Commits and pull requests MUST NOT contain generated attribution trailers. Authorship is the committer's. | M0 | R |

## 12. Release gates

| ID | Requirement | Milestone | Verify |
| --- | --- | --- | --- |
| QA-110 | A release MUST NOT be published unless: the trace matrix is complete for its milestone; the gate of QA-024 is green on the released commit, and the proofs that section 10 names as missing have been made for it on every tier-1 platform; the pre-release security review (QA-044) is recorded with no open high or critical finding; the manual release checklist (REL-042) has been run on every tier-1 platform; and the performance budgets due by that milestone hold. No release is made until the owner has decided how releases are built (ADR-0020, SEC-084). | M1 | M, R |
| QA-111 | From 1.0, a release MUST additionally have signed artifacts (SEC-085), the screen-reader script (UX-131), and the third-party license bundle. | M13 | M |
| QA-112 | A release found to be harmful MUST be withdrawn: marked as such on the release page, replaced on the web deployment by the last good release, and followed by an advisory when the cause is a vulnerability. The procedure is `docs/guide/withdrawing-a-release.md`; a published release is never deleted (REL-053). | M1 | R |

## 13. Open questions

| # | Question | Needed by |
| --- | --- | --- |
| QQ-1 | OD-5: will the owner provide a dedicated Firebase test project for QA-064? | After M2 |
| QQ-2 | Answered 2026-12-19: WebDriver through the `thirtyfour` crate, with a server inside the test that receives the policy's violation reports (KC-207). The Firefox and Safari paths were run in continuous integration until 2026-12-27; since then nothing runs them (ADR-0020). | M0 |
| QQ-3 | Are the coverage floors in QA-069 right once real code exists? Review at the end of M2. | M2 |
