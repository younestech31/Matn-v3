# Phase 2 report — reverse-engineering Matn into WordCraft (closed)

Date: 2026-12-26. Branch: `arena/2c56190a-matn-v3` (from merged slice 1 /
pilot, PR #9). Reference (behavior/spec only): `younestech31/Matn` at
`f9719cb`. Decisions: `docs/adr/0001-matn-live-session-binding.md`, closed by
`docs/adr/0002-tafqit-fields-external-fingerprint.md` (wins on conflict).
Binding map: `word-mechanisms-map.md`. Templates: `template-migration.md`.

## Arrangements completed before the slice (unchanged)

1. **`Cargo.lock` regenerated, `--locked` restored** (temporary CI workflow;
   `ci.yml` runs `cargo check -p wordcraft -p wordcraft-cli --locked`).
2. **Trial upstream sync measured**: 0 files changed on both sides since the
   pinned SHA; recorded in `docs/upstream-sync.md`.
3. **Reference exploration**: `lifecycle.py` (9 states + gates),
   `approval.py` (attestation + SHA-256 of the produced DOCX),
   `letters.py` goldens, `tokens.py`, the 17 official templates.

## Phase 2 closing — bound and tested

| Reference behavior | WordCraft binding | Where |
|---|---|---|
| One value, shown everywhere | Content-control tag = key; `matn.fill` fills every repetition. **The control content is the value** — `matn.status` reads it back from the document (manual edit → save → reopen stays consistent). The slice-1 `matn.vars` JSON duplicate was removed. | `cmd/matn.rs` |
| Tafqit words **with digits**, `nom`/`gen`, amount/area/count/year/date | A **native field**: `{ =5888.64 \* MatnAmount }` inside the control. The instruction carries the source value; the cached result is the display. New `NumFormat` Arabic variants + `\* Matn…` switches evaluated by `wordcraft-layout::tafqit` (moved from `letters.rs`, which keeps parsing + goldens and delegates). Editing the field source + `references.updateFields` recomputes the words. Documented Word deviation (ADR-0002): Word preserves instruction + cached result and would fall back to digits on update. | `layout/src/tafqit.rs`, `layout/src/fields.rs`, `doc/src/section.rs`, `engine/src/cmd/table_formula.rs`, `cmd/references/fields.rs`, `cmd/matn.rs` |
| Approval gate | `matn.approve` reads the **template manifest** (variables, kinds, mandatory flags): refuses an empty contract, a mandatory variable missing/empty/still a placeholder, a tafqit variable whose field is not a valid field of the declared kind/case, or an invalid state. Fallback control scan only for synthetic documents. | `cmd/matn.rs` (`approve_gate`) |
| Attestation (who/when/which bytes) | Fingerprint is **external**: approval freezes, writes the file through `file.save`, hashes the **actual final bytes**, and records contract + revision + path + SHA-256 + attestation number (`ATT-YYYY-NNNN[-Rn]`) in SQLite. The document carries contract/approval ids, signer and time only. `matn.verify` hashes the real file bytes against the record. Integrity hash ≠ legal signature. | `cmd/matn.rs`, `cmd/matn/office.rs` |
| Freeze after approval | **Session-level invariant** (ADR-0002 §3): while `matn.state = approved`, `Session::run_command` refuses every mutation — protection stop, `edit.undo`/`edit.redo`/`edit.undoTo` (pure specs that never reach `check_before`) included — on UI/CLI/MCP/control-channel alike; `cmd/protect::check_before` carries the same guard for mutating specs and `greyed_out` greys the ribbon. Sole exception: `matn.newVersion`. Reads, save, status, verify and office commands stay available. `file.save` never restamps an approved document, so the fingerprinted bytes are the shipped bytes. Variable controls also get `lockEdit`/`lockDelete` at approval. | `session/run.rs`, `cmd/protect.rs`, `session/history.rs` (`stamp_save`) |
| New revision after approval (`-R2`) | `matn.newVersion` transforms a **clone** (attestation cleared, revision + 1, controls unlocked, protection lifted), writes it as a **new working-copy file** and adopts it. The approved original file and its SQLite record are untouched and keep verifying; the office contract takes the reference side hop back to `DRAFTED`. | `cmd/matn.rs` |
| Office registry + lifecycle | One local SQLite sidecar in the engine (`matn/office.rs`, rusqlite bundled, `PRAGMA user_version` migrations, file-access gateway for all other reads): contracts, parties, approvals, audit — **no contract text**. Nine states `DEPOSIT → … → ARCHIVED` with the reference gates (indexing: approved + type + declared value + ≥1 party; export: approved + indexed + hash valid; registration/publication/delivery/archive refs). Commands `matn.contract`, `matn.transition`, `matn.officeStatus` are pure beside the document. | `cmd/matn/office.rs`, `cmd/matn.rs` |

Real-template MVP (`assets/templates/matn/acte.docx` + manifest, original
untouched): controls match the manifest exactly → manifest gate refuses a
partial fill → fill (repeated tags included) → year tafqit as a native field
→ approve → external fingerprint verifies → freeze refusals → R2 is a new
file, R1 bytes/record unchanged → R1 reopens approved and verifies →
lifecycle indexed/exported. Pinned by `pilot_acte_template_acceptance`.

## Defects found by the closing diagnostics (all fixed)

- Rust 2024 reserves `gen`: a tafqit test binding broke rustfmt parsing (the
  first diag `fmt` failure); renamed. The new `NumFormat` variants also needed
  arms in the `ooxml()` name mapping (extension names, outside `ALL`).
- `tafqit::date_words` shadowed its `day` parameter with the ordinal text, so
  the ISO parenthetical printed the Arabic day word; caught by the ported
  layout tests, fixed at the core (`letters.rs` delegates there).
- `edit.undo`/`edit.redo` are pure specs: the first freeze test showed redo
  *succeeding* on an approved document. The invariant moved up into
  `Session::run_command` (above), covering pure undo/redo explicitly.
- The architecture tests (`file_access`, hostile-params) proved the first cut
  touched the filesystem directly and defaulted the sidecar into the working
  directory. Reads now go through the `crate::io` gateway and the office path
  never defaults into the cwd (param → env → beside the document/approved
  file → refuse).

## Verification evidence

Windows (`windows-latest`) temporary diag workflow (removed at close; its
push-back logs were read from the branch):

- `cargo fmt --all` exit 0; `cargo check -p wordcraft-layout -p
  wordcraft-engine` exit 0.
- `cargo test -p wordcraft-layout`: 1226 passed (incl. the tafqit goldens:
  amount/area/count/year/date words with digits, `nom`/`gen`).
- `cargo test -p wordcraft-engine --lib`: 2409 passed, **1 failed** —
  `cmd::packs::tests::swiss_german_and_portugal_portuguese_keep_their_languages_rules`
  (“German hyphenates Zusammenarbeit”: language-pack data absent on the
  runner), in code phase 2 does not touch; it failed identically in the first
  full-suite diag run. The layout suite shows the same class of pre-existing
  environment failures (4 hyphenation-pattern tests). The permanent CI gate
  (`ci.yml`: fmt check, `cargo check --locked` for the desktop app + CLI,
  `cargo test --locked -p wordcraft-engine --lib matn` — 21 Matn-module
  tests, all passing) is unaffected by them.
- Matn tests pin: repeated-tag fill, tafqit kinds + `nom`/`gen` + errors,
  field source edit → `updateFields` → recomputed words, field survival
  across save/reopen, manual edit → status after reopen (no stored copy),
  approval freeze across insert/fill/setAmount/undo/redo/unprotect/
  control-properties, tamper detection against the SQLite record, approved
  save byte-identical (no restamp), R1/R2 file + record isolation, lifecycle
  indexing/export gates and refs, the manifest gate, and the real-template
  pilot flow.

## Not tested / remaining

- **Visual check in Microsoft Word** of the converted pilot and of an
  approved file (Word shows the cached tafqit result and preserves the
  instruction; its own field update falls back to digits — ADR-0002). No Word
  instance is available in CI.
- **The other 16 templates** are not converted (one at a time, each with its
  manifest and fingerprint check; `copie_acte.docx` is the identical original
  as `acte.docx`).
- **Full-suite environment failures** above (hyphenation/language packs) —
  pre-existing on the runner, untouched by phase 2.
- Map-only mechanisms (per `word-mechanisms-map.md`): Quick Parts clause
  library, Repeating Section parties + Mail Merge, Arabic proofing packs.

## Out of scope (unchanged)

All 17 templates at once, a Python port, OOXML rewriting, separate
editors/engines, accounting/RBAC/cloud/vault/biometrics, non-Windows targets.

## Phase 3 priorities

1. Convert the remaining templates one by one (manifest + acceptance each).
2. Parties in the document (Repeating Section) + clause library (Quick
   Parts), office parties already recorded in SQLite.
3. First real upstream sync (expected mechanical; re-measure first).
4. Word visual pass on the pilot fleet; Arabic language packs for proofing.
