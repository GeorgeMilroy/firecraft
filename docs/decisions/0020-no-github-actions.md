# ADR-0020 · Nothing runs on GitHub: the checks run on the machine that pushes

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-27 |
| Accepted | 2026-12-27, by the project owner: GitHub Actions completely off |
| Changes | [ADR-0012](0012-packaging-formats-and-tools.md), [ADR-0015](0015-tools-for-fuzzing-the-bill-of-materials-and-coverage.md) and [ADR-0016](0016-direct-pushes-with-recorded-reviews-while-there-is-one-maintainer.md), where they say that a workflow runs something |

## Context

Until this decision six workflows ran the checks on GitHub's machines: on every pull request and
every push to `main`, on Windows, macOS and Linux; every night, the fuzz targets, the advisory check
and the cross-origin canary; for each commit of `main`, coverage and a dry run of the packaging; and
from a version tag, the release. Dependabot proposed updates, and its updates run on Actions too.

There is one maintainer, and every change is pushed directly (ADR-0016). The full local gate,
`cargo xtask ci`, already has to pass on the exact commit before it is pushed (QA-024). The owner
has decided that the project no longer uses GitHub Actions.

## Decision

Nothing of this project runs on GitHub's machines: not on a push, a pull request, a schedule or a
tag.

- The workflows, the composite actions and the Dependabot configuration are removed.
  `cargo xtask workflows`, a row of the gate, fails when one of them is in the repository again
  (QA-095).
- **The settings on GitHub belong to the decision.** Actions is disabled for the repository there,
  with Dependabot's updates and the default setup of code scanning. The files alone are not enough:
  a tag on an older commit, or a pull request that adds a workflow, would still start a run while
  Actions is enabled. The repository cannot show whether these switches are set; only the owner can
  see and set them (OA-14).
- **The gate is `cargo xtask ci`**, on the maintainer's machine, on the exact commit that is pushed
  (QA-024). Nothing runs after the push. A check that could not run, such as one whose tool is
  missing, fails it. Two proofs may be missing, and the gate names them at its end as "not proven
  here": the contract tests that change the machine (`keychain`), and the web smoke tests where no
  WebDriver is installed. `--strict` allows neither. Once a milestone is completed, the trace names
  its requirements that wait only for these two as "not proven here" as well and keeps them
  unverified, so a closed milestone does not read as fully proven.
- The gate's row `dependencies` fetches the advisory database on every run and fails when it cannot,
  so a push is never judged by an old copy. The options that would stop it from fetching are refused
  (QA-042). The row `fuzz lock` does the same for `fuzz/Cargo.lock`, which the fuzz targets have of
  their own.
- Updates are looked for by hand, at least before each stage is closed and whenever the gate reports
  an advisory: `cargo deny check` names advisories, yanked and duplicate versions;
  `cargo update --dry-run --verbose` lists what newer versions exist, without changing anything. The
  build tools' versions are in [CONTRIBUTING.md](../../CONTRIBUTING.md) and are compared with their
  release pages.
- A change from anyone but the maintainer still arrives by pull request. No check runs on it. All
  of it is to be read first, its build scripts, tests and check tools above all, on GitHub's page or
  as plain text: an editor with a language server runs build scripts and macros as soon as
  the folder is opened. Only then is the gate to be run on the result of the merge, in a separate
  account or a virtual machine without credentials, because it runs the author's code
  ([spec 003](../specs/003-security-privacy.md), section 4).

## Consequences

Simpler: no workflow to keep safe, no settings of a runner to trust, no job log that needs a sign-in,
and nobody can start a run by pushing a tag or opening a pull request.

**What no machine proves any more.** The gate runs on one Windows machine. Until someone runs it by
hand, nothing shows any of these:

