# Bootstrap inventory — WordCraft → Matn-v3 (phase 1)

Snapshot source: `storytold/wordcraft` `main` @
`0b66abce45518e544b049e0ba55c3a2dcec84da6` (2026-12-26). See `docs/ORIGIN.md`.
Substrate since the 2026-12-28 sync: upstream `ecac50fb82e15f0bcf7c8432a2b25815ef913a2e`
(365 commits past the snapshot pin) — the deletions listed here were re-asserted
against it, so they still describe the tree. Sync log: `docs/upstream-sync.md`.
Goal of this phase: copy + clean + Windows-only baseline. No Matn logic added.

## Folder structure (upstream, before cleanup)

```
apps/            wordcraft (desktop), wordcraft-cli, wordcraft-web (DELETED)
crates/          geom · doc, fonts · layout, docx, docbin, formats · render,
                 pdf · engine · mcp, zotero · ui-egui · control-key, validate
packaging/       windows/ · macos/ · linux/ · freebsd/ · web/  (+ shared nightly scripts)
xtask/           cargo xtask … (layers, assets, parity, ci, wasm, …)
.github/         workflows/ (14 files) + dependabot.yml + nightly signing policy/key
docs/            architecture, releasing, brand/, parity/plans/progress/specs, images/
assets/          app-icon/, fonts/
corpus/docx/     README only (fixtures live in the crates' own tests)
```

## Distribution targets upstream, and where they were defined

| Target | Artifacts | Defined in |
|---|---|---|
| Windows | `.msi` + portable `.zip` (x64/x86/arm64), Azure/cert signing | `packaging/windows/*`, `.github/workflows/release.yml`, `nightly-build.yml` (windows job), `windows-arm64.yml`, `docs/releasing.md`, README |
| macOS | `.app` in `.dmg` (+ CLI zip), Developer ID + notarization | `packaging/macos/*`, `release.yml` (`macos-architectures`, `APPLE_*`/`KEYCHAIN_*` secrets), `nightly.yml` platforms, `printing.yml` (macOS leg), README |
| Linux | `.AppImage`, `.flatpak` bundle + OCI, `.deb`, `.rpm`, Arch tar, launchers | `packaging/linux/*`, `release.yml` (`stage-flatpak-oci`, `flatpak-oci` job, `LINUX_SIGNING_KEY`), `nightly.yml` (`linux-package-formats`), `nightly-build.yml` (linux job), `nix.yml`, `packaging-lint.yml`, README |
| FreeBSD | `.tar.gz` (x86_64/aarch64) | `packaging/freebsd/package.sh`, `.github/workflows/freebsd.yml` (VM on a Linux runner) |
| Web / WASM | static site zip (`index.html`+wasm) | `apps/wordcraft-web` (+ `Trunk.toml`), `packaging/web/*`, `printing.yml` wasm check, `xtask wasm` + `cargo xtask ci` step, `release.yml` (`web-craft-fonts`), README (`trunk serve`) |
| Nightly channel (all of the above) | signed/unsigned nightly archives | `.github/workflows/nightly{,-build,-dispatch,-sign}.yml`, `packaging/nightly-*.py/.sh`, `.github/nightly-signing-policy.json`, `.github/nightly-linux-signing-key.asc` |

## Crates that matter for the reverse-engineering phase (all kept, untouched except as noted below)

| Crate | Why it matters | Key files |
|---|---|---|
| `crates/doc` (`wordcraft-doc`) | Document model: fields, content controls, building blocks, protection settings, custom properties | `src/control.rs`, `src/fields.rs`, `src/settings.rs`, `src/review.rs` |
| `crates/docx` (`wordcraft-docx`) | OOXML read/write incl. `w:sdt`, glossary parts, protection hash | `src/lib.rs`, `tests/it/{content_controls,glossary,roundtrip}.rs` |
| `crates/layout` (`wordcraft-layout`) | Field evaluation incl. `\* CardText` / `\* DollarText` switches | `src/fields.rs` |
| `crates/engine` (`wordcraft-engine`) | `Session`, command registry, Word feature catalog | `src/cmd/{controls,fields,protect}.rs`, `cmd/mailings*`, `cmd/review*`, `cmd/references/{fields,properties}.rs`, `cmd/tools/specs.rs`, `src/catalog.rs` |
| `crates/ui-egui` (`wordcraft-ui-egui`) | Ribbon/panels the commands surface through (incl. field dialog) | `src/ribbon/`, `src/dialogs/dialogs_insert/field.rs` |
| `apps/wordcraft-cli` | Headless command runner — fastest RE probe on Windows (`commands`, `run`) | `src/{main,commands}.rs` |
| `crates/docbin`, `crates/formats`, `crates/validate`, `crates/mcp`, `crates/zotero`, `crates/fonts`, `crates/render`, `crates/pdf`, `crates/geom`, `crates/control-key` | Kept whole: import/export, validation, automation, rendering. No phase-1 changes. | — |
| `apps/wordcraft` | Desktop shell; Windows build is the product | `src/main.rs`, `build.rs` (\*.ico/VERSIONINFO) |

