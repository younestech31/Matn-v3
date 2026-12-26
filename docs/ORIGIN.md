# Origin — Matn-v3 is a fork of WordCraft

- **Source repository:** https://github.com/storytold/wordcraft
- **Source branch:** `main`
- **Source commit (SHA):** `0b66abce45518e544b049e0ba55c3a2dcec84da6`
  ("Merge #12104 into main", 2026-12-26 14:00:07 +0000)
- **Snapshot taken:** 2026-12-26, as a clean copy of that commit's tree
  (upstream `.git` history not imported; this commit is the provenance pin).
- **Target repository:** https://github.com/younestech31/Matn-v3
- **License of the source:** MIT OR Apache-2.0 — `LICENSE-MIT`, `LICENSE-APACHE`,
  `NOTICE` and `ATTRIBUTION.md` are kept unchanged in this repository.

Matn-v3 forks WordCraft as the editor substrate; Matn features will bind to Word mechanisms inside the live Session.

## What "fork" means here

- The editor substrate — document model, layout, DOCX reader/writer, fields,
  content controls, Restrict Editing, proofing, mailings, ribbon UI, CLI — is
  WordCraft's code, kept behaviorally unchanged in phase 1 except for the
  deletions needed to make Windows the only distribution target
  (see `docs/inventory/bootstrap.md`).
- Internal crate/binary names (`wordcraft-*`, `wordcraft.exe`) are retained for
  now; renaming is planned, not done, in `docs/inventory/rename-plan.md`.
- **ArtCraft marks:** the ArtCraft name/wordmark/logotype files that upstream
  ships under `docs/brand/` were removed, as the brand license
  (`docs/brand/LICENSE-brand.txt`) requires of forks/distributors of modified
  versions. This repository may say in plain text that it is based on WordCraft
  by the ArtCraft team; it must not present itself as an ArtCraft product.
  Matn's own identity will replace the placeholder iconography in a later phase.
