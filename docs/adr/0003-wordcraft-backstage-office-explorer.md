# ADR-0003 — WordCraft Backstage as the Office Explorer

- Status: Accepted
- Date: 2026-12-27
- Scope: Matn V3 desktop application and its File (Backstage) experience

## Context

Matn V3 is a contract editor built on WordCraft. Its users already know the
Word / Office interaction model: the ribbon, document canvas, pages, styles,
tables, fields, review tools, and the File tab. Replacing that model with a
separate document-management application would make the product less familiar
and would duplicate behavior that WordCraft already owns.

The current File tab already has Home, New, Open, Save, Save As, Print,
Export, Recent, and Options. WordCraft also has a host-backed file picker with
an in-app fallback browser. Until this change, the explicit
"Browse in WordCraft…" entry was exposed only on Unix-like desktop platforms.

Matn's SQLite office registry currently stores contract, party, approval, and
audit metadata. It is not a filesystem catalog, and its current sidecar path
resolution can put a database beside an individual DOCX. It must not be
mistaken for a complete office workspace or archive.

## Decision

1. **WordCraft remains the editor.** Matn must continue to use WordCraft's
   document model, live Session, command registry, ribbon, canvas, and native
   save/open flows. No second editor, parallel document model, or independent
   DOCX/OOXML rewriting engine is introduced.

2. **The Explorer belongs in File (Backstage).** File navigation is presented
   through the existing File tab, primarily its Open page and, where relevant,
   Save As. It is not a new top-level tab, a separate application window, or a
   replacement shell.

3. **Reuse WordCraft's file infrastructure first.** The existing host file
   service and WordCraft fallback browser are the default browsing primitive.
   Opening a selected document must continue through WordCraft's
   `file.open`/Session path; saving continues through `file.save` and
   `file.saveAs`. The current change exposes the existing in-app browser on
   all native desktop targets, including Windows.

4. **Separate browsing from office registration.** Browsing a folder does not
   automatically copy its documents or register every file in the office
   database. The configured Office Workspace will be the explicit scope for
   Matn's office index; ordinary external files remain openable through
   WordCraft without being duplicated into that workspace.

5. **One contract document, one authoritative file.** DOCX remains the source
   of truth for contract text and Word structures. SQLite stores office
   metadata, links, lifecycle state, approval records, and an index of files;
   it does not store a second copy of contract text.

6. **Centralize office metadata before adding file mutations.** A future
   Office Workspace must resolve to one explicit local office database, not
   implicitly create a sidecar beside every document. Existing sidecars must
   be discovered and migrated non-destructively with backups and conflict
   reporting. No automatic destructive consolidation is permitted.

7. **Treat approved revisions as immutable evidence.** Move/rename operations
   must preserve the exact file bytes and the SHA-256 verification result.
   The filesystem operation and the corresponding database path update must
   be coordinated with compensation on failure. A new revision remains a new
   file; an approved prior revision is never overwritten.

## Consequences

- The current UI change is deliberately small: WordCraft's existing
  "Browse in WordCraft…" action is available from File > Open and
  File > Save As on native desktop builds.
- The UI continues to use WordCraft's host file service, fallback chooser,
  command flow, and document Session.
- The first Office Workspace setting is persisted as
  `Prefs.office_workspace_root`, exposed as `officeWorkspaceRoot` through
  `file.options`, and edited in File > Options > Advanced > File locations.
  It is deliberately distinct from `defaultFileLocation`, which only chooses
  where WordCraft's Open and Save As dialogs begin.
- Configuring the root does not create the central Office database, index files,
  copy documents, or migrate the existing per-document sidecars. Those remain
  explicit follow-up work with backup and conflict reporting.
- A full Office Workspace still requires a configured root, one central
  database, a file/document registry, safe move/rename handling, and
  migration tooling. These are subsequent implementation steps, not claims
  made by this first UI change.
- No cloud sync, multi-user server, accounting system, or independent archive
  vault is introduced by this decision.

## Acceptance criteria for the next Explorer increment

- The Open and Save As pages can invoke WordCraft's own browser on Windows.
- Selecting a document continues to open it through WordCraft's existing
  Session and file command path.
- Native system dialogs remain available; the in-app browser is an additional
  familiar route, not a forced replacement.
- No contract text or approved file bytes are duplicated or rewritten merely
  by browsing.
- The next workspace increment has tests for sidecar discovery/migration,
  duplicate references, path updates, move compensation, and approved-file
  verification.
