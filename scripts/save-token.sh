#!/usr/bin/env bash
# Save an Ember Trove API token from the clipboard to this Mac's Keychain.
#
#   1. On Trove's API tokens page, create or renew a token and press Copy.
#   2. Type `save-token` in Terminal (type it: copying it would replace the
#      token on the clipboard). For Codex's own token: `save-token codex`.
#
# Install it once per Mac, from a checkout:
#   install -m 755 scripts/save-token.sh /opt/homebrew/bin/save-token
#
# The token is checked with the server before anything is saved, so a wrong
# clipboard never replaces a token that works. SECURITY: the secret is never
# printed, never in an argument (`ps` shows those) and never in a file: curl
# and `security` read it on stdin. The clipboard is cleared at the end.
#
# Claude's sessions on a Mac all read ember-trove-api-token, so one renewal
# serves them all; Codex reads ember-trove-codex.
#
# TROVE_URL names another installation; it must be https.
# Tests: bash scripts/save-token.test.sh
set -euo pipefail

URL="${TROVE_URL:-https://trove.chultarsky.me}"

fail() {
  echo "save-token: $1" >&2
  exit 1
}

[[ "$URL" == https://* ]] || fail "TROVE_URL must start with https://"
case "$#:${1:-}" in
  0:) SERVICE='ember-trove-api-token' ;;
  1:codex) SERVICE='ember-trove-codex' ;;
  *) fail "usage: save-token [codex]" ;;
esac
command -v security >/dev/null 2>&1 || fail "this needs the macOS Keychain."

token="$(pbpaste)"
[[ "$token" =~ ^et_pat_[0-9a-f]{64}$ ]] ||
  fail "the clipboard doesn't hold a Trove token. Press Copy beside the token in Trove, then type save-token. Nothing was saved."

# Printed by the shell itself (a builtin), so the token is in no process's
# arguments.
answer="$(printf 'header = "Authorization: Bearer %s"\n' "$token" |
  curl --silent --show-error --max-time 20 --config - \
    --write-out '\n%{http_code}' "$URL/api/tokens/current")" ||
  fail "couldn't reach $URL. Nothing was saved; the token is still on the clipboard."
status="${answer##*$'\n'}"
[ "$status" = 200 ] ||
  fail "Trove refused this token (HTTP $status). It may have been renewed or revoked since. Nothing was saved."

printf 'add-generic-password -U -a "%s" -s %s -w %s\n' "$USER" "$SERVICE" "$token" |
  security -i >/dev/null
[ "$(security find-generic-password -a "$USER" -s "$SERVICE" -w)" = "$token" ] ||
  fail "the Keychain didn't keep the token. It is still on the clipboard."

# Only if it still holds the token: something else may have been copied.
if [ "$(pbpaste)" = "$token" ]; then
  printf '' | pbcopy
fi

name="$(sed -n 's/.*"name":"\([^"\\]*\)".*/\1/p' <<<"$answer" | head -1)"
echo "Saved as $SERVICE and working: ${name:-your token}. The clipboard is cleared."
