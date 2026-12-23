#!/usr/bin/env bash
# Wait for the CI workflow's run on one commit, and pass only if it passed.
#
# The Release workflow calls this before it publishes or deploys anything
# (2026-12-22, owner decision: a reliable release over a fast one). A tag
# push starts CI (through the push to main) and Release at the same moment;
# without this, production was updated about ten minutes before the tests
# on that commit had finished.
#
# It fails closed: no CI run for the commit, a run that did not succeed, or
# a run that takes too long all end in a non-zero exit.
#
# Usage: wait-for-ci.sh <owner/repo> <commit sha>
# Needs: gh, authenticated (GH_TOKEN) with read access to Actions.
#
# Tunables (seconds), for tests:
#   CI_APPEAR_TIMEOUT  how long to wait for a run to exist   (default 600)
#   CI_FINISH_TIMEOUT  how long to wait for it to finish     (default 5400)
#   CI_POLL_EVERY      pause between looks                   (default 30)
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <owner/repo> <commit sha>" >&2
  exit 2
fi

repo="$1"
sha="$2"
appear_timeout="${CI_APPEAR_TIMEOUT:-600}"
finish_timeout="${CI_FINISH_TIMEOUT:-5400}"
poll_every="${CI_POLL_EVERY:-30}"

# The newest CI run that a push made for this commit, as
# "<status> <conclusion> <url>", or nothing when there is none. A re-run
# keeps the run and its id, so its latest attempt is what is read here.
newest_run() {
  gh api "repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${sha}&event=push&per_page=20" \
    --jq '.workflow_runs | sort_by(.created_at) | last
          | select(. != null) | "\(.status) \(.conclusion // "none") \(.html_url)"'
}

started="$(date +%s)"
seen=""

while true; do
  # A failed look (a network error, GitHub answering 5xx) is not a verdict:
  # look again until a timeout says to stop.
  line="$(newest_run || true)"
  waited=$(( $(date +%s) - started ))

  if [ -z "$line" ]; then
    if [ -n "$seen" ]; then
      echo "Could not read the CI run just now; looking again."
    elif [ "$waited" -ge "$appear_timeout" ]; then
      echo "ERROR: no CI run for ${sha} after ${waited}s." >&2
      echo "A release tag belongs on a commit pushed to main, where CI runs." >&2
      exit 1
    else
      echo "No CI run for ${sha} yet (${waited}s)."
    fi
  else
    read -r status conclusion url <<<"$line"
    seen="yes"
    if [ "$status" = "completed" ]; then
      if [ "$conclusion" = "success" ]; then
        echo "CI passed on ${sha}: ${url}"
        exit 0
      fi
      echo "ERROR: CI on ${sha} ended as '${conclusion}': ${url}" >&2
      echo "Fix it or re-run it, then re-run this job." >&2
      exit 1
    fi
    echo "CI is ${status} on ${sha} (${waited}s): ${url}"
  fi

  if [ "$waited" -ge "$finish_timeout" ]; then
    echo "ERROR: CI on ${sha} did not finish within ${finish_timeout}s." >&2
    exit 1
  fi
  sleep "$poll_every"
done
