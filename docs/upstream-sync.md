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
Re-measured on 2026-12-28 against the then-current `main`: **26 overlapping
paths** (upstream 365 commits / 243 files past the pin; Matn ~190 paths past
it, again mostly deletions) → 4 real conflicts after the bridge. Re-measure
before each sync with
`comm -12 <(git diff --name-only <base> HEAD) <(git diff --name-only <base> upstream/main)`,
where `<base>` is the last synced upstream commit recorded in `docs/ORIGIN.md`
(= `git merge-base HEAD upstream/main`).

Structural fact (until 2026-12-28): the snapshot commit had **no merge-base**
with `upstream/main` (unrelated histories), so `git merge upstream/main` was a
tree-level merge against an empty base. Measured on 2026-12-28 that costs
**624 conflicted paths** — unmanageable, and worse, it silently re-imports
everything phase 1 deleted (files we removed and upstream never touched come
back as plain additions).

**Fixed by a history bridge:** `sync/wordcraft-20261228` starts with a content
free `git merge --allow-unrelated-histories -s ours <pin>` that makes the
snapshot commit an ancestor of Matn `main` without touching a single file
(`git diff <bridge> main` is empty). The merge base is now the last synced
upstream commit, so the same merge costs **4 conflicted paths**, and our
deletions stay deletions (they are recorded as removes against the base instead
of as absences against nothing). If a future sync suddenly conflicts in hundreds
of files, suspect the base first (`git merge-base HEAD upstream/main` must
print an upstream commit).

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
2. Check the base, then fetch and merge (merge, not rebase — Matn `main` is
   shared):

   ```sh
   git merge-base HEAD upstream/main          # must print an upstream commit (the last sync)
   git fetch upstream && git merge upstream/main
   ```

   `--allow-unrelated-histories` is no longer needed: the 2026-12-28 bridge put
   the pin into our ancestry. If `git merge-base` prints nothing, main lost the
   bridge and the merge must be re-bridged the same way, not run bare.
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
   - **Guard the deletions.** A bridge preserves what phase 1 removed only for
     paths that already existed at the base. Files upstream *added* after the
     base inside a removed area arrive as plain additions with no conflict — list
     them before committing:
     `git diff --name-status <base> upstream/main -- packaging apps .github docs/brand | grep '^A'`,
     then delete the distribution-shaped ones (`git rm`) and keep the real app
     sources. 2026-12-28: `.github/workflows/nightly-cache-cleanup.yml` deleted;
     `apps/wordcraft/src/{first_theme,start_failure}.rs` and the new
     `crates/*/src/tests/*.rs` modules kept (the app declares them).
   - **`Cargo.lock` needs a human pass.** It merges silently and can reference a
     version this tree no longer resolves (2026-12-28: upstream's
     `sha2 0.11.1` inside `wordcraft-validate` against our dependabot-bumped
     `0.11.3`). Diff the merged lock against both sides and align the version
     tags; `cargo check --locked` in CI is the confirmation, not the discovery.
4. Record the sync: update the **Last synced upstream commit** line in
   `docs/ORIGIN.md` (the snapshot pin stays as provenance), add an entry to the
   sync log below, and note new deviations in `docs/inventory/bootstrap.md`.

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

## Gate scope: the clippy decision (2026-12-28)

Decided on the first synced PR (#29), recorded here so the next sync does not
re-litigate it:

**Keep the narrow lint gate** — `cargo clippy -p wordcraft-engine
-p wordcraft-layout --locked --no-deps -- -D warnings` in `.github/workflows/ci.yml`
— and do **not** adopt upstream's `--workspace --all-targets` gate (or
`cargo xtask ci` wholesale) inside a sync. Upstream's gate is broad and runs on
whatever toolchain the `craft-common-actions` suite uses; Matn pins 1.95.0, and
the 2026-12-28 merge showed that this drift surfaces in clippy first (two
findings) while the build and `--locked` were already green. A sync PR must answer
"did upstream break our Windows build?", and a broad lint gate buries that.

Obligation that comes with the decision: **every sync must pass the narrow gate**
and fix what upstream drift introduced there — #29 did (the `collapsible_match`
in `cmd/tools/inspect.rs`, and `cognitive_complexity` 31/30 in `cmd/options.rs`,
both fixed on Matn's side; `options()` now sits at 26/30, so any further
`file.options` parameter from either side needs a reduction in the same commit).

Broadening the gate is tracked in **`#30`**, which lists what to measure
(per-crate/per-lint counts under `--all-targets`, upstream-code vs Matn-code
attribution, CI-minute cost, and whether `cargo xtask ci` is worth adopting now
that the histories are bridged) and the three acceptable outcomes: adopt broadly
after a cleanup PR, keep this scope explicitly, or add a non-blocking broad lint
leg that tightens later (the pattern `Audit (advisories)` already uses).

## Current deviations from the WordCraft tree

