# Template migration — the 17 official Matn templates

Status: **pilot executed** (`acte.docx` converted 2026-12-26 via
`tools/matn/convert_template.py`; the remaining 16 follow one at a time).
Reference originals: `younestech31/Matn` →
`contract-engine/assets/templates/matn/` (commit `f9719cb`).
Decisions: `docs/adr/0001-matn-live-session-binding.md`.

## Principle

The 17 official templates are preserved **byte-for-byte** until a documented
conversion. Conversion never edits an original in place: it produces a *new*
file plus a transformation record (manifest). The token syntax of the reference
(`${name}`, `{$name}`, `{name}`, `[name]`, filters after `|`, control tokens
`block`/`clause`/`if:`/`each:`/`req:`) is scanned **once, at migration time**,
as a specification — it never becomes the daily editing path in Matn-v3, where
the converted variables are content controls inside the live `Session`.

## Fingerprints of the originals (SHA-256, do not modify)

Verify before any conversion: `sha256sum <file>` must match this table
(recomputed from the reference commit above; `acte.docx` and `copie_acte.docx`
are byte-identical, so the pilot conversion below covers both).

| File | Bytes | SHA-256 |
|---|---:|---|
| `acte.docx` | 18,316 | `32f6791dd7d65aaf0f50d18963d51b3c983403851191a112d81c75df9647e3c8` |
| `attistation.docx` | 22,436 | `1d849b03133b01444ab7bc06dee51a24d09e4426bfab96655322dac26d05d08f` |
| `boal.docx` | 7,979 | `96c49aea9ee58807face224691bdacbbbca6680f4bcd7b22d20877a096ea53c2` |
| `br4bis.docx` | 22,771 | `e364cfb4b1d9bfe39cdd6c5867a21d4fb3695e3d0d350edf69363e4923f8ce0b` |
| `bulletin_versement.docx` | 16,692 | `b4fc92aa9ffca8c3eca4a37d16efd9057e24ff5a336113899b58ec17df27d0d5` |
| `copie_acte.docx` | 18,316 | `32f6791dd7d65aaf0f50d18963d51b3c983403851191a112d81c75df9647e3c8` |
| `extrait.docx` | 21,087 | `482da140c4e6ad697aac0d297039fa008ba4cc540061ef6f2adcc935f4962525` |
| `extrait_donation.docx` | 24,520 | `6ee8f38f27abc37a8680bcd788dfbedac68aca642e92d65828c5b4b13ea27260` |
| `extrait_location.docx` | 32,669 | `8e40ddea3a49acf6234a0ca1df093afeb5348d311c1de59b72e5f9c28d1bb353` |
| `fiche_versement.docx` | 16,703 | `d49d9c8698f7a9d469ba88e309b997f12391b26a11264b25db79432d3ba7e906` |
| `fiche_versement_ar.docx` | 17,826 | `81d58ff3e37ce141e5c032b9de68ff2843568b04538c3b6d6cf68f014b3267b8` |
| `fiscale.docx` | 19,028 | `85fb7ae007edcece9aba0515dfcc5d2495a71a68dc0ec2ae25c423a67f8d902f` |
| `hypoth.docx` | 25,857 | `b97dfb8558616ed11c87ef24950cf11ed3b860e10932d06bc76439063060c5f3` |
| `proce_verbal.docx` | 25,218 | `d3bb22b0123e00b9fb2ef0f77439394877cd25743ddafe202efc0b4f7fb7a0d8` |
| `publication.docx` | 21,750 | `650ed5ab5440f5a7a9c2151288e54ba862e40f21fb861d43ce5037c221be1fd3` |
| `recu_compta.docx` | 17,323 | `6670c188143b6cdb5d3c765c651b0d782d105e4ca1876413a996c39eec03dfc9` |
| `recu_depot.docx` | 23,042 | `ce38ba91f52770fb40e490d913ce58cbcb2baa898df9edd4298eb3ee6e8ae887` |

