# Origin — Matn-v3 is a fork of WordCraft

- **Source repository:** https://github.com/storytold/wordcraft
- **Source branch:** `main`
- **Provenance pin (snapshot):** `0b66abce45518e544b049e0ba55c3a2dcec84da6`
  ("Merge #12104 into main", 2026-12-26 14:00:07 +0000)
- **Snapshot taken:** 2026-12-26, as a clean copy of that commit's tree
  (upstream `.git` history not imported at bootstrap).
- **Last synced upstream commit:** `ecac50fb82e15f0bcf7c8432a2b25815ef913a2e`
  ("Merge main into codex/japanese-ui-reviewed-20261014", 2026-12-28 19:36:49
  +09:00) — 365 commits / 243 files past the snapshot pin, merged on
  `sync/wordcraft-20261228`; see the sync log in `docs/upstream-sync.md`.
- **History is bridged:** the snapshot commit `0b66abce` is an ancestor of Matn
  `main` through a content-free `-s ours` merge, so `git merge-base main
  upstream/main` now exists and every sync is a real 3-way merge against the
  last synced upstream commit (previously the tree had no merge-base, which made
  an unbridged merge collide on 624 paths).
- **Target repository:** https://github.com/younestech31/Matn-v3
- **License of the source:** MIT OR Apache-2.0 — `LICENSE-MIT`, `LICENSE-APACHE`,
  `NOTICE` and `ATTRIBUTION.md` are kept unchanged in this repository.

Matn-v3 forks WordCraft as the editor substrate; Matn features will bind to Word mechanisms inside the live Session.

## Sync policy: Windows-only product, syncable tree

Matn-v3 is a **Windows-only product** built on a source tree that we intend to
keep syncable with upstream WordCraft for as long as that remains cheaper than
a severed fork. The phase-1 snapshot deliberately diverged from upstream in
the non-Windows distribution paths (`packaging/` for macOS/Linux/FreeBSD/web,
their CI/release workflows, and the browser app) — that divergence is
intentional and documented in `docs/inventory/bootstrap.md`. It is **not** a
claim that Matn-v3 is a final, severed copy of WordCraft: WordCraft is alpha
and moves weekly, and `docs/upstream-sync.md` records how updates are fetched
(`upstream` remote), merged on `sync/wordcraft-YYYYMMDD` branches, and tested
on Windows afterwards. Matn logic must stay isolated in `matn.*` commands so
those merges stay cheap; broad edits to `crates/doc|layout|engine` are out of
policy.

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
