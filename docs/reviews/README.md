# Review records

While FireCraft has one maintainer, changes are pushed directly to `main`, and what a pull request
would hold about their review is recorded here
([ADR-0016](../decisions/0016-direct-pushes-with-recorded-reviews-while-there-is-one-maintainer.md),
[QA-101](../specs/012-quality-engineering.md)). A review of a requirement is something else: its
record goes to [docs/evidence](../evidence/README.md).

One file per review, at `docs/reviews/<yyyy-mm-dd>.md`:

```markdown
# Review · <yyyy-mm-dd>

- **Commits:** `<full hash>`, `<full hash>..<full hash>`
- **Method:** what was read and what was run, in enough detail to repeat it
- **Result:** pass, pass with findings, or fail
- **By:** who carried it out, and that they took no part in writing the change

## Findings

Each finding, and how it was resolved: the commit that fixed it, or why it stands.

## Changes in flight

What the change was compared with (QA-020) and what that showed: open pull requests, other work
not yet pushed, and the commits that reached `main` since the change began.

## Security checklist

The answer to each line of the security review in the
[pull request template](../../.github/PULL_REQUEST_TEMPLATE.md) (QA-040). For a change that meets a
trigger of SEC-101 also the threats considered, the tests added, and whether the threat model needs
updating (QA-041).
```

## The fields

- **Commits** holds only commit hashes, each in backticks and in full (40 digits), separated by
  commas. `<a>..<b>` means what it means to git: the commits up to `<b>` that `<a>` does not
  contain, so `<a>` itself is **not** in it. Name only commits whose changes the reviewer read. A
  change that was reviewed before it became a commit on `main` is recorded under the commit it
  became, only if that commit holds what was reviewed; the method says what was read.
- **Method** and **By** say something: a lone `-` or a comment is refused.
- **Result** is exactly `pass`, `pass with findings` or `fail`. A full stop may follow it, and after
  `pass with findings` a colon and text; anything else goes under Findings, so that the words after
  the result cannot contradict it. It is `fail` while a finding that has to be fixed is open. Such a
  record covers nothing, and it uncovers the commits it names that an earlier record covered: the
  review that finds the finding fixed gets a record of its own, which names the commits again.
- The four fields come in this order, each starting its line with its label. A field may go on
  over indented lines that follow it. A `|` in a field belongs inside a code span.
- Each of the three sections holds text, even if only that there is nothing to say, and why. A
  comment, a heading or a fenced code block alone is not text, and a section inside a fenced code
  block is no section.

A further review on a day that already has a record gets `docs/reviews/<yyyy-mm-dd>-<n>.md`, `n`
from 2 with no leading zero, and the heading `# Review · <yyyy-mm-dd> · <n>`; each number needs the
record before it.

## Rules

- A record is written from a review that took place, by or from the report of whoever carried it
  out. Where something is not known, the record says so. A commit that nobody reviewed stays
  uncovered until it is reviewed.
- A record is never edited or removed once committed; a new review gets a new file.
- A change that meets a trigger of SEC-101 is reviewed, and its record written, before it is
  pushed. Any other change is reviewed before the stage that contains it is completed.
- A record that a deep review was carried out also gets its row in the
  [list for an outside reviewer](../quality/deep-security-reviews.md) (QA-041).

## What is checked

`cargo xtask trace`, which `cargo xtask ci` runs, reads every record and reports one that does not
follow this form, is dated after the day of the check, names a commit that is not in the history,
or was changed or removed after it was committed. It refuses to complete a stage in
`docs/specs/milestones.toml` while a commit made before that is not covered, and until then prints
how many commits are not covered. The latest record that names a commit, by date and then by the
number within the day, decides: the commit is covered unless that record's result is `fail`. Two
kinds of commit are treated apart:

- A commit that does nothing but add review records needs none.
- The commit that completes a stage belongs to the next stage.

Without the whole history (a shallow clone, or no git) the check does not run and says so. It
cannot tell whether a review came before the push, or whether it was thorough; that rests on the
maintainer.
