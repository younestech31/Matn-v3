#!/usr/bin/env python3
"""Republish `cargo deny check`'s findings as workflow annotations.

Why: the step's raw log lives behind GitHub's blob storage, which an API client
(or an agent) may not be able to fetch, while annotations are readable through
the check-run API. Same reason as tools/ci/test-group.sh, and the same limit:
annotations are capped, so this stops well short of it.

A finding is a block of lines, not a line — the error line names a rule, and the
next few lines name the crate and the lock file position it is about. Publishing
the error line alone says "failed to satisfy license requirements" without
saying whose, which is exactly as unreadable as the log it replaced. So each
finding goes out as one annotation with its following lines attached; `%0A` is a
line break inside a workflow command, and a literal `%` has to be escaped first
or it reads as the start of another escape.

Usage: tools/ci/deny-annotations.py <log path>
"""

from __future__ import annotations

import pathlib
import re
import sys

# How many lines after an `error[...]`/`warning[...]` line belong to its block.
CONTEXT_LINES = 6
# GitHub caps a job's annotations; the first findings are the ones worth reading.
MAX_FINDINGS = 40
# And caps a single annotation's text.
MAX_TEXT = 60_000


def findings(lines: list[str]) -> list[str]:
    out = []
    for index, line in enumerate(lines):
        if re.match(r"^(error|warning)\[", line):
            block = [line]
            block.extend(x for x in lines[index + 1 : index + 1 + CONTEXT_LINES] if x.strip())
            out.append("%0A".join(x.replace("%", "%25") for x in block))
    return out


def main(argv: list[str]) -> int:
    path = pathlib.Path(argv[1] if len(argv) > 1 else "deny.log")
    lines = [line.rstrip("\n") for line in path.read_text(encoding="utf-8", errors="replace").splitlines()]
    blocks = findings(lines)
    if not blocks:
        # No `error[code]` at all means the tool died before reporting: a missing
        # advisory database, a network failure. Say what it printed.
        print("::error::cargo deny produced no error[code] line: " + " / ".join(l for l in lines[:6] if l.strip()))
        return 0
    for block in blocks[:MAX_FINDINGS]:
        print("::error::" + block[:MAX_TEXT])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
