# Contributing to FireCraft

Thank you for helping. FireCraft is developed spec-first, and every change, whoever writes it, goes
through the same gates. This page is the short version; the full rules are in
[Quality engineering](docs/specs/012-quality-engineering.md).

## The workflow

1. **Start from a requirement.** Find the requirement your change implements in
   [docs/specs](docs/specs/README.md). If none exists, open a spec change first: a pull request that
   adds or edits requirements, reviewed on its own before any code.
2. **Check for existing work.** Search open and closed issues and pull requests, and recent commits
   on `main` in the files you will touch.
3. **Branch.** Name it `feat/`, `fix/`, `docs/`, `test/`, `refactor/`, `perf/`, `ci/` or `chore/`
   followed by the requirement or issue it serves, for example `feat/fs-042-query-builder`.
4. **Keep it to one change.** A pull request covers one requirement or one fix. Moving code and
   changing behavior are separate pull requests.
5. **Open a pull request** and fill in every section of the template. Pull requests are
   squash-merged, so the title becomes the commit message.

## Direct pushes while there is one maintainer

The steps above are for contributors, whose changes arrive by pull request. While FireCraft has one
maintainer, the maintainer's own changes are pushed directly to `main`
([ADR-0016](docs/decisions/0016-direct-pushes-with-recorded-reviews-while-there-is-one-maintainer.md)).
The gates are the same; what a pull request would hold is recorded in the repository:

- The commit message states the reason and names the requirement IDs, the specification sections
  read, the register entries relied on and what the search for the same work found.
- The facts of a new dependency stand above its entry in `Cargo.toml`.
- `cargo xtask ci` passes on the exact commit before it is pushed. Nothing runs after the push
  ([ADR-0020](docs/decisions/0020-no-github-actions.md)), so a commit of `main` on which it is found
  to fail is repaired before any other change is pushed.
- A review independent of the author is recorded under [docs/reviews](docs/reviews/README.md):
  before the push for a change that meets a trigger of SEC-101, and otherwise before the stage that
  contains the change is completed. `cargo xtask trace` refuses to complete a stage while a commit
  is covered by no review record.
- The removal of a test is a commit with nothing else in it, apart from its entry in the
  [test ledger](docs/quality/test-ledger.md).

This ends when a second maintainer joins, or earlier if the project owner asks.

## Commit and pull request titles

