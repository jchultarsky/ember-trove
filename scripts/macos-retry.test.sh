#!/usr/bin/env bash
# Unit tests for macos-retry.sh's decision (no network).
#   bash scripts/macos-retry.test.sh
set -euo pipefail

# shellcheck source=macos-retry.sh
source "$(dirname "$0")/macos-retry.sh"

FAILS=0
check() { # name, expected, actual
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1"; echo "  expected: [$2]"; echo "  actual:   [$3]"
    FAILS=$((FAILS + 1))
  fi
}
decide() { printf '%s' "$1" | decision "$2" "$3"; } # jobs JSON, attempt, max

# What GitHub answered for the runs of 2026-12-17 and 2026-12-18: the job
# waited 15 minutes for an arm64 Mac, was cancelled, and never had a runner.
NO_RUNNER='{"jobs":[{"name":"check (aarch64-apple-darwin)","conclusion":"cancelled","runner_id":0,"runner_name":"","steps":[]}]}'
# The same job once it ran: green, and red on a real failure.
PASSED='{"jobs":[{"name":"check (aarch64-apple-darwin)","conclusion":"success","runner_id":1000026531,"runner_name":"GitHub Actions 1000026531","steps":[{"name":"Set up job","conclusion":"success"}]}]}'
BROKEN='{"jobs":[{"name":"check (aarch64-apple-darwin)","conclusion":"failure","runner_id":1000026531,"runner_name":"GitHub Actions 1000026531","steps":[{"name":"Set up job","conclusion":"success"},{"name":"cargo test (api + common)","conclusion":"failure"}]}]}'
# Cancelled by hand after it had started: it had a runner.
STOPPED='{"jobs":[{"name":"check (aarch64-apple-darwin)","conclusion":"cancelled","runner_id":1000026531,"runner_name":"GitHub Actions 1000026531","steps":[{"name":"Set up job","conclusion":"success"}]}]}'
# Two jobs, should the matrix grow: one never started, one failed for real.
MIXED='{"jobs":[{"name":"a","conclusion":"cancelled","runner_id":0,"runner_name":"","steps":[]},{"name":"b","conclusion":"failure","runner_id":7,"runner_name":"r","steps":[{"name":"x","conclusion":"failure"}]}]}'
# Two jobs: one never started, the other passed.
PARTLY='{"jobs":[{"name":"a","conclusion":"cancelled","runner_id":0,"runner_name":"","steps":[]},{"name":"b","conclusion":"success","runner_id":7,"runner_name":"r","steps":[{"name":"x","conclusion":"success"}]}]}'
# The API may leave the runner's fields out, or null, for a job never taken.
NULLS='{"jobs":[{"name":"a","conclusion":"cancelled","runner_id":null,"runner_name":null,"steps":null}]}'
BARE='{"jobs":[{"name":"a","conclusion":"cancelled"}]}'

check "no runner, first try"          retry "$(decide "$NO_RUNNER" 1 3)"
check "no runner, second try"         retry "$(decide "$NO_RUNNER" 2 3)"
check "no runner, last try"           leave "$(decide "$NO_RUNNER" 3 3)"
check "no runner, past the last try"  leave "$(decide "$NO_RUNNER" 4 3)"
check "it passed"                     leave "$(decide "$PASSED" 1 3)"
check "a real failure is not retried" leave "$(decide "$BROKEN" 1 3)"
check "stopped after it started"      leave "$(decide "$STOPPED" 1 3)"
check "a real failure beside it"      leave "$(decide "$MIXED" 1 3)"
check "one never started, one passed" retry "$(decide "$PARTLY" 1 3)"
check "runner fields null"            retry "$(decide "$NULLS" 1 3)"
check "runner fields absent"          retry "$(decide "$BARE" 1 3)"
check "no jobs at all"                leave "$(decide '{"jobs":[]}' 1 3)"
# Anything unreadable leaves the run alone: never retry on a guess.
check "not JSON"                      leave "$(decide 'oops' 1 3)"
check "empty answer"                  leave "$(decide '' 1 3)"
check "attempt is not a number"       leave "$(decide "$NO_RUNNER" x 3)"
check "max is not a number"           leave "$(decide "$NO_RUNNER" 1 '')"

if [ "$FAILS" -gt 0 ]; then
  echo "$FAILS failed"
  exit 1
fi
echo "all passed"