## Deleted in phase 1

Packaging / distribution:
- `packaging/macos/`, `packaging/linux/` (incl. `flatpak/`), `packaging/freebsd/`, `packaging/web/`
- `packaging/env.sh`, `packaging/icons.sh`, `packaging/cache-prune-tests.py`
- `packaging/nightly-*.py`, `packaging/nightly-common.sh`, `packaging/nightly_paths.py`
  (multi-platform nightly archive/icon harness; the Windows nightly entry points
  in `packaging/windows/*.ps1` do not read them)
- `.github/nightly-signing-policy.json`, `.github/nightly-linux-signing-key.asc`

Web product:
- `apps/wordcraft-web/` (entire crate: `Trunk.toml`, `index.html`, `src/`, `tests/`)
- workspace membership (`Cargo.toml` members now explicit; `wordcraft-web`
  removed from `workspace.metadata.cl.selection`)
- `cargo xtask wasm` subcommand and its step in `cargo xtask ci`

CI / workflows (only `.github/workflows/ci.yml` and `packaging-lint.yml` remain):
- Deleted: `freebsd.yml`, `nix.yml`, `nightly.yml`, `nightly-build.yml`,
  `nightly-dispatch.yml`, `nightly-sign.yml`, `notify-services.yml` (ArtCraft
  services token), `cache-prune.yml`, `house-rules.yml` (upstream standards bot),
  `sonarcloud.yml` (+ `sonar-project.properties`), `printing.yml` (macOS + wasm legs),
  `release.yml` (multi-platform reusable release incl. Flatpak OCI + Apple/Linux secrets),
  `windows-arm64.yml` (arm64 script capability stays local in `packaging/windows/package.ps1`)
- Rewritten Windows-only (`windows-latest`, publishes nothing): `ci.yml`
  (fmt + `cargo check -p wordcraft -p wordcraft-cli`; no `--locked` yet — see
  verification note below) and `packaging-lint.yml` (Windows install-policy fixtures only)

Brand / marketing assets:
- `docs/brand/artcraft-*.png|svg` (8 ArtCraft logo/mark files; `LICENSE-brand.txt` kept,
  `docs/brand/README.md` added)
- `docs/images/` (5.4 MB of upstream marketing screenshots; only the old README used them)
- `log/` (upstream probe/scratch evidence files)

Tests removed because they asserted on deleted packaging metadata (not on product behavior):
- `apps/wordcraft/src/default_apps.rs`: two tests reading
  `packaging/linux/ai.storyteller.wordcraft.desktop`
- `crates/ui-egui/src/i18n/tests.rs`: the macOS `Info.plist` language test (deleted);
  the Flatpak-manifest test reduced to the `craft-i18n.rev` format check (kept)
- `crates/ui-egui/tests/flatpak_updates.rs` (whole file: Flatpak manifest permissions)

## Kept on purpose

- **All of `packaging/windows/`** — `.msi` (WiX), portable `.zip`, install policy,
  `sign.ps1` (certificate or Azure Trusted Signing). This is the only packaging left.
- **All crates and the desktop app + CLI**, including inert
  `#[cfg(target_os = "macos"|"linux")]` / `cfg(target_arch = "wasm32")` branches in
  shared libraries: they compile out on Windows and deleting them risks the very
  build this phase must stabilize. They are not distribution paths; nothing
  builds or ships them. (One caveat: `apps/wordcraft`'s macOS-icon
  `include_bytes!` still points at a kept asset, so the cfg branch stays consistent.)
- `assets/app-icon/` (incl. `hicolor/` PNGs and `*.icns`): the non-macOS runtime
  icon is `include_bytes!`-ed by `apps/wordcraft/src/main.rs` and
  `crates/ui-egui` on Windows too, so the PNGs are load-bearing, not Linux
  packaging. The WordCraft placeholder `.ico` stays until the Matn identity phase.
