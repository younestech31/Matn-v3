# Contributing to Matn-v3

Matn-v3 is the Matn fork of WordCraft: WordCraft is the editor substrate, and Matn's
notarial features are bound into Word's own mechanisms inside the live `Session`
(`matn.*` commands, tafqit as a native field format switch, the SQLite office sidecar,
the approval freeze). **Windows x64 desktop is the only target**, and there is no
second editing engine — see `AGENTS.md` for the hard rules.

## Read first

| File | Why |
|---|---|
| [`AGENTS.md`](AGENTS.md) | The rules every change follows (also read by agents). Its `## This repository` section carries this project's layout, commands and paths. Do not edit the copied rule text: rule changes come through an RFC in `storytold/craft-contrib`. |
| [`docs/matn.md`](docs/matn.md) | The operator guide: what `matn.*` does, where the office database lives, what the freeze and `matn.verify` do and do not protect. |
| [`docs/adr/`](docs/adr/) | Why the shape is what it is — `0002` (tafqit fields, external fingerprint, approval protocol) and `0004` (the office database is the approval authority). |
| [`docs/testing.md`](docs/testing.md) | How the layout tests get their fonts, and which extra features they need. |

## Checks

Run these for the crates you touched and say in the pull request what ran and what did
not (rule 33). Nothing may be reported as passing that did not run.

```powershell
cargo fmt --all -- --check
cargo clippy -p <crate> --all-targets -- -D warnings
cargo test -p <crate>
cargo xtask layers                 # ui-egui layering
cargo xtask assets                 # only when assets change
cargo xtask ci                     # the whole workspace gate, before a PR
python -m unittest discover -s tools/matn -p "test_*.py"   # template converter
```

The GitHub workflow is narrower than `cargo xtask ci`: it checks the desktop app and
the CLI, lints the engine and layout libraries, and runs a selected set of Matn,
tafqit and File Explorer tests. A green workflow is not by itself evidence that
`cargo xtask ci` passes — run it locally.

## The invariants that review will check

These come from `AGENTS.md` and the ADRs and are not negotiable in a feature branch:

1. Edits go through `Session::run` and the command registry; a panel does nothing the
   automation interface cannot (`wordcraft-cli`, MCP, control channel).
2. One source of truth per document value: a plain-text variable *is* its content
   control's content; a tafqit variable *is* its field instruction. Never add a stored
   copy (the removed `matn.vars` and `matn.sha256` properties are the cautionary tale).
3. Tafqit runs through the native field evaluator (`\* MatnAmount` …), never a parallel
   formatter. Money is exact hundredths end to end: parse decimals exactly, refuse
   values that are not a whole number of hundredths, never round silently.
4. The office SQLite sidecar is a file like any other: every open is confined to the
   automation roots *before* SQLite touches it — the `office` parameter and
   `MATN_OFFICE_PATH` are not exemptions.
5. The office database is the sole approval authority. A `.docx` carries only the
   locator (`matn.contract_id` + `matn.revision`); no custom property may freeze or
   unfreeze anything. An approval is only trusted together with its SHA-256 over the
   stored file bytes.
6. Approval is a Session invariant: while a revision is approved (or the office
   database cannot be consulted), every mutating command is refused on every entry
   point, with `matn.newVersion` the only way forward.
7. A converted template is never edited in place: a new file plus its manifest, with
   the original untouched and its fingerprint recorded (`docs/reverse-engineering/template-migration.md`).
8. Contract text never goes into SQLite. Only office data does.

## Tests

- A bug fix adds a test that fails without it (rule 29). A crash fix also adds its
  input to the crate's hostile-input sweep.
- Prefer behaviour over wiring, and relations over exact values you chose (rules 27,
  28). A test that passes for the wrong reason is a bug.
- Integration tests are one binary per crate, `tests/it/main.rs` (rule 30).
- Never delete, weaken, `#[ignore]` or skip a test to make a check pass (rule 31).

## Commits and pull requests

- One logical change per commit; a move and a behaviour change are separate (rule 8).
  Say what changed *why*, not just what moved.
- Keep `.github/workflows/` out of feature and fix PRs: a CI change is its own PR
  (rule 17).
- `.github/PULL_REQUEST_TEMPLATE.md` asks for the two things review always needs: what
  ran, and what did not.
- Answer review requests within about three days (rule 37). Merge `main` into a PR when
  a reviewer asks, not merely because of a conflict.

## Assets, licences, and provenance

The workspace is dual-licensed **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`),
and the fork's origin is recorded in [`docs/ORIGIN.md`](docs/ORIGIN.md) and
[`ATTRIBUTION.md`](ATTRIBUTION.md) (a row per asset file, checked by
`cargo xtask assets`). Every asset and fixture must be our own work or allowed by the
project's clean-room standard, with its provenance recorded in the same change. Do not
copy another product's code, assets or wording. Icons are drawn in
`crates/ui-egui/icons/`; fonts live in `storytold/craft-fonts`, not here.

## Security

Do not open a public issue or pull request for a vulnerability — use the private
advisory described in [`SECURITY.md`](SECURITY.md).
