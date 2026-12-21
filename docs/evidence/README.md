# Evidence records

A requirement whose Verify column names review (R) or a manual script (M) is proven by a dated
record in this directory ([QA-038](../specs/012-quality-engineering.md)). Requirements proven by
automated tests need no record: the trace matrix reads their results directly.

One file per check, at `docs/evidence/<requirement ID>/<yyyy-mm-dd>.md`:

```markdown
# <requirement ID> · <yyyy-mm-dd>

- **Examined:** the version or commit that was checked
- **Method:** what was done, in enough detail to repeat it
- **Result:** pass, fail, or pass with findings (link the issues)
- **By:** who carried it out
```

The four fields come in this order, each starting its line with its label. A field may go on over
indented lines that follow it, such as the numbered steps of a method; the result is read from its
first line. A `|` in a field belongs inside a code span.

A further check on a day that already has a record gets `docs/evidence/<ID>/<yyyy-mm-dd>-<n>.md`,
`n` from 2 with no leading zero, and the heading `# <ID> · <yyyy-mm-dd> · <n>`; each number needs
the record before it.

`cargo xtask trace` takes the newest record as the requirement's result: the latest date, and
within a day the highest number. A record is never edited or removed after the fact; a new check
gets a new file. The trace compares, through git, each committed record with the content the
commit that added it gave it, and reports a record that differs or is gone; in a shallow clone,
or without git, that comparison does not run.

A record dated after the day the check runs is an error and never counts. Every file in this
directory other than this README must be a record at one of the two paths above; anything else is
reported.