- Licenses/notices: `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `ATTRIBUTION.md`;
  `assets/fonts/` (OFL); `contributors/` (read by `crates/ui-egui/build.rs`);
  `corpus/docx/README.md` and all in-crate test fixtures.
- Upstream docs/history (`docs/progress/`, `ROADMAP.md`, parity checklists) kept
  as reference provenance; supported-platform text was rewritten where it is
  product-facing (`README.md`, `docs/releasing.md`, `AGENTS.md`, `docs/architecture.md`).

## Verification (phase 1)

- `Cargo.toml` and all other TOML re-parsed OK; both workflow YAMLs parse and
  declare only `windows-latest` jobs; edited Rust files are brace-balanced; every
  `include_str!`/`include_bytes!` target in the retained Rust code (385 checked)
  resolves to an existing file; the asset-attribution rule (`cargo xtask assets`
  logic) passes over the retained tree.
- `cargo check -p wordcraft` was **not** run in the sandbox that produced this
  phase: it has no Rust toolchain and no Windows host, and the toolchain/debian
  download hosts are unreachable from it. The authoritative check is CI
  (`.github/workflows/ci.yml`, `windows-latest`, fmt + `cargo check -p wordcraft
  -p wordcraft-cli`) — its result is reported in the phase summary, not claimed here.
- No workflow publishes `.dmg`/`.app`/AppImage/`.deb`/`.rpm`/Flatpak/web artifacts:
  the remaining workflows are `ci.yml` and `packaging-lint.yml`, both
  `windows-latest`, both publish nothing, neither references `APPLE_*`,
  `LINUX_SIGNING_KEY`, or notarization.
- `Cargo.lock` was regenerated in CI after phase 1 (the removed browser-app
  member and its exclusive deps are gone), and `ci.yml` again passes `--locked`.
  (Update, 2026-12-26: a temporary `gen-lock.yml` workflow generated and pushed
  the lock, then was deleted.)


## Correction note (2026-12-26): keep the tree, add upstream sync

After phase 1 landed with green Windows CI, a proposal to re-found the repo as
a full-history fork was reviewed and **deferred**: the working Windows-only
baseline is kept, `upstream` (storytold/wordcraft) was added as a fetch remote,
and `docs/upstream-sync.md` now records the merge/test procedure and the
revisit trigger (only if a trial `upstream` merge proves the packaging/workflow
conflicts unmanageable). The deletions listed above therefore remain a
**documented, intentional deviation** of the product tree — not a severed copy:
the rule is "Windows-only product, syncable tree", with Matn logic isolated in
future `matn.*` commands.


## CI performance note (2026-12-27): dependency cache, measured

Baseline (no cache, main run `52040146072`): 32.4 min total — desktop/CLI
check 11.8 min, Matn tests 19.7 min. Splitting the test step (PR #12 cold run
`52073928621`) showed compile 20.0 min vs execute 0.05 min: the bottleneck is
compilation, not test execution.

`ci.yml` now uses Swatinem/rust-cache v2 (SHA-pinned), restored always but
saved only from `main` (`save-if`) and on failure (`cache-on-failure`) —
a PR run's cache would only ever serve that same PR's reruns. Keys are derived
from the rustc version and the Cargo files by the action; workspace crates are
not cached by default, so the win is dependency artifacts.
`CARGO_PROFILE_DEV_DEBUG=line-tables-only` cuts compile/link time and cache
size. The single job keeps its name (`Check (windows-latest)`) so the
required-status-check target in YOU-212 is unchanged; splitting jobs is
deferred until measurements say it is needed, and would then require an
aggregator job (`needs` + `if: always()`) as the required check.

Measurement protocol: compare the median of warm runs against the pre-cache
median (~32.5 min over the last four main runs: 26.2 / 32.5 / 32.6 / 32.8).
A single run is not evidence; run-to-run variance is several minutes.

Measured warm results (2026-12-27): after the first main save (run
`52077436693`, cache 1614 MB), three warm runs measured 6.5 min (PR #13),
8.0 min (main post-merge `52082268804`) and 9.8 min (PR #13 rerun) — median
**8.0 min vs the pre-cache median of ~32.5 min (~4×)**. Warm per-step
medians: cache restore ~0.8 min, desktop/CLI check ~0.8 min (was 11.8),
test compile ~5.3 min (was 20.0 — workspace crates rebuild, since rust-cache
does not store them by default), test execution ~0.1 min. The remaining
compile time is workspace code; further gains would need job splitting
(deferred, with an aggregator required-check) or caching workspace crates
(cache-size and invalidation risk — revisit only if the median regresses).


## Sync note (2026-12-28): the phase-1 deletions survived the first real merge

The first upstream merge (`upstream/main` @ `ecac50fb8`) ran on the bridged
history, so the deletions above stayed deleted without manual work. Two things
still tried to come back and were refused:

- `.github/workflows/cache-prune.yml` — upstream modified it after the pin; the
  merge raised a modify/delete conflict and our deletion won (it prunes the
  shared-gate cache this repository does not build).
- `.github/workflows/nightly-cache-cleanup.yml` — a file upstream **added** after
  the pin inside a removed area: it arrived as a clean addition with no conflict,
  which is the failure mode to watch for on every sync (see the guard in
  `docs/upstream-sync.md`). Deleted.

`.github/workflows/ci.yml` kept Matn's Windows-only version whole (upstream's
rewrite is the `craft-common-actions` shared gate plus ubuntu nightly cache and
issue jobs, including a `schedule:` trigger that auto-merged into `on:` before
the file was restored). No new packaging/, apps/wordcraft-web/, docs/brand/ or
sonar paths returned. New upstream app sources (`apps/wordcraft/src/first_theme.rs`,
`start_failure.rs`) are kept — they belong to the Windows app we ship.

## Full suite in CI (2026-12-28): a second job, measured

`ci.yml` now has a `suite` job beside `check`: it builds every test target once
(`--workspace --lib --bins --tests --no-run`), then runs them a crate group at a
time (`tools/ci/test-group.sh`), then the doctests, then the interface audit's
missing-translation report under `--nocapture`. Until this job the workflow ran
only the Matn slice, the tafqit goldens, the explorer/office-root slices and the
converter tests: a change could pass CI while breaking another crate's tests.

The first run of the job (`52396345585`, 63 min on the test step) failed without
saying where: a step's raw log lives behind GitHub's blob storage, which the
automation token cannot fetch. Hence the group split (the job's step list names
the group) and `tools/ci/test-group.sh` publishing the failing test names as
`::error::` annotations, which the check-run API does return.

The job is staged like `audit` below (`continue-on-error: true`) until the engine
tests it found are fixed, each in its own PR:

- `file_access::tests::commands_do_not_touch_the_file_system_themselves` — a real
  leak the test exists to catch: `crates/engine/src/cmd/file/explorer.rs` called
  `std::fs::canonicalize` in three production sites, around `crate::io`'s root
  checks and before them. Fixed by moving the resolution into the gateway
  (`crate::io::resolve_readable`, `crate::io::entry_resolves_inside`), which
  resolves first and then asks the roots about the resolved path — the location
  that actually gets listed. Off this list once that PR lands.
- `tests::bidi::an_arrow_skips_a_hidden_paragraph_in_a_cell_that_starts_on_the_next_page`
  — the assertion is about which page a line lands on, and the page break follows
  the fonts the runner resolves; it has never run in CI either.

Both fail on `main` as it stands: this job is the first thing that runs them.
Flipping the flag off (deleting the line) is the last step, once the suite is
green; until then a red `suite` is visible on every run but gates nothing.

Measured on run `52496683404` (no cache yet under the job's own key family, so a
cold build): build the test targets 73 min, document crates 19, layout/render/PDF
7, engine 24, desktop shell + CLI + integrations 46, doctests 3 — the first
`timeout-minutes: 180` cut the final step, so it is 300 now. The desktop group
failed too, and its failing names are read from the annotations of the first run
that reaches the end: those are attached when a job finishes, and the cut one
never did — which is itself why the timeout had to grow.

The job also builds the suite **with** the Language data: craft-i18n is checked
out at the commit in `craft-i18n.rev` (as AGENTS.md already promised CI does) and
`CRAFT_I18N_DIR`/`CRAFT_I18N_REQUIRED=1` are set, because the proofing and
hyphenation tests assert the spelling lists, hyphenation patterns and interface
translations that data carries. A build without it — what `cargo check` here
does, deliberately — turns pattern hyphenation off and leaves those tests either
failing (they assert the data) or skipping themselves through
`no_language_data`; the whole-suite run is not the place to hide that
difference.

Two consequences, recorded rather than implied:

- `check` keeps its name (`Check (windows-latest)`) and its slice, so the
  required-status-check target in YOU-212 is unchanged and no aggregator job is
  needed. The full suite is its own job because it cannot fit in `check`'s
  budget: a cold `--all-targets` build of 16 crates plus the app and the CLI is
  the long pole (`timeout-minutes: 180`).
- The `suite` job is visible on every pull request but is not a *required*
  check yet: that lives in the repository's branch protection, which the
  automation token cannot read or write (HTTP 403). Adding it there — or, with
  `check`'s name kept, adding it as a second required context — is a settings
  step for the maintainer, not a workflow change.

The `suite` job keeps its own rust-cache family (`shared-key: suite`), so it and
`check` never evict each other's dependency artifacts under the same policy
(restored always, saved from `main` and on failure).
