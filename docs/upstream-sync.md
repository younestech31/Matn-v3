# Upstream sync — staying close to storytold/wordcraft

Matn-v3's **product** is Windows desktop only. Its **source tree** is a fork of
WordCraft that we intend to keep syncable with upstream
<https://github.com/storytold/wordcraft> for as long as that stays cheaper than
maintaining a severed fork. This file is the sync contract.

## Decision record (2026-12-26)

Phase 1 imported WordCraft as a clean snapshot at
`0b66abce45518e544b049e0ba55c3a2dcec84da6` (see `docs/ORIGIN.md`) and removed
the non-Windows packaging/CI/web distribution paths. A "clean re-fork with full
history" was considered and **deferred** in favour of *keep + light improvement*:
the tree is left as-is (Windows CI green), and we pay a bounded, documented
merge cost later instead of re-founding a working baseline now.

Revisit the re-founding decision only if a real trial sync proves the cost
unmanageable — specifically, if `git merge upstream/main` conflicts in
`packaging/`/`.github/workflows/` cannot be resolved mechanically by the rules
below. Do not pre-emptively rewrite the base.

Trial measurement (2026-12-26, no branch created): files changed on *both*
sides since the pinned SHA = **0** (Matn changed ~134 paths, mostly deletions;
upstream changed 17 paths, all in engine/ui/docs areas we did not touch).
The first real sync is therefore expected to be mechanical today — re-measure
before each sync with
`comm -12 <(git diff --name-only <pin> HEAD) <(git diff --name-only <pin> upstream/main)`.

Known structural fact: the snapshot commit has **no merge-base** with
`upstream/main` (unrelated histories). The first real sync is therefore a
tree-level merge (`git merge --allow-unrelated-histories`), not a fast-forward.
That is accepted for now; the conflict rules below are how it stays manageable.

## Remotes (per clone — run once)

```powershell
git remote add origin https://github.com/younestech31/Matn-v3.git   # Matn-v3, where we push
git remote add upstream https://github.com/storytold/wordcraft.git # WordCraft, read/fetch only
```

Never push to `upstream`.

> `gh` gotcha in a clone with both remotes: bare `gh pr <n>` may resolve
> against `upstream` (storytold/wordcraft) instead of Matn-v3. Always pass
> `--repo younestech31/Matn-v3` explicitly (e.g. `gh pr checks 1 --repo
> younestech31/Matn-v3`) before merging anything.

## Sync procedure

1. Branch from current Matn `main`:
   `git checkout -b sync/wordcraft-YYYYMMDD` (date = sync date).
2. Fetch and merge (merge, not rebase — Matn `main` is shared):
   `git fetch upstream && git merge upstream/main`
   (first time only: add `--allow-unrelated-histories`).
3. Resolve conflicts by area, not by file-by-file taste:
   - `crates/doc`, `crates/docx`, `crates/layout`, `crates/engine`,
     `crates/ui-egui`, `apps/wordcraft*`: **take upstream**, unless the hunk is a
     Matn binding (a `matn.*` command or its registration) — see the isolation
     rule below.
   - `packaging/`, `.github/workflows/`: **keep Matn's Windows-only shape**
     (only `packaging/windows/`; only the `windows-latest` `ci.yml` /
     `packaging-lint.yml`). Resolve by keeping our deletions; do not re-import
     upstream release/nightly/macOS/Linux/FreeBSD/web workflows.
   - `README.md`, `docs/releasing.md`, `AGENTS.md` (Matn section), `docs/ORIGIN.md`,
     `docs/inventory/`, `docs/reverse-engineering/`, this file: **keep Matn's**.
   - `Cargo.toml` workspace members: keep the explicit Windows-only member list;
     do not restore the browser app to default members (see bootstrap inventory).
4. Bump the pinned SHA in `docs/ORIGIN.md` to the upstream commit just merged,
   and note the sync in `docs/inventory/bootstrap.md` deviations if new ones appear.

## Isolation rule (what makes syncs cheap)

- Matn logic lives **only** in `matn.*` commands and clearly-isolated Matn
  modules/crates. It binds to Word mechanisms inside the live `Session`
  (see `docs/reverse-engineering/word-mechanisms-map.md`).
- **No broad edits** to `crates/doc`, `crates/layout`, `crates/engine` internals.
  A binding may register new commands and call existing APIs; if it truly needs
  a substrate change, the change should be minimal, upstream-shaped, and
  called out in the sync branch description so the next merge sees it coming.
- No parallel text/XML/symbol engines (no private tafqit/field-control logic
  outside the existing field/control machinery).

## Test checklist after every sync (before merging the sync branch)

On Windows (CI `windows-latest` is the gate; run locally first if possible):

- [ ] `cargo check -p wordcraft -p wordcraft-cli`
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo xtask layers` and `cargo xtask assets`
- [ ] Targeted tests for touched mechanisms, e.g.
      `cargo test -p wordcraft-engine -p wordcraft-doc -p wordcraft-docx -p wordcraft-layout`
      (fields, content controls, Restrict Editing, mailings, quick parts)
- [ ] Matn's own tests, once phase 2 adds `matn.*` commands
- [ ] Confirm no workflow step publishes non-Windows artifacts or references
      `APPLE_*`/notarization/Linux-signing/Flatpak (grep `.github/workflows/`)
- [ ] Confirm `packaging/` still contains only `windows/`

## Current deviations from the WordCraft tree

Full list with reasons: `docs/inventory/bootstrap.md` ("Deleted in phase 1" +
"Kept on purpose"). Summary: non-Windows packaging/CI/web distribution paths
removed; ArtCraft brand marks removed; product-facing docs rewritten
Windows-only; deletion-caused test fixes. Everything else — the editor
substrate — is byte-identical to the pinned upstream snapshot apart from those
documented removals.
