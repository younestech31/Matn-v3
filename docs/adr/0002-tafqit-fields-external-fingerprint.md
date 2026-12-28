# ADR-0002 — Tafqit as native fields, external approval fingerprint, approval invariant

Status: accepted (phase 2 closing). Extends `0001-matn-live-session-binding.md`;
where the two disagree, this one wins (source of truth, fingerprint, gate).

**Authority note (YOU-210):** §3's reading of approval state from the
`matn.state` DOCX property and §4's in-document property list are superseded
by `0004-office-database-is-approval-authority.md` — the office database is
the sole approval authority and the DOCX carries only a locator
(`matn.contract_id` + `matn.revision`). The fingerprint mechanics, the
approval gate, the recoverable approval protocol and the Session-freeze
shape below otherwise stand.

## Context

Slice 1 bound Matn variables to content controls and tafqit to a one-shot text
write, with the canonical value duplicated in a `matn.vars` JSON custom property
and the approval SHA-256 stored inside the document (computed with the hash field
blanked). Three defects follow:

1. A manual edit inside a control desynchronizes `matn.vars` — two truths.
2. The displayed Arabic words are a pasted text run; changing the amount cannot
   re-derive them through `references.updateFields`.
3. The in-document hash is not the hash of the final file (its own field is
   excluded, and `file.save` restamps core properties on every write).
   And `review.restrict` stop was always allowed, so the freeze could be lifted
   without `matn.newVersion`.

## Decisions

### 1. One source of truth per variable

- Plain-text variables: the **content-control content is the value**.
  `matn.status` reads it back from the document (`control_text`), never from a
  stored copy. The `matn.vars` JSON property is no longer written.
- Tafqit variables: the **field instruction carries the source value** and the
  field result is the display (see 2). Nothing numeric is stored anywhere else.

### 2. Tafqit is a field format switch, evaluated natively

New `NumFormat` variants in `wordcraft-doc` (`ArabicAmount`, `ArabicAmountGen`,
`ArabicArea`, `ArabicAreaGen`, `ArabicCount`, `ArabicCountGen`, `ArabicYear`,
`ArabicDate`, `ArabicDateGen`), selected by WordCraft-extension general switches
`\* MatnAmount`, `\* MatnAmountGen`, `\* MatnArea`, `\* MatnCount`, `\* MatnYear`,
`\* MatnDate` (and `Gen` forms) on a formula field, e.g.
`{ =5888.64 \* MatnAmount }` inside the variable's content control.
The linguistic core moved to `wordcraft-layout::tafqit` (pure wording);
`cmd/matn/letters.rs` keeps parsing/normalization and delegates the wording there,
and the native evaluator (`cmd/table_formula::format_switches`, used by
`references.updateFields`) calls the same core — so a value set by
`matn.setAmount` and the same field re-evaluated later always agree.
`update_fields_in` also re-evaluates these fields in the body (outside tables),
where previously only table-cell formulas were refreshed.
Source encoding in the instruction: amount/area as the canonical decimal literal,
count/year as integers, date as `YYYYMMDD`.

Deviation from stock Word fields (documented here as required): Word does not
know the `\* Matn…` switches. It displays the cached result and preserves the
instruction; a field update inside Word falls back to the digits. Approved
documents are frozen read-only, so the cached Arabic result is what ships.
This is preferable to a parallel engine: inside WordCraft the words are a true
evaluation result with a retained numeric source.

### 3. Approval is an invariant of `Session::run`

`cmd/protect::is_approved` reads the document-linked state (`matn.state` custom
property). When approved, `check_before` refuses every mutating command except
`matn.newVersion` — including `review.restrict` stop, `edit.undo`/`edit.redo` —
on every entry point (ribbon, CLI, MCP, control channel), because they all
dispatch through `Session::run`. Pure queries, saving and the Matn read/verify
commands stay allowed. Office commands are pure (they never mutate the document
model), so lifecycle transitions can run beside an approved document.
`file.save` does not restamp an approved document (it stamps every other save,
as Word does), so the bytes that were fingerprinted are the bytes that ship.
At approval, variable controls also get `lockEdit`/`lockDelete` (second defense
behind Restrict Editing); `matn.newVersion` lifts both on the new copy only.

### 4. The fingerprint is external (SQLite), over the final file bytes

The document carries `matn.contract_id`, `matn.approval_id` (attestation number
`ATT-YYYY-NNNN`), `matn.signer`, `matn.approved_at`, `matn.revision` — never the
final hash. Approval completes the freeze and stamps, serializes the document,
hashes those exact bytes with SHA-256, and records hash + contract + version +
file path in the office SQLite layer. `matn.verify` hashes the **actual file
bytes** (the saved path, when known) against that record. This hash is file
integrity, not a legal digital signature; the two are not conflated.

**Recoverable approval protocol (YOU-209).** There is no cross-resource
transaction between the DOCX file and SQLite, so approval is ordered: freeze,
write a pending sibling (`<stem>.pending.docx`), hash its on-disk bytes, record
the approval in one SQLite transaction, then promote the pending bytes to the
final path atomically. A record failure leaves only the pending file — never a
final approved-labelled file without its record — and restores the session
untouched; a promotion failure compensates by deleting the approval row. After
any interruption, restart finds one consistent state and `matn.verify` remains
the arbiter.

### 5. Office layer: one SQLite sidecar in the engine

`cmd/matn/office.rs` (rusqlite, bundled) beside the session: contracts, parties,
approvals, audit log; schema migrations via `PRAGMA user_version`; the nine
lifecycle states with gated transitions (indexing and official export gates in
the reference). No contract text is copied into SQLite — the DOCX stays the
editorial truth. Single user/office, local Windows, no sync.

### 6. New version = new working copy

`matn.newVersion` transforms a clone (attestation cleared, revision + 1, controls
unlocked, protection lifted), optionally writes it to a **new** path, and makes
the clone the session document. The approved file on disk and its SQLite approval
record are untouched; the previous revision remains verifiable. `newVersion`
refuses any existing file at the chosen path, and when the approved revision
is office-linked it propagates every office open/transition/audit failure,
adopting the copy only after the record succeeds (a database failure removes
the just-written copy) — YOU-211.

### 7. Approval gate reads the template manifest

`matn.approve` takes the template manifest (path or inline JSON — the conversion
record beside each converted template): variables, kinds (text or tafqit
kind/case), mandatory/optional. Approval refuses on: no real contract content,
a mandatory variable missing/empty/still showing its placeholder, a tafqit
variable without a valid field source of the manifest's kind/case (a present
tafqit variable with an invalid field refuses even when optional), a control
the manifest declares neither as a variable nor as a structure
(template/document mismatch), or an invalid document/contract state. Without a manifest it falls back to the slice-1
control scan (synthetic documents only); converted templates always pass one.

**Which words count as current (money and area).** The gate compares the field's
cached result against the words the source computes now, but money and area have
two honest readings of the same source: the native evaluator's, which is floating
point (Word table formulas are), and `matn.setAmount`'s, which parses the decimal
exactly. They agree up to about 9 × 10¹³ dinars and drift by a cent or two above
it — so an amount the command had just written could be refused as
"invalid tafqit field" and never approved (the reference's own maximum,
`999999999999999.99`, was one of them). The gate therefore accepts either
reading: the exact-cents wording (`letters`, what `setAmount` writes and what
`references.updateFields` leaves alone while the field is unlocked) or the
evaluator's. A display matching neither is still refused, so a stale or
hand-edited result cannot freeze under a valid-looking source.
