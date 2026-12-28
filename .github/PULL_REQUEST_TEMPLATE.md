<!--
Thanks for the pull request. Keep it to one issue (AGENTS.md rule 8) and fill in the two
sections below honestly — a check that did not run must not be reported as passed
(rule 33). See CONTRIBUTING.md for the commands and the invariants review will check.
-->

## What this changes, and why

<!-- The defect or the goal first, then the change. Link the issue. -->

## Checks

Crates touched:

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy -p <crate> --all-targets -- -D warnings`
- [ ] `cargo test -p <crate>`
- [ ] `cargo xtask ci` (whole workspace)
- [ ] `cargo xtask layers` / `cargo xtask assets` (when relevant)
- [ ] `python -m unittest discover -s tools/matn -p "test_*.py"` (template converter)

Anything that did **not** run, and why:

## Matn invariants

- [ ] No stored copy of a document value was added (control content, or the field
      instruction, remains the single source of truth).
- [ ] Money stayed exact hundredths; nothing is rounded silently.
- [ ] Any new file or office-database access is confined to the automation roots.
- [ ] No DOCX property freezes or unfreezes anything; the office record stays the
      approval authority.
- [ ] Any new mutation still reaches `Session::run`, so the approval freeze covers it
      (and a `mutates` classification was reviewed if the command is new).
- [ ] A bug fix has a test that fails without it.
- [ ] `.github/workflows/` is untouched (a CI change is its own PR).

## Notes for review

<!-- Departures from a SHOULD in AGENTS.md, and why. Known gaps or follow-ups. -->