## Conversion procedure (per template)

1. **Fingerprint** the original and confirm it against the table above.
2. **Inventory the tokens** machine-readably: every `${…}`/`[…]`/`{…}`
   occurrence, its filter (`amount_letters`, `date_letters`, `area_letters`,
   `number_letters`, `*_words_with_digits`, `=gen` variants, …) and every
   control token (`block`, `clause`, `if:`, `each:`, `req:`). Unresolved or
   leftover tokens are errors, never silently emptied (reference rule).
3. **Build the converted copy**: each variable occurrence becomes a body
   content control whose `tag` is the canonical variable key (repeated
   occurrences get the same tag — `matn.fill` fills each repetition).
   Tafqit-filtered variables are tagged controls whose manifest entry records
   `kind` (`amount|area|count|date|year`), `case` (`nom|gen`) and `currency`,
   so `matn.setAmount` reproduces the words-with-digits display exactly.
   Registry clauses (`block`/`clause`) become Rich Text controls / Quick Parts
   candidates; `if:`/`each:` conditions are recorded in the manifest for the
   office layer (slice 1 does not evaluate them).
4. **Write the manifest** beside the converted file: template name, original
   fingerprint, converted-file fingerprint, per-variable
   `{tag, kind, case, currency, mandatory, occurrences}`, and the token
   inventory from step 2. The manifest is the transformation record that makes
   the conversion auditable and reversible to the original.
5. **Acceptance**: open the converted copy in WordCraft; `matn.status` must
   list exactly the manifest variables as `unfilled`; fill them
   (`matn.fill` / `matn.setAmount`); `matn.approve` must succeed and
   `matn.verify` must report `valid: true` (including after the approved file
   is saved and reopened — the digest normalizes `file.save` stamps); the
   approved file must reopen in
   Word as a normal restricted document. Keep original + converted +
   manifest together; never overwrite the original.

## Pilot (executed 2026-12-26)

`acte.docx` converted with `tools/matn/convert_template.py` (stdlib-only,
fail-safe: unsupported syntaxes or ambiguous runs abort the conversion):

- converted copy: `assets/templates/matn/acte.docx`
  (SHA-256 `dfa18a27660b945490cb447bc1476030a8168e59324eb569aff3425c156770bd`,
  15,844 bytes; the original `32f6791d…` above is untouched — hash-verified);
- manifest: `assets/templates/matn/acte.manifest.json` — 12 tokens inventoried,
  10 variables (one occurrence each; `anne2lettre_acte` kind `year`, the rest
  text, all mandatory); `${block}` became one block Rich Text control
  (`tag=block`) around the titre/clause paragraphs, whose own tokens became
  tagged controls inside it;
- acceptance evidence: `docs/reverse-engineering/pilot-acceptance/` (CLI logs,
  scripts, approved R1 and revised R2 outputs). `matn.status` listed exactly
  the 10 manifest variables as unfilled; fill + `matn.setAmount` (year) +
  approve + verify passed; editing the approved file was refused (frozen);
  `matn.newVersion` → fill → re-approve → verify passed, and the saved R2 file
  reopens approved with `matn.verify` still `valid: true`. The engine test
  `pilot_acte_template_acceptance` pins the same flow in CI.

One real bug surfaced and was fixed in `matn.rs` during the pilot: `file.save`
restamps core properties/zoom on every write (as Word does), so a digest over
unstamped bytes verified in-session but not after save/reopen. The approval
digest now normalizes those stamps away (`attestation_digest`), on both sides.

`copie_acte.docx` is the identical original, so its conversion produces the
same document bytes under its own manifest when its turn comes. Convert the
remaining templates one by one (each with its own manifest), never in bulk.

## Out of scope here

Porting the reference merge engine, converting all templates at once, and any
runtime `${…}` substitution. The converted templates are ordinary Word files;
after conversion, WordCraft's own controls/rich text are the only mechanisms.
