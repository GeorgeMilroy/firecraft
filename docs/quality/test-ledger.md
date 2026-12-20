# Test ledger

Two lists that [spec 012](../specs/012-quality-engineering.md) asks for: the tests that are in
quarantine (QA-070) and the tests that were removed (QA-072). Both are kept here so that either can
be found without reading the history.

## Quarantined tests

A test that failed and then passed without a change is a defect. It is listed here within one
working day, with the issue that tracks it, and is fixed or removed within 14 days. Checks are never
retried to hide it.

| Test | Since | Where it failed | Issue | To be fixed by |
| --- | --- | --- | --- | --- |

None so far.

## Removed tests

A test is listed here when it was deleted and nothing took over what it proved. A test that was
renamed, split or rewritten so that the same thing is still proved is not a removal.

| Test | Removed in | Reason |
| --- | --- | --- |
| `xtask`: `a_pending_check_fails_once_its_subject_exists` | `bca47a5`, 2026-12-20 | It tested the "not yet" result of `cargo xtask ci`, which that commit removed once the three checks that used it had a real subject (the size budget, the file names and hashes, the build-path check). The commit did not name the test; it is recorded here afterwards. |
| `xtask`: `the_colors_are_the_design_systems_tokens` | `def7295`, 2026-12-20 | It tied the colors of the icon that was drawn in code to the app's color tokens. The icon is now the brand kit's image, so there are no drawing colors left to compare; `every_size_is_the_brand_kits_opaque_square_with_the_stack_in_it` checks the image itself. |
