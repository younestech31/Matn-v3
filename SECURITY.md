# Security policy

> **Matn build:** this repository is the Matn fork of WordCraft. Report vulnerabilities in
> the Matn build (the `matn.*` commands, the office sidecar, approval/verify flows) to the
> [Matn-v3 advisories](https://github.com/younestech31/Matn-v3/security/advisories/new).
> The inherited upstream policy below still describes the WordCraft code this fork carries;
> upstream contact points in it (storytold/wordcraft, getartcraft.com) apply to upstream
> releases, not to Matn builds.

## Reporting a vulnerability

Please report security problems privately through GitHub:
**[Report a vulnerability](https://github.com/younestech31/Matn-v3/security/advisories/new)**
(Security tab › Advisories › Report a vulnerability).

Don't open a public issue or pull request for a vulnerability until a fix is released.

Useful to include:
- the Matn-v3 version or commit (the platform is Windows x64 desktop — the only target);
- what an attacker can do, and what they need (a crafted document, MCP or control-channel
  access, write access to an office database, a local account…);
- steps or a sample file that reproduce the problem.

We'll acknowledge the report, keep you updated while we work on a fix, and credit you in the
advisory unless you'd rather not be named.

## Supported versions

Fixes go into `main` and ship in the next release. Older releases don't get backported fixes.

## Scope

In scope: anything that lets a document, file, command, MCP or control-channel request, or
network response read or write files it shouldn't, run code, leak data, or crash Matn and
lose the user's work.

The Matn layer adds its own surface, in scope alongside the inherited one:

- the office SQLite sidecar (`<stem>.matn.sqlite3`): a path resolved from the `office`
  parameter, then `MATN_OFFICE_PATH`, then beside the document. Escaping the automation
  roots through any of the three is a vulnerability (AGENTS.md rule 10).
- the approval protocol (`matn.approve`, `matn.newVersion`, `matn.verify`) and the Session
  freeze: anything that makes an approved revision editable again, or makes `matn.verify`
  report `valid: true` for bytes the office record did not fingerprint, is a vulnerability.
  Read `docs/adr/0002-tafqit-fields-external-fingerprint.md` and
  `docs/adr/0004-office-database-is-approval-authority.md` for the guarantees meant to hold.
- the template converter (`tools/matn/convert_template.py`): a hostile template must abort
  the conversion, never produce a half-converted one.

A `matn.verify` mismatch on a file that was re-saved (even by Word) is the intended
behaviour, not a vulnerability: the fingerprint covers the stored bytes.

Crashes from hostile input count, because Matn treats every panic as a bug (see [Never crash](AGENTS.md)).