| Not proven | How it can still be done by hand |
| --- | --- |
| macOS: the build, the tests, the packages, the app's behaviour as a Mac user sees it | `cargo xtask ci`, `cargo xtask package macos` and `cargo xtask package verify` on a Mac |
| Linux: the build and the tests | `cargo xtask ci` on a Linux machine |
| The web smoke tests in Firefox and Safari | `cargo xtask wasm smoke --browser firefox`, and `safari` on a Mac |
| The web smoke tests in any browser, where the machine has no WebDriver | The gate runs them in the first browser whose WebDriver it finds, and otherwise reports the row as "not proven here" |
| The contract tests against the real keychain, and on Windows those of the drive letters, on every system | `cargo xtask keychain`, only with the word of the machine's owner, since they change that machine. The plain gate reports the row as "not proven here" |
| The store and keychain checks in the packaged app's self-test | Nothing asks for them on a developer's machine, on purpose |
| Code scanning (CodeQL) | Nothing takes its place; Clippy with warnings denied stays in the gate |
| Coverage figures | `cargo xtask coverage`, with `cargo-llvm-cov` installed |
| The daily advisory check | The gate checks before each push. Between pushes, an advisory is noticed only when someone runs `cargo deny check` |
| Fuzzing every night | `cargo +nightly-2026-12-15 fuzz run --fuzz-dir fuzz <target>`, with `cargo-fuzz` and that toolchain. Nobody runs it on a schedule. The ordinary tests still run the same harnesses over the saved inputs |
| That the fuzz targets still build | The same command. No row of the gate builds them, because they need the nightly toolchain; a change that breaks one is noticed only then |
| The cross-origin canary every night | `cargo xtask canary` |
| The dry run of the packaging and the rehearsal of the comparison of digests on every commit | `cargo xtask package` with its subcommands, for the machine's own system |
| The budgets of ARC-060 to ARC-067 | The benchmarks, `--profile bench --cargo-profile release`, on the reference machine (QA-067). No row of the gate runs them |
| That the gate passes on a clean machine | A fresh clone, or another machine |

- The maintainer's machine becomes worth attacking. The code of dependencies and of pull requests
  runs there beside the credential that pushes, and whoever controls it can change `main` and show a
  green gate (spec 003, sections 4 and 13).
- No program verifies the checksums of the tools the checks use; whoever installs one compares them
  with the table in CONTRIBUTING.md (SEC-081).
- Nothing outside the maintainer's machine shows that the gate was run before a push. Whoever wants
  to know runs it on the commit.
- Requirements whose proof ran only in a workflow are no longer verified. They keep their aim and are
  marked as unmet; none is lowered or deleted. A stage is closed on the same terms as before
  (REL-007), so M0 and M1 stay open while those proofs are missing. Work on later stages goes on
  meanwhile, as it does today, with the missing proofs named as missing.
- **No release is made until the owner has decided how releases are built.** SEC-084 asks that
  artifacts are built only by continuous integration from a tag. That aim stays, and nothing meets
  it now. Artifacts built by hand are not published as a release.
- **Open: the report of the benchmarks.** No row of the gate writes the report `bench`. The tests
  that carry a B marker today run among the ordinary tests as well, and the trace takes their result
  from there: a debug build, in which they do not hold the times of ARC-061. For a benchmark that
  runs nowhere else, the report would be missing, and it is not one of the two proofs that the gate
  lets be missing. So the first bench target needs a row in the gate, unless the question below is
  decided before it comes: a requirement with a test in it would otherwise not be judged, and the
  gate would fail. Whether the gate gets a row for the benchmarks, or they become a third such
  proof, is decided when M0 is closed.
- The proposals of Dependabot for updates stop. An update that nobody looks for is not made.

**How it comes back.** All of it is in the Git history: commit
`b4d73ab72365d397eee8e32abe4064a295861859` is the last with the workflows, the actions, the tables
that held them to their values and the tests of those tables. It comes back by a decision that
replaces this one, with the switches in GitHub's settings, and with the checks of the workflow files
together with the files (SEC-083, QA-094).

## Alternatives considered

- **Fewer jobs or fewer systems.** It would keep some of the proofs above. The owner chose to use
  none.
- **Another service, or a runner on the owner's machine.** Another place would need the same care
  for permissions and secrets as this one did; a runner of one's own would run the code of outside
  pull requests on that machine without being asked. Either can be a later decision.
- **Workflows kept but disabled in the settings only.** The files would claim checks that never run,
  and one switch would start them again unnoticed.
- **Lowering the requirements to what the gate shows.** It would make the trace look complete by
  asking for less. The requirements say what the product needs, so they stay and are shown as
  unmet.