Full list with reasons: `docs/inventory/bootstrap.md` ("Deleted in phase 1" +
"Kept on purpose"). Summary: non-Windows packaging/CI/web distribution paths
removed; ArtCraft brand marks removed; product-facing docs rewritten
Windows-only; deletion-caused test fixes. Everything else — the editor
substrate — is identical to the **last synced** upstream commit apart from those
documented removals (that commit is `ecac50fb8` since 2026-12-28; the snapshot
pin `0b66abce` is only provenance).

## Sync log

### 2026-12-28 — `ecac50fb82e15f0bcf7c8432a2b25815ef913a2e` (365 commits, 243 files)

Upstream head "Merge main into codex/japanese-ui-reviewed-20261014". Merged on
the sync branch after the history bridge described above; re-measured overlap
26 paths (the 2026-12-26 figure of 17/0 was against a younger main).

Conflict decisions:

- `.github/workflows/cache-prune.yml` (modify/delete) — **kept our deletion**.
  It prunes the shared-gate cache this repository does not build.
- `.github/workflows/nightly-cache-cleanup.yml` — upstream's **new** file in a
  removed area, so it merged silently as an addition; **deleted** (same rule).
- `.github/workflows/ci.yml` — **kept Matn's** file whole. Upstream's changes are
  the `craft-common-actions` shared gate plus ubuntu nightly cache/issue jobs and
  a `schedule:` trigger; none applies to a self-contained `windows-latest` gate.
  The auto-merged `schedule:` hunk was dropped with the rest.
- `crates/engine/src/cmd/options.rs` — **combined**: upstream's new
  `defaultZoom` / `overrideDocumentZoom` parameters and Matn's
  `officeWorkspaceRoot` parameter sit in the same `file.options` spec string;
  everything else (the `options()` handler, `current()`, the Matn folder-setting
  test) 3-way merged clean. Neither side was overwritten.
- `xtask/src/main.rs` — **upstream, minus wasm**: their per-step timing table,
  job summary and `cargo xtask test` running the interface audit are adopted;
  Matn's removals are re-applied (no `xtask wasm` command, no wasm step in
  `cargo xtask ci`, no wasm helpers, and their new wasm test dropped with them).
- `Cargo.lock` — upstream added `chrono` + `sha2` to `wordcraft-validate`; the
  merged lock referenced `sha2 0.11.1` while this tree resolves `0.11.3`
  (dependabot), so the reference was aligned by hand. Nothing else in the lock
  needed editing; `cargo check --locked` in CI is the confirmation.

Kept from upstream as-is: `apps/wordcraft/src/first_theme.rs`,
`apps/wordcraft/src/start_failure.rs` (both declared by the app's `main.rs`),
the new `crates/*/src/tests/*.rs` modules, `crates/ui-egui/src/bullet_library.rs`,
`crates/validate/src/coreprops_timestamp.rs` and its corpus fixtures.

Matn surface re-checked after the merge: `crates/engine/src/cmd/matn*`,
`cmd/file/explorer.rs`, `crates/layout/src/tafqit.rs`, the
`office_workspace_root` preference and `matn_updates_off()` gating in
`updates_ui.rs` all present; no module declaration points at a deleted file
and every `include_str!`/`include_bytes!` target resolves.

Gate result on the sync PR (`Check (windows-latest)`, 14m10s): fmt,
`cargo check -p wordcraft -p wordcraft-cli --locked`, clippy, the Python template
converter tests and every Matn test step pass. `Audit (advisories)` stays
non-blocking, as before (pre-existing backlog, tracked separately).

**Toolchain drift shows up in clippy, not in the build.** Upstream's tree is
clippy-clean on the toolchain their shared gate uses; against Matn's pinned
`1.95.0` the merged tree failed the narrow gate with two findings:
`collapsible_match` (upstream's new `"headers"` arm in
`cmd/tools/inspect.rs` — bound the side-effecting call to a local instead of
accepting clippy's match-guard suggestion) and `cognitive_complexity` 31/30
(`cmd/options.rs`: upstream's zoom parameters + Matn's `officeWorkspaceRoot`
fill the function exactly to the ceiling). Both fixed on our side; the
`options()` reduction that worked was extracting the nested custom-dictionary
swap, **not** the parameter `match` — clippy 1.95 scores a `match` used as a
`let` initializer at zero, so that refactor bought nothing and stays only for
readability. Expect the same 1-point pressure every time either side adds an
`file.options` parameter: `options()` now sits at 26/30.

Not run locally: the sandbox has no Rust toolchain and cannot reach
crates.io, so `cargo fmt/check/test` and `cargo xtask` are the PR's
`windows-latest` CI job, exactly as in phase 1. While the gate was red the
findings were read back through the API (a temporary dispatch-only job posted
them as a PR comment), because the Actions log host is not reachable from the
sandbox; that job was reverted once the gate was green.
