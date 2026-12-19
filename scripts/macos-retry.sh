#!/usr/bin/env bash
# Decides whether a failed run of the macOS workflow is tried again, and
# tries it (.github/workflows/macos-retry.yml).
#
# GitHub's arm64 macOS runners are scarce. A job nobody took waits about 15
# minutes and is cancelled with no runner and no steps, which turns the run
# red though nothing of ours ran (2026-12-07, -17 and -18). Only that is
# tried again: a job that started and failed is a real failure.
#
# Usage: RUN_ID=… RUN_ATTEMPT=… [MAX_ATTEMPTS=3] [WAIT_SECONDS=300] \
#          GH_REPO=owner/name GH_TOKEN=… ./scripts/macos-retry.sh
# Tests: bash scripts/macos-retry.test.sh

# Reads one attempt's jobs (the API's `{"jobs":[…]}`) on stdin and prints
# `retry` or `leave`. $1 is the attempt that just ended, $2 the most attempts
# a run gets.
#
# `retry` only when an attempt is left, at least one job never had a runner
# (no runner, no steps, not a success), and no job that did start failed or
# was stopped. Anything unreadable is `leave`: never try again on a guess.
decision() {
  local attempt="$1" max="$2" jobs
  jobs=$(command cat)
  case "$attempt$max" in
    '' | *[!0-9]*) echo leave; return 0 ;;
  esac
  if [ -z "$attempt" ] || [ -z "$max" ] || [ "$attempt" -ge "$max" ]; then
    echo leave
    return 0
  fi
  # Here-string, not a pipe: see next-version.sh on pipefail and SIGPIPE.
  jq -e '
    def started: ((.runner_id // 0) != 0) or ((.runner_name // "") != "")
      or (((.steps // []) | length) > 0);
    (.jobs // []) as $jobs
    | ($jobs | map(select((started | not) and .conclusion != "success" and .conclusion != "skipped"))) as $never
    | ($jobs | map(select(started and .conclusion != "success" and .conclusion != "skipped"))) as $broken
    | ($never | length) > 0 and ($broken | length) == 0
  ' <<< "$jobs" > /dev/null 2>&1 && echo retry || echo leave
}

main() {
  set -euo pipefail
  : "${RUN_ID:?RUN_ID is required}"
  : "${RUN_ATTEMPT:?RUN_ATTEMPT is required}"
  local max="${MAX_ATTEMPTS:-3}" wait="${WAIT_SECONDS:-300}" jobs verdict
  case "$RUN_ID" in '' | *[!0-9]*) echo "RUN_ID must be a number" >&2; exit 1 ;; esac

  jobs=$(gh api "repos/{owner}/{repo}/actions/runs/$RUN_ID/attempts/$RUN_ATTEMPT/jobs")
  verdict=$(decision "$RUN_ATTEMPT" "$max" <<< "$jobs")
  if [ "$verdict" != retry ]; then
    echo "Run $RUN_ID, attempt $RUN_ATTEMPT of $max: left as it is."
    return 0
  fi

  echo "Run $RUN_ID, attempt $RUN_ATTEMPT of $max: no runner took the job. Trying again in ${wait}s."
  sleep "$wait"
  gh run rerun "$RUN_ID" --failed
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
