# Rename plan — WordCraft → Matn (planned, NOT executed in phase 1)

Phase 1 keeps every internal name (`wordcraft-*` crates, `apps/wordcraft`,
`wordcraft.exe`, `WORDCRAFT_*` env vars) because renaming now would churn the
whole tree before any Matn feature exists. This file inventories what a later
rename phase must touch, in dependency order. Display name target: **Matn**
(or "Matn Desktop"); the exact product string is decided in that phase.

## Touch points (found during the bootstrap inventory)

1. **Workspace/package names** — `Cargo.toml` (`[workspace.package] repository`,
   member paths), every `crates/*/Cargo.toml` + `apps/*/Cargo.toml`
   (`name = "wordcraft-…"`), all `wordcraft_*` imports, `xtask/src/layers.rs`
   `TABLE` (keys are the suffixes after `wordcraft-`).
2. **Binary/product strings** — `apps/wordcraft/build.rs` VERSIONINFO
   (`ProductName`/`FileDescription` "WordCraft", `OriginalFilename`),
   `apps/wordcraft/src/main.rs` USAGE + `--version` output, `build_flavor.rs`,
   `apps/wordcraft-cli` bin name, `crates/ui-egui` `APP`/`UPDATE_APP` constants.
3. **Windows identity** — `packaging/windows/wordcraft.wxs` (file renamed,
   `Manufacturer`, `Name`, install dir `Programs\ArtCraft\WordCraft`, registry
   capabilities/`RegisteredApplications` name), `install-policy.json`,
   `apps/wordcraft/src/default_apps.rs` (`registered_name: "WordCraft"`,
   `DESKTOP_ID` — desktop id itself is inert on Windows but part of the identity struct),
   AppUserModelID handling via the `craft` crate's `WORDCRAFT` suite entry.
4. **Env vars & data paths** — `WORDCRAFT_*` (build channel, version, control
   port/token, fonts/i18n requirements), profile/settings folder names
   (`apps/wordcraft/src/profile_root.rs`, `prefs.rs`), control-key file.
5. **Assets** — `assets/app-icon/` (new Matn `.ico`/PNGs; keep ATTRIBUTION rows
   updated via `cargo xtask assets`), `assets/app-icon/README.md`.
6. **Docs** — `README.md`, `docs/releasing.md`, `AGENTS.md` "This repository",
   `docs/architecture.md`; historical `docs/progress/*` and `ROADMAP.md` stay
   as-is (they are history, not current identity).

## Suggested sequencing for that phase

1. Decide the display name, binary name (`matn.exe`?), MSI identity
   (Manufacturer, app id GUID, install path) and settings-folder name together —
   they must change atomically or not at all.
2. Rename user-visible strings + VERSIONINFO + WiX first (one PR, no code moves).
3. Rename crates/binaries second (mechanical, its own PR, with `cargo xtask layers`
   green between steps).
4. Keep `WORDCRAFT_*` env-var aliases during a transition if any external
   automation (CLI/MCP users) depends on them; otherwise rename in the same step.
5. Regenerate `Cargo.lock` and confirm `cargo check -p <app>` plus the WiX
   install-policy fixtures on `windows-latest`.
