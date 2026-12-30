#!/usr/bin/env python3
"""Republish `cargo deny check`'s findings as workflow annotations.

Why: the step's raw log lives behind GitHub's blob storage, which an API client
(or an agent) may not be able to fetch, while annotations are readable through
the check-run API. Same reason as tools/ci/test-group.sh, and the same limit:
annotations are capped, so this stops well short of it.

A finding is a block of lines, not a line — the error line names a rule, and the
next few lines name the crate and the position it is about. Publishing the error
line alone says "failed to satisfy license requirements" without saying whose,
which is exactly as unreadable as the log it replaced. So each finding goes out
as one annotation with its following lines attached; `%0A` is a line break
inside a workflow command, and a literal `%` has to be escaped first or it reads
as the start of another escape.

cargo-deny colours its report even with NO_COLOR set, and a workflow command is
only honoured at the start of a clean line, so the escape sequences are stripped
before anything is matched.

The tree has many duplicate crates (the `multiple-versions` policy is a warning,
not a gate), and a hundred duplicate warnings would crowd the two real errors out
of the annotation budget. So duplicates are collapsed into one warning that
names them, errors come first, and the remaining warnings follow.

Usage: tools/ci/deny-annotations.py <log path>
"""

from __future__ import annotations

import pathlib
import re
import sys

# `ESC [ … m`, the sequences cargo-deny wraps its report in.
ANSI = re.compile(r"\x1b\[[0-9;]*m")
# How many lines after an `error[...]`/`warning[...]` line belong to its block.
CONTEXT_LINES = 6
# GitHub caps a job's annotations; the findings that change the verdict come first.
MAX_ERRORS = 30
MAX_WARNINGS = 5
# And caps a single annotation's text.
MAX_TEXT = 60_000
DUPLICATE = re.compile(r"^warning\[duplicate\]: found \d+ duplicate entries for crate '([^']+)'")


def publish(lines: list[str], level: str = "error") -> None:
    text = "%0A".join(line.replace("%", "%25") for line in lines if line.strip())
    print(f"::{level}::" + text[:MAX_TEXT])


def main(argv: list[str]) -> int:
    path = pathlib.Path(argv[1] if len(argv) > 1 else "deny.log")
    raw = path.read_text(encoding="utf-8", errors="replace")
    lines = [ANSI.sub("", line).rstrip() for line in raw.splitlines()]

    errors: list[list[str]] = []
    warnings: list[list[str]] = []
    duplicates: list[str] = []
    for index, line in enumerate(lines):
        if re.match(r"^(error|warning)\[", line):
            block = [line]
            block.extend(x for x in lines[index + 1 : index + 1 + CONTEXT_LINES] if x.strip())
            if duplicate := DUPLICATE.match(line):
                duplicates.append(duplicate.group(1))
            else:
                (errors if line.startswith("error[") else warnings).append(block)

    for block in errors[:MAX_ERRORS]:
        publish(block)
    if duplicates:
        publish(
            [f"warning[duplicate]: {len(duplicates)} crates resolve to two versions in the lock "
             + "(multiple-versions = \"warn\", not a gate): " + ", ".join(sorted(duplicates))],
            level="warning",
        )
    for block in warnings[:MAX_WARNINGS]:
        publish(block, level="warning")

    if not (errors or warnings or duplicates):
        # No `error[code]` at all means the tool died before reporting: a missing
        # advisory database, a network failure, a config error. Say what it said,
        # a few lines per annotation so the message is readable.
        body = [line for line in lines if line.strip()]
        if not body:
            print("::error::cargo deny failed and printed nothing")
            return 0
        for start in range(0, min(len(body), 40), 5):
            publish(body[start : start + 5])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
