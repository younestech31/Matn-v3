# ADR-0004 — The office database is the approval authority; the DOCX carries only a locator

Status: accepted (YOU-210). Supersedes the authority reading in
`0002-tafqit-fields-external-fingerprint.md` §3 (approval state read from the
`matn.state` DOCX property) and the property list in its §4. ADR-0002's
fingerprint, gate and freeze mechanics otherwise stand.

## Context

Matn approval wrote the same facts to two places: the office SQLite database
(contract, parties, state transitions, approval rows, audit events) **and**
DOCX custom properties (`matn.state`, `matn.contract_id`, `matn.approval_id`,
`matn.signer`, `matn.approved_at`, `matn.revision`). The Session freeze —
the guarantee that an approved document cannot be edited — read only the
DOCX property (`cmd/protect::is_approved`). Two truths, and the weaker one
was load-bearing:

- Editing `matn.state` to anything other than `approved` (Word's custom
  properties UI, any ZIP tool, a text editor) silently unfroze an approved
  document in a live session.
- Setting `matn.state=approved` on any document froze it without any office
  record.
- Deleting the properties anonymized the document completely.

`matn.status` already reported disagreements (`stateConsistent`, `warning`),
but reporting is not enforcement: the freeze still trusted the property.

## Decisions

### 1. One authority: the office database

Identity, reference, state, parties, approvals and audits live **only** in
the office SQLite database. Contract text is never copied into SQLite
(approval rows carry the fingerprint, file path, signer and date — not the
document). `matn.approve`'s existing record-first, promote-file-second
protocol (ADR-0002 §4, YOU-209) is unchanged.

### 2. The DOCX carries an opaque locator — and nothing else

The document keeps exactly two link properties: `matn.contract_id` and
`matn.revision`. Together they *name* one office row (a contract and one of
its revisions). A name is not evidence: the database decides what that row
says. The locator exists for one reason — a `.docx` travels alone (email,
archive, a folder copy) and must be able to find its office record again
without knowing any path in advance. Path resolution, in order: the
`office` command parameter, then `MATN_OFFICE_PATH`, then beside the
document (`<stem>.matn.sqlite3`).

The pre-YOU-210 mirror properties (`matn.state`, `matn.approval_id`,
`matn.signer`, `matn.approved_at`) are never written again. They are removed
when a document is (re)approved or opened into a new revision, and ignored
as untrusted noise if still present in an old file. Legacy approved files
keep working: their surviving `matn.contract_id` resolves against the
database exactly as new files do.

What the locator does **not** prove: authenticity. Anyone can copy a
locator into another file. Authenticity remains what it was — the office
approval row's SHA-256 over the actual stored file bytes, checked by
`matn.verify`. The locator only gets the document to the right row;
the fingerprint is the evidence.

### 3. The freeze resolves against the database, cached per session

`Session::matn_freeze` resolves a verdict (`cmd/protect::MatnFreeze`):

- `NotMatn` — no locator and no surviving link properties: an ordinary
  document, no freeze.
- `Draft` — the office knows the contract; this revision has no approval.
- `Approved` — the office holds an approval for (contract, revision):
  frozen.
- `Unknown(reason)` — a locator is present but the database could not be
  consulted (no path resolvable, outside the automation roots, unreadable,
  or no such contract). **Fail closed: frozen**, with the reason carried
  into the refusal message and `matn.status`.

The verdict is cached on the session, keyed by the locator and the database
that decided it. Param-less calls serve the cached verdict while the
deciding database still exists as a file (a session pins its database — at
approval, or beside the document when first consulted). An explicit
`office` param always re-resolves against that database, so naming a
different database is always honored. A failed consult never replaces a
cached `Approved` for the same locator — a database hiccup cannot unfreeze
anything; commands that need the database (`matn.approve`,
`matn.newVersion`) still fail loudly when they open it themselves.
`matn.approve` seeds `Approved` after writing its record;
`matn.newVersion` seeds `Draft` for the adopted copy; `matn.status` reads
through the same cache, so the operator's diagnostic and the freeze can
never disagree within a session.

The freeze itself is unchanged (ADR-0002 §3): while approved, every
mutating command — and `edit.undo`/`edit.redo`/`edit.undoTo` — is refused
on every entry point, with `matn.newVersion` the only way forward. The
pure file commands that replace or move document bytes
(`file.rename`/`file.encrypt`/`file.setAuthor`, the restore modes of
`file.versions`/`file.recover`) check the same verdict via
`refuse_if_approved`. While `Unknown`, they refuse too.

