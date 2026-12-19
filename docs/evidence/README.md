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

`cargo xtask trace` takes the newest record as the requirement's result. A record is never edited
after the fact; a new check gets a new file.

A record dated after the day the check runs is an error and never counts. Every file in this
directory other than this README must be a record at `docs/evidence/<ID>/<yyyy-mm-dd>.md`; anything
else is reported.
