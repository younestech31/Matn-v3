# ADR 0001 — Matn properties bind inside the live `Session`

- Status: accepted (phase 2, slice 1, 2026-12-26)
- Reference implementation (behavior only): `younestech31/Matn`
  (`contract-engine/core/ce/`), never copied as runtime code.
- Binding map: `docs/reverse-engineering/word-mechanisms-map.md`.

## Context

Matn-v3 is the WordCraft substrate with the Algerian notarial office properties
bound into its existing Word mechanisms. The open document in the live `Session`
is the contract: no Markdown draft surface, no parallel text/XML token engine,
no `${…}` OOXML-scan merge as the daily editing path. The reference Matn system
has a 9-state lifecycle (إيداع → مسودة → معتمد → مفهرس → مُصدَّر → مسجَّل → مشهَر →
مُسلَّم → مؤرشف), approval by attestation (SHA-256 of the document), and tafqit
(تفقيط: amounts/dates/areas written in Arabic words **with** the digits).

## Decision

New commands in `crates/engine/src/cmd/matn.rs` (+ `matn/letters.rs`), registered
in the existing registry like every other module. No broad edits to
`crates/doc|layout|engine` internals; the only engine-surface change outside the
new module is one line in `protect.rs` (below).

| Matn concept | Binding implemented in slice 1 |
|---|---|
| Contract variable | Body content control (`w:sdt`) whose `w:tag` is the variable key. `matn.fill` sets the content of **every** control with that tag (fill once per repetition) and records the value in the `matn.vars` document custom property (a JSON object). |
| Tafqit (amount/area/count/date/year) | `matn.setAmount` renders the words **with digits** into the control (reference wording, `nom`/`gen` i'rab, Algerian month names, localized number parsing) and stores the canonical numeric value (`5888.64`, ISO date, integer) in `matn.vars`. The number is never lost in pasted text. The port is pinned by the reference golden tests. |
| Approval | `matn.approve`: refuses while any body control still shows its placeholder (or the body is empty); records `matn.state=approved`, `matn.signer`, `matn.approved_at`, `matn.revision`, and `matn.sha256` (SHA-256 of the saved `.docx` bytes with the hash property blanked, then filled in); then freezes the document with the real `review.restrict` (`readOnly`, no password). |
| Verify | `matn.verify` recomputes the hash on a clone with `matn.sha256` blanked and the save stamps (core properties, zoom) normalized away — `file.save` restamps them on every write — and compares. This relies on the DOCX writer producing identical bytes for an unchanged document — pinned by the `matn_save_is_deterministic` test; the save/reopen round trip is pinned by `matn_verify_survives_save_stamps`. |
| New revision (`-R2`) | `matn.newVersion`: stops the protection (via `review.restrict stop`), clears the attestation properties, bumps `matn.revision`, keeps variable values. It is added to `always_allowed` in `protect.rs` — stopping an unpassworded restriction is already possible for anyone through `review.restrict`, and this is the office layer's disciplined path to do it. |
| Status | `matn.status` (pure): state, revision, signer, approval time/hash, recorded variables, unfilled tags, protection mode. |

SHA-256 is implemented locally in `matn.rs` (constants generated exactly from the
primes; NIST vectors in tests) so the slice adds **no dependency** and no
`Cargo.lock` churn. The workspace already carries `sha2` elsewhere; switching to
it is a later, optional cleanup.

## Deviations from the reference (deliberate, recorded)

- **Attestation numbering** (`ATT-YYYY-0001`, `-R2`, pre-index `D` tags) and the
  SQLite office record (persons, vault, audit) are **not** faked inside the
  document; they belong to the future office side-layer. The document carries
  signer/time/revision/hash, which is the cryptographic core of the attestation.
- **`matn.newVersion` transforms the session document in place** (the user
  saves-as the new revision file). The reference copies the working file; file
  copying belongs to the office layer, not the editor session.
- **The approval gate is placeholder-strict**: any control still showing its
  placeholder blocks approval. Mandatory/optional variable metadata (the
  reference has mandatory flags) arrives with the template-conversion manifest.
- **The hash covers the saved bytes including the custom properties** (with the
  hash field blanked and the save stamps normalized away: `file.save` restamps
  core properties/zoom on every write, and the attestation must survive that).
  The reference hashes the exported file and keeps the
  attestation in SQLite beside it; here the document must be self-verifiable.

## Consequences / next

- Template conversion (17 official templates, originals preserved by
  fingerprint) is specified in `docs/reverse-engineering/template-migration.md`;
  the pilot (`acte.docx`) converts `${…}` tokens to tagged controls once, at
  migration time — token scanning never becomes the daily editing path.
- The field-format tafqit path (`\* CardText`/`DollarText`, Arabic switch) is
  evaluated later; slice 1 uses the control display + `matn.vars` numeric record,
  which already satisfies "words with numbers, value retained".
- Lifecycle beyond drafted/approved (indexing, official export, registration…)
  and the SQLite office layer are phase 3.