### 4. Copied, moved, and damaged documents

Approval is a property of the **(document, database) pair**, and the rules
are mechanical:

- **Moved together** (document + its `<stem>.matn.sqlite3` beside it, or
  the pair named via `office`/`MATN_OFFICE_PATH`): reopens approved,
  fingerprint verifiable. Tested
  (`matn_moved_document_reopens_approved_beside_its_database`).
- **Document copied without its database:** `Unknown` — locked, never
  editable. `matn.status` reports `state: "locked"` with `officeError`;
  naming the correct database restores the verdict. Tested
  (`matn_document_without_its_database_fails_closed`).
- **Wrong database named:** no such contract → `Unknown`, locked. Same
  test.
- **Properties edited by hand:** changing or deleting `matn.state` (or any
  legacy mirror property) has no effect in either direction — tested
  (`matn_forged_state_property_neither_freezes_nor_unfreezes`). Editing
  `matn.contract_id` to another reference makes the verdict about *that*
  reference (unknown → locked; a drafted contract → draft rules for that
  row, while the original approval record stands untouched in the office).
- **Locator damaged:** deleting `matn.contract_id` alone leaves the
  surviving link properties (`matn.revision`, legacy mirrors), which fail
  closed as `Unknown` — tested (`matn_deleted_locator_fails_closed`).
  Deleting the *entire* locator is indistinguishable from a never-linked
  document; that is the one deliberate hole, and it is benign: the office
  approval record persists, `matn.verify` by `contractId`/`revision`
  still reports the approval and its fingerprint, and Word-level Restrict
  Editing settings in the file still apply outside Matn. Re-linking is an
  office action, never a property edit.

### 5. Concurrency

Two sessions approving the same revision: the office's transactional
`record_approval` enforces `UNIQUE(contract, revision)`, so the second
approval fails loudly at record time and its session snapshot is restored —
even if that session's cached verdict still said `Draft`. Likewise
`matn.newVersion` re-resolves the approval through the database it names
before opening a revision. The cache can therefore delay knowledge of
another session's approval while a session works param-less, but it can
never let a second approval or edit through against the recorded one:
mutations on an `Approved` verdict are refused, and the approval path
re-consults (explicit `office` param) or hits the database constraint.

### 6. A transition follows the document's own revision

`matn.transition` moves the register forward, and the targets that need an
approval — `APPROVED`, `INDEXED`, `EXPORTED` — lean on the record for the
revision of the document the caller holds, not on "some record exists at
all". `matn.newVersion` hops the row back to DRAFTED while revision N's
record stays frozen and valid, so a session holding revision N+1 has no
approval in the office; leaning on the older record would mark the new
revision approved over bytes nobody signed, and the row's state would claim
a freeze it does not have. The refusal names both revisions. A caller with
no document — the office driven as a register — can only be held to the
record the office has, so the rule for it is unchanged. `EXPORTED` still
hashes the file against the *latest* recorded approval, because the release
exported may belong to a session reopened for an older revision; what
keeps it honest is the same gate: the caller's own revision has to be
approved. Tested
(`transition_needs_the_record_for_the_documents_own_revision`).

## Consequences

- `protect::is_approved` (property read) is gone; `matn.state` joins
  `matn.sha256` and `matn.vars` as legacy properties that are removed and
  ignored.
- `matn.status` fields: `state` is now `approved` / `drafted` / `locked`
  from the database verdict; `signer`, `approvedAt`, `approvalId` and the
  `approval` object are read from the office row, never the document;
  `officeError` + `stateConsistent: false` + `warning` report an
  unconsultable database. Documents with no locator report `drafted` with
  no office fields, as before.
- Opening an approved document from a bare file (no path, no
  `MATN_OFFICE_PATH`) now fails closed until the database is named —
  previously it froze by property. This is the intended behavior change:
  an unconsultable approval must lock, not liberate.
- The upstream WordCraft freeze remains property-based; Matn's database
  verdict is a Matn-layer addition confined to `cmd/matn.rs`,
  `cmd/protect.rs` (`MatnFreeze`/`MatnLocator`), `session/run.rs`
  (cache + gate), `session/history.rs` and `cmd/file.rs`.