[Conventional Commits](https://www.conventionalcommits.org/): `type(scope): summary`, in the
imperative, no trailing period, at most 72 characters.

```text
feat(firestore): add OR groups to the query builder
fix(auth): refresh the access token before it expires
docs(specs): clarify undo behavior for batched writes
```

Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`, `chore`. A breaking change
adds `!` after the type and a `BREAKING CHANGE:` footer.

## The gates every pull request passes

| Gate | What it asks |
| --- | --- |
| Knowledge check | Every external fact the change relies on (an API shape, a limit, a library behavior) is verified against a primary source and recorded in the [knowledge register](docs/research/knowledge-register.md) |
| Cross-PR analysis | The change is compared with open pull requests and recent merges for overlap, conflicts, duplicated work and ordering problems |
| Functional validation | Each acceptance criterion of the requirement is shown to hold by running the real app or CLI against the Firebase Local Emulator Suite |
| Security review | The security checklist is answered; changes to credentials, storage, networking, parsers, dependencies or CI get a deeper review |
| Tests | Unit, property, contract, UI and end-to-end tests appropriate to the change are added and pass. The gate runs on Windows; say which other platforms you ran them on |

## Rules that never bend

- **Safe Rust only.** `unsafe` is forbidden across the workspace.
- **Rust only.** No handwritten JavaScript or TypeScript and no webview. The interface is egui.
- **No secrets or personal data** in code, tests, fixtures, logs, issues or pull requests. Tests run
  against the emulators or synthetic data, never a real project's data.
- **Clean room.** Do not copy code, assets or wording from other products. Do not read the source of
  GPL, LGPL or AGPL projects to implement a feature here.
- **Colors, sizes and fonts come from the design tokens**, never from a number written in a screen.
- **Every operation on remote or stored data is a registered command**, so the CLI can do what the
  GUI does.
- **Do not weaken a test to make a check pass.** Do not skip, ignore or delete one without saying so
  in the pull request and why.
- **A test that leaves with its code names its successor.** A commit that removes a test together
  with the code it tested names, in its message, the test that now proves that behavior, or says
  that none does and why (QA-072).
- **Report honestly.** Say which checks ran and which did not. Never describe a check that did not
  run as passed.

## Property tests

A property test lives in a `properties` module of the crate it tests, compiled only for tests. It
uses the generator library only through `firecraft_testkit::property` and takes its configuration
only from `property::config(cases)`: a fixed seed, no stored failure files, and shrinking bounded
in steps and in time, so the same commit runs the same cases and a failure prints its minimal
input before the test runner ends the test (QA-074). Start every `proptest!` block with
`#![proptest_config(config(N))]`; `cargo xtask rules` refuses a block without it, a `TestRunner`
or a proptest `Config` built anywhere else, and a committed `proptest-regressions` file. Name the
kit's configuration as `config`, `property::config` or `firecraft_testkit::property::config`,
imported from the kit and not shadowed; do not rename proptest's macros or runner items; and draw
values in a plain test with `property::draw`, not with a runner of your own.

- State a rule that is written independently of the code under test: a reference implementation, a
  list restated from the specification, or the behavior of a trusted library. That the code
  returns is not a rule.
- Make the generator favor the inputs that matter (delimiters, format characters, edge values, real
  host names and language tags with a twist), and show with a plain test that it reaches every
  outcome: draw values with `property::draw(&strategy, count)` and assert a floor for each.
- Show that the property can fail: break the code it guards, see the minimal input, restore.
- Fix a defect the property finds and pin it with a named unit test of the minimal input.
- Choose the number of cases so that all properties together stay under about 20 seconds. For a
  deeper run on your machine set `PROPTEST_CASES` when you run `cargo nextest` yourself:
  `cargo xtask` removes every `PROPTEST_*` and `NEXTEST_*` variable from the programs it starts,
  and the others that change what a check proves, so the gate always proves the same thing.

## Local checks

Nothing of this project runs on GitHub: no workflow checks a push or a pull request
([ADR-0020](docs/decisions/0020-no-github-actions.md)). The checks run on your machine and, before a
pull request is merged, on the maintainer's. Run them before asking for review. `cargo xtask ci` runs
every required check and prints a table of what passed, what failed and what is not proven here:

```sh
cargo xtask ci              # every required check; one that cannot run, as for a missing tool, fails
cargo xtask ci --strict     # nothing may be missing; it also changes this machine's keychain and drive letters
cargo xtask ci --fail-fast  # stop at the first failure
cargo xtask help            # the individual checks, such as `cargo xtask layers`
```

The programs that `cargo xtask` starts do not get the variables of your shell that change what a check
proves: compiler, rustdoc and Clippy flags, another compiler or a wrapper around it, Cargo's build
and profile settings, and `TRUNK_*`. Those that change only speed, place or debug information are
kept (`xtask/src/process.rs` lists both). A Cargo configuration file outside the repository, in a
parent folder or in Cargo's home, cannot be shut out this way and can still weaken a check, so keep
none there that sets environment variables, the build folder, flags, lints, wrappers, runners or
profiles.

`UPDATE_SNAPSHOTS=1` makes the picture tests write new pictures. Set it only for a `cargo nextest` run
of your own: the gate does not start while it is set, and fails when a file of the working tree
changes, or a new one that git does not ignore appears, while it runs.

The toolchain and the WebAssembly target come from `rust-toolchain.toml`. Some checks need [tools
the lock file does not cover](#tools-the-checks-need). A missing one fails the gate: no other
machine makes up for it. Two proofs may be missing from a plain run, and its end names them as "not
proven here": the contract tests that change the machine's keychain and drive letters (`cargo xtask
keychain`), and the web smoke tests where no WebDriver is installed. Without `cargo-nextest` the
tests fall back to `cargo test`, which shows failures but writes no report, so the gate fails at the
trace. The dependency check fetches the advisory database each time and fails without a network. The
registries and secrets checks compare your branch with its merge base with `origin/main`, so they
need a full clone with `origin/main` fetched.

The whole change of a pull request is to be read before anything of it runs, on GitHub's page or as
plain text: its build scripts, its macros, its tests and its copy of `cargo xtask` run
with the rights of the account that starts them, and an editor with rust-analyzer runs the first two
as soon as the folder is opened. The gate on it is then to be run in a separate account or a virtual
machine without credentials. A change to `.cargo/`, `.config/`, `xtask/`, `registries/`, `Cargo.toml`,
`Cargo.lock`, `clippy.toml`, `deny.toml`, `rustfmt.toml` or `rust-toolchain.toml` also decides what
the checks do, so a green result means nothing until it has been read. Keep such a change in a pull
request of its own where you can. Before merging, the maintainer runs `cargo xtask cross-pr`, and
`cargo xtask title` with the title in `XTASK_PR_TITLE`.

### Tools the checks need

Install these versions, and compare the SHA-256 of what you download with the table (SEC-081). It
gives the archives for Windows x64, where the gate runs. Those for the other systems, and the
versions of the tools that only ran on Linux, are in the history:
`git show b4d73ab72365d397eee8e32abe4064a295861859:.github/actions/install-tools/action.yml`.

| Tool | Version | Archive | SHA-256 |
| --- | --- | --- | --- |
| cargo-nextest | 0.9.154 | [x86_64-pc-windows-msvc.tar.gz](https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-pc-windows-msvc.tar.gz) | `f87b8ed439cdcee1a9d623a9535babf964ab02854904c8a25380d8bded267b40` |
| cargo-deny | 0.22.3 | [x86_64-pc-windows-msvc.tar.gz](https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-pc-windows-msvc.tar.gz) | `244ce1116e926a0c16dec32fffcaac92f6580c14768c8609c3be6861291d724c` |
| Trunk | 0.22.2 | [x86_64-pc-windows-msvc.zip](https://github.com/trunk-rs/trunk/releases/download/v0.22.2/trunk-x86_64-pc-windows-msvc.zip) | `d8bb35a396c6bc3df97ce108b945cb4b2f15f71b8be0972efd48b5e02664bcef` |
| wasm-bindgen | 0.2.130 | [x86_64-pc-windows-msvc.tar.gz](https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-pc-windows-msvc.tar.gz) | `844d23f1b56097549b936dd2e0d561fadebc1e8c9e985d5068b6b919654104ad` |
| Binaryen (`wasm-opt`) | version_131 | [x86_64-windows.tar.gz](https://github.com/WebAssembly/binaryen/releases/download/version_131/binaryen-version_131-x86_64-windows.tar.gz) | `2f4edac1703a2f695254d6ff52ede03481e67db1f094915763d863158c17d9bc` |
| Firebase CLI | 15.26.0 | [firebase-tools-win.exe](https://github.com/firebase/firebase-tools/releases/download/v15.26.0/firebase-tools-win.exe) | `d65253dfe3f7b6c2127c71adf32bd7ef0955a3d1f48693d08fb32d0050880cf0` |
| Inno Setup, for the installer only | 6.7.1 | [innosetup-6.7.1.exe](https://github.com/jrsoftware/issrc/releases/download/is-6_7_1/innosetup-6.7.1.exe) | `4d11e8050b6185e0d49bd9e8cc661a7a59f44959a621d31d11033124c4e8a7b0` |

The emulator tests also need Java 21 and the emulators' own files. The Firebase CLI is found through
`FIRECRAFT_FIREBASE_CLI` or `PATH`. The files' names, sizes and SHA-256 are in `EMULATOR_FILES`
(`crates/testkit/src/emulators/cli.rs`); they come from
`https://storage.googleapis.com/firebase-preview-drop/emulator/`, and `FIREBASE_EMULATORS_PATH` names
their folder.

By hand only: `cargo xtask coverage` needs cargo-llvm-cov 0.9.4; the fuzz targets need cargo-fuzz
0.13.2 and the toolchain `nightly-2026-12-15`
(`cargo +nightly-2026-12-15 fuzz run --fuzz-dir fuzz <target>`). The gate checks their lock file and
does not build them. When a dependency of a crate they use changes, renew it with
`cargo metadata --manifest-path fuzz/Cargo.toml --format-version 1`, which changes only what has to.

### Looking for updates

Nothing proposes updates by itself. Look for them at least before a stage is closed, and whenever the
dependency check reports an advisory: `cargo deny check` for advisories and yanked versions (and
`cargo deny --manifest-path fuzz/Cargo.toml --config deny.toml --locked check` for the fuzz targets' own
lock file), `cargo update --dry-run --verbose` for newer versions within and beyond what `Cargo.toml`
allows, and the release pages of the tools above. An update is a change like any other (SEC-081, SEC-082).

## Licensing of contributions

Code is dual-licensed under MIT or Apache-2.0. By contributing you agree your work is licensed the
same way, with no additional terms. New dependencies must carry a license on the allow list in
`deny.toml`.

## Security issues

Do not open a public issue for a vulnerability. Follow [SECURITY.md](SECURITY.md).
