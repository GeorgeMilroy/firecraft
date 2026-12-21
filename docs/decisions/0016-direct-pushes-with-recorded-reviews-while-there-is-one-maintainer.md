# ADR-0016 · Direct pushes with recorded reviews while there is one maintainer

| | |
| --- | --- |
| Status | Accepted |
| Date | 2026-12-21 |
| Accepted | 2026-12-22, by the project owner: automated reviews, recorded in the repository, are the review process while there is one maintainer |

## Context

The specifications were written for a pull-request flow. ARC-005, SEC-082, QA-015, QA-020, QA-024,
QA-040, QA-072, QA-090, QA-094 and QA-101 each say what a pull request must hold or pass, and
SEC-087 with the owner action OA-1 says that `main` is protected and that changes arrive only by
pull request.

The project has not worked that way. It has one maintainer, who has pushed every change to `main`
directly since the first commit. `main` is not protected, and no pull request exists. The owner
decided that, with one maintainer, review is carried out by independent automated reviewers (OD-10),
and that a stage's gates are run and recorded without a further go-ahead (OD-8). Those reviews
happen and are recorded, as evidence records under `docs/evidence/`. What the rows ask to find "in
the pull request" is therefore somewhere else or nowhere: the second review of the first stage's
rows on 2026-12-21 failed eight of them (ARC-005, QA-015, QA-020, QA-024, QA-040, QA-072, QA-090
and SEC-087) for no other reason than that there is no pull request and `main` is not protected.
(A ninth, REL-003, failed for the tag rule of OA-13, which this record leaves as it is.)

A pull-request flow with one maintainer has the same person open and merge every pull request, and
the hosting service does not let an author approve their own (OA-1 already sets required approvals
to zero for that reason). What it would still add is real: the checks run on the merge result
before `main` changes, and the service refuses anything else.

The rows cannot stay as they are. Either the project starts to work as they say, or they say how
the project works. This record proposes the second, for as long as there is one maintainer, and
names what is lost.

## Decision

While FireCraft has one maintainer:

1. **A change may be pushed directly to `main`.** In the rows named above, "pull request" then
   means the change: the commits pushed together.
2. **What a pull request would hold is recorded in the repository.**
   - The commit message states the reason and names the requirement IDs.
   - The facts of a dependency (why it is needed, its license, its upkeep, whether it runs code at
     build time: ARC-005, SEC-082) stand above it in `Cargo.toml`.
   - The review of a change (QA-101), with its findings, how each was resolved, the comparison
     with other changes in flight (QA-020) and the answers to the security checklist (QA-040), is a
     review record under `docs/reviews/`, one file per review, which names the commits it examined
     and is never edited afterwards. `cargo xtask trace` refuses to complete a stage while a commit
     made since the previous stage is covered by no review record.
3. **Review comes before the push where it matters most.** A change that meets a trigger of
   SEC-101 is reviewed, and its review recorded, before it is pushed. Any other change is reviewed
   before the stage that contains it is completed.
4. **The full local gate replaces the check on the merge result (QA-024).** `cargo xtask ci`
   passes on the exact commit before it is pushed. The same checks then run on `main` in continuous
   integration, and a failing run there is repaired before any other change is pushed.
5. **A change to a workflow (QA-094) and the removal of a test (QA-072) are each a commit of their
   own**, with nothing else in it.
6. **`main` is protected as far as this flow allows**: the hosting service refuses force-pushes
   and deletion. Release tags stay as REL-003 and OA-13 say; nothing about releases changes.

The rows are reworded to say this when the record is accepted, each with the words "while there is
one maintainer". Until then they stand as written, and the reviews that fail them stand too.

This arrangement ends when a second maintainer joins, or earlier if the owner asks. From then on
OA-1 applies as written and the rows return to pull requests.

## Consequences

- The process the repository describes is the process it follows, and a review can judge the rows
  by what the repository holds.
- **Nothing on the server enforces the flow.** That the gate ran before a push, that a review came
  before a sensitive change, and that a commit holds only workflow files rest on the maintainer and
  on what `cargo xtask` can check afterwards. A mistake reaches `main` first and is found by the run
  that follows; `main` can be broken for the length of one run. This has happened.
- A person reading the history finds no discussion thread per change. The review records and the
  commit messages are the whole account, so they must be complete.
- The limit that spec 003 already states among its remaining risks, that no second person reviews
  the work, stays, and gains this sentence: the checks run after the push, not before it.
- Work to do on acceptance: the review records and their check, the rewording of the rows above and
  of OA-1, a `CONTRIBUTING.md` that describes the flow, and the pull request template kept for
  outside contributors, whose changes still arrive by pull request.

## Alternatives considered

- **Protect `main` now and use pull requests, as the rows say.** This is the stronger control and
  stays available at any time: it needs only the owner's settings of OA-1. With one maintainer it
  adds a step that the same person performs twice, and every change then waits for a full run of
  about an hour before it lands. Not chosen for now for that cost; chosen automatically as soon as
  there are two maintainers.
- **Leave the rows and the practice as they are.** The reviews would go on failing the same rows at
  every stage, and the difference between what is written and what is done would hide real
  failures among expected ones.
- **Pull requests opened and merged by automation without a person.** It would produce the records
  the rows ask for without the control they intend, and would need a token with write access to the
  repository kept on the maintainer's machine.
