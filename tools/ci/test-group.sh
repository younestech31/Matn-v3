#!/usr/bin/env bash
# One group of the workspace test suite — the steps of the `suite` job in
# .github/workflows/ci.yml — with its failures published as annotations.
#
# Why: the step's raw log lives behind GitHub's blob storage, which an API client
# (or an agent) may not be able to fetch, while annotations are readable through
# the check-run API. The exit status is `cargo test`'s own, so the step and the
# job still fail on any failing target; `--no-fail-fast` means one run names
# every failing target instead of stopping at the first.
#
# Usage: tools/ci/test-group.sh -p wordcraft-doc -p wordcraft-docx …
set -o pipefail
log="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/suite-group.log"
cargo test --locked --lib --bins --tests --no-fail-fast "$@" 2>&1 | tee "$log"
status=${PIPESTATUS[0]}
if [ "$status" -ne 0 ]; then
    # Compile errors, failing test names, panic locations and the per-target
    # verdict: the lines that say what broke. Annotations are capped, so stop
    # well short of the limit.
    grep -E '^(error(\[|:)|failures:|---- |test result: FAILED|thread .* panicked)|^    [a-zA-Z_][a-zA-Z0-9_:]*$' "$log" |
        head -50 |
        while IFS= read -r line; do printf '::error::%s\n' "$line"; done
fi
exit "$status"
