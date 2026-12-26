# Phase 2 report — reverse-engineering Matn into WordCraft (slice 1)

Date: 2026-12-26. Branch: `arena/d5269a43-matn-v3` (PR #8).
Reference (behavior/spec only): `younestech31/Matn` at `f9719cb`.
Decisions: `docs/adr/0001-matn-live-session-binding.md`.
Binding map: `word-mechanisms-map.md` (same folder). Templates:
`template-migration.md` (same folder).

## Arrangements completed before the slice

1. **`Cargo.lock` regenerated, `--locked` restored.** A temporary CI workflow
   regenerated the lock without the removed `wordcraft-web` member and pushed
   it back; `ci.yml` again runs `cargo check -p wordcraft -p wordcraft-cli
   --locked` on Windows.
2. **Trial upstream sync measured**: 0 files changed on both sides since the
   pinned SHA `0b66abce…` (upstream `86b80d6b…` touches 17 engine/ui/docs files
   we did not modify). Recorded in `docs/upstream-sync.md`; the first real sync
   is expected to be mechanical — re-measure before each sync.
3. **Reference exploration**: Matn `lifecycle.py` (9 states + gates),
   `approval.py` (attestation + SHA-256), `letters.py` + `test_letters.py`
   (tafqit wording/goldens), `tokens.py` (token kinds/filters), and the 17
   official templates (fingerprints in `template-migration.md`).

## Bound in slice 1 (working, tested)

| Reference behavior | WordCraft binding | Where |
|---|---|---|
| Variable filled once, shown everywhere | Content control tag = key; `matn.fill` fills every repetition; value recorded in `matn.vars` custom property | `crates/engine/src/cmd/matn.rs` |
| Tafqit words **with digits** (amount/date/area/count/year), `nom`/`gen` | `matn.setAmount` renders words+digits into the control; canonical numeric value kept in `matn.vars` | `matn.rs` + `matn/letters.rs` (port of `ce/letters.py`, goldens carried over) |
| Approval gate (no unfilled variable) | `matn.approve` refuses while any body control shows its placeholder | `matn.rs` |
| Attestation: signer + time + SHA-256 of the document | Custom properties `matn.signer/approved_at/revision/sha256`; hash over saved `.docx` bytes (hash field blanked), recomputed by `matn.verify` on a clone | `matn.rs` |
| Freeze after approval (edit refused) | Real `review.restrict` `readOnly` enforced inside `Session::run` | `matn.rs` → `review.restrict` (`cmd/protect.rs`) |
| New revision after approval (`-R2`) | `matn.newVersion`: stop protection, clear attestation, `revision + 1`, values kept; allowed while frozen via one `always_allowed` exception | `matn.rs`, `cmd/protect.rs` |
| State inspection | `matn.status` (pure): state/revision/signer/hash/variables/unfilled/protection | `matn.rs` |

Verification: `cargo test -p wordcraft-engine --lib matn` in CI (Windows):
16 tests — tafqit goldens (exact money words, normalization incl. Arabic-Indic
digits/separators, date/area/ordinal goldens, error cases), SHA-256 NIST
vectors, save determinism, end-to-end (fill → tafqit → approve → edit refused →
verify → new revision → editable again), gate refusal, tamper detection.

## Not bound yet (gaps)

- **Template conversion**: the 17 official templates are not converted yet;
  slice 1 proves the mechanisms on a synthetic form. Pilot conversion of
  `acte.docx` is specified in `template-migration.md` (next step).
- **Office side layer**: SQLite registry (contracts, persons/parties, vault,
  audit, attestation numbering `ATT-YYYY-NNNN`) — the document carries the
  cryptographic core now; numbering/records come with the side layer.
- **Lifecycle beyond approved**: indexing (type + declared value + first party),
  official export, registration/publication/delivery/archive gates stay in the
  reference spec until the side layer lands.
- **Mandatory vs optional variables**: the approval gate is placeholder-strict;
  per-variable mandatory flags arrive with the conversion manifest.
- **Field path for tafqit**: `CardText`/`DollarText` field formats (with an
  Arabic switch) not used; slice 1 uses control display + numeric record.
- **Parties & clauses**: Repeating Section / mail-merge parties and Quick Parts
  clause library not bound yet.
- **Second freeze defense**: control `lockEdit` flags are not set by
  `matn.approve` (Restrict Editing alone currently freezes); evaluate.
- **Arabic proofing**: `review.spelling` exists; Arabic language packs are a
  separate later item.

## Phase 3 priorities

1. Pilot-convert `acte.docx` per `template-migration.md`; run the full flow on
   the real template through `wordcraft-cli` (open → status → fill/tafqit →
   approve → verify → new revision), original + fingerprint untouched.
2. Thin SQLite office layer beside the session: contract registry, lifecycle
   states/gates from the reference, attestation numbering, audit trail.
3. Conversion manifest as data (variable kinds, mandatory flags, currency/case
   per tafqit variable) consumed by the approval gate.
4. Parties (repeating section) and the clause library (Quick Parts/AutoText).
5. First real upstream sync (expected mechanical; see `docs/upstream-sync.md`).

## Constraints honored

No document-engine behavior changes outside the isolated `matn.*` module (plus
the one-line `protect.rs` allowlist exception); no new dependencies (local
SHA-256); no parallel text/XML engine; originals untouched; Windows-only CI
green with `--locked`.
