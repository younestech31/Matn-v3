# Releasing Matn-v3 — Windows only

Matn-v3 ships **only for Windows desktop** (x64 first; arm64 is a local, optional
packaging-script arch in this phase — there is no arm64 CI or release job).
There are no macOS, Linux, FreeBSD, or Web/WASM artifacts, jobs, or secrets.

## Local packaging (the only release path in the bootstrap phase)

1. Bump the version (the single source of truth is `[workspace.package] version`
   in `Cargo.toml`):

   ```powershell
   cargo xtask version set 0.23.0
   ```

2. Build the installer and the portable zip:

   ```powershell
   pwsh packaging/windows/package.ps1 -Arch x64
   ```

   Needs: Rust (MSVC toolchain + the `x86_64-pc-windows-msvc` target), the Windows
   SDK (`rc.exe`, `signtool.exe`), and WiX v5 with its UI and Util extensions
   (`packaging/windows/package.ps1` header lists the exact `dotnet tool install`
   commands). Output goes to `dist\release`:

   | Artifact | Contents |
   |---|---|
   | `wordcraft-<version>-windows-x64.msi` | Installer (WiX, dual-scope: per-user by default, per-machine "Everyone on this computer") |
   | `wordcraft-<version>-windows-x64-portable.zip` | `wordcraft.exe` + `wordcraft-cli.exe` |

   `-Arch arm64` remains available in the same script for a local ARM64 build;
   it is not built or published by CI in this phase.

3. Installer-policy fixtures (no app build) can be checked locally and run in CI:

   ```powershell
   pwsh packaging/windows/test-install-policy.ps1
   ```

## Signing (optional locally)

`packaging/windows/package.ps1` delegates signing to `packaging/windows/sign.ps1`,
which signs with whichever material is configured and otherwise leaves the build
unsigned with a warning:

- Certificate file: `WINDOWS_CERTIFICATE` (base64 `.pfx`) + `WINDOWS_CERTIFICATE_PASSWORD`
- Or Azure Trusted Signing: `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`,
  `AZURE_CLIENT_SECRET`, `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`,
  `AZURE_CERT_PROFILE`

There are no `APPLE_*`, notarization, Linux-signing, or Flathub secrets or jobs.

## Automation in this phase

- `.github/workflows/ci.yml` — `windows-latest` only: format check,
  `cargo check -p wordcraft -p wordcraft-cli`, the Matn/clippy/converter gates,
  and a `suite` job that tests the whole workspace (`--lib --bins --tests` plus
  doctests). Verification only; publishes nothing.
- `.github/workflows/packaging-lint.yml` — `windows-latest` only: WiX installer
  policy fixtures. Publishes nothing.

There is intentionally **no automated release workflow** yet (no GitHub Release
publishing, no nightly channel). Designing Matn's own signing/release pipeline is
a later phase; until then, releases are the local `package.ps1` artifacts above.
