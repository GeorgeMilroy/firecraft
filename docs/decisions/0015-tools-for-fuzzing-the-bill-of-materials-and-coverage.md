# ADR-0015 · Tools for fuzzing, the bill of materials and coverage

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |

## Context

Three requirements ask for an output but name no tool: SEC-084 a software bill of materials with
every release, QA-045 fuzz targets for every parser of external input run nightly, and QA-069
measured line and branch coverage. Without a named tool, two people would produce different formats
and different numbers, and a tool could enter a workflow without the pinning that every build tool
outside the lockfile needs (SEC-081).

## Decision

- **Bill of materials:** CycloneDX, produced by `cargo-cyclonedx`, for the artifacts the `release`
  workflow builds (SEC-084).
- **Fuzzing:** fuzz targets written for `cargo-fuzz` and run by a pinned nightly toolchain, in the
  `nightly` workflow only (QA-045). The nightly toolchain never builds anything that ships.
- **Coverage:** `cargo-llvm-cov`, in the `main` workflow (QA-069 and section 10 of
  [spec 012](../specs/012-quality-engineering.md)).

Each tool is installed at the version pinned in the workflow that installs it, with a verified
checksum, before the step that uses it, as SEC-081 says for build tools that the lockfile does not
cover.

What each tool is not used for:

- `cargo-cyclonedx` does not decide what may be a dependency; `cargo deny` does (SEC-080). The bill
  of materials describes a release; it is not an advisory check.
- `cargo-fuzz` and its nightly toolchain do not build, test or package a release artifact, and do not
  run in the `pr` workflow or in the gate `cargo xtask ci --strict`. A crash or hang it finds is filed
  as a security issue (QA-045) and gains a regression test that runs with the ordinary tests
  (QA-043).
- `cargo-llvm-cov` does not decide whether a requirement is proven: the trace matrix does (QA-030).
  Coverage is a floor, never the goal (QA-069).

## Consequences

- Each workflow that installs one of these tools gains a pinned install step, and the tables that
  `cargo xtask workflows` holds change with it in the same pull request (QA-094).
- A nightly toolchain enters the project, confined to fuzzing. It is pinned like any other version
  and changed by pull request.
- A change of tool, or of the bill of materials' format, is a new decision record that supersedes
  this one.

## Alternatives considered

- **SPDX instead of CycloneDX.** Also a standard format for a bill of materials. Not chosen: one
  format is enough, and a later record can add SPDX if someone who reads the releases needs it.
- **A bill of materials written by `cargo xtask`.** Rejected: a format the project would maintain
  itself, where a standard one exists.
- **Another fuzzing tool, such as `cargo-afl`.** Not chosen: one fuzzing tool is enough, and two
  would need two sets of pins.
- **Property tests alone, without fuzzing.** Rejected: QA-045 asks for fuzz targets run nightly, and
  property tests are bounded to run on every pull request (QA-074).
- **Another coverage tool, such as `cargo-tarpaulin` or `grcov`.** Not chosen: one coverage tool is
  enough, and the numbers of QA-069 must come from one measurement.
