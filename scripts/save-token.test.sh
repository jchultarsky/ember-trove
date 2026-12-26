#!/usr/bin/env bash
# Unit tests for save-token.sh, with fakes for the clipboard, the Keychain
# and curl (no Keychain and no network is touched).
#   bash scripts/save-token.test.sh
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir "$TMP/bin"
export TMP USER=tester

fake() { # name, body
  printf '#!/usr/bin/env bash\n%s\n' "$2" >"$TMP/bin/$1"
  chmod +x "$TMP/bin/$1"
}
# shellcheck disable=SC2016 # the fakes expand these themselves
{
  fake pbpaste 'cat "$TMP/clip"'
  fake pbcopy 'cat >"$TMP/clip"'
  fake curl 'echo "$*" >>"$TMP/args"; cat >/dev/null; [ "$(cat "$TMP/http")" = down ] && exit 7
printf "{\"name\":\"%s\"}\n%s" "$(cat "$TMP/name")" "$(cat "$TMP/http")"'
  fake security 'echo "$*" >>"$TMP/args"
if [ "$1" = -i ]; then tee "$TMP/cmd" | sed "s/.* -w //" >"$TMP/chain"; else cat "$TMP/chain"; fi'
}

FAILS=0
check() { # name, expected, actual
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1"; echo "  expected: [$2]"; echo "  actual:   [$3]"
    FAILS=$((FAILS + 1))
  fi
}
GOOD="et_pat_$(printf 'a1%.0s' {1..32})"
echo 'Claude - Work Mac' >"$TMP/name"
run() { # clipboard, http status, tool ("" for none): prints "<exit> <keychain> <clipboard>"
  printf '%s' "$1" >"$TMP/clip"
  echo "$2" >"$TMP/http"
  echo old >"$TMP/chain"
  : >"$TMP/args"
  local code=0
  PATH="$TMP/bin:$PATH" bash "$HERE/save-token.sh" ${3:+"$3"} >"$TMP/out" 2>&1 || code=$?
  echo "$code $(cat "$TMP/chain") $(cat "$TMP/clip")"
}

check "a token is saved and the clipboard cleared" "0 $GOOD " "$(run "$GOOD" 200 claude)"
check "it says which token" "Saved as ember-trove-api-token and working: Claude - Work Mac. The clipboard is cleared." "$(cat "$TMP/out")"
check "the secret is in no argument" "0" "$(grep -c "$GOOD" "$TMP/args" || true)"

check "with no tool named, nothing is saved" "1 old $GOOD" "$(run "$GOOD" 200 "")"
check "and both choices are shown" "2" "$(grep -cE '^  save-token (claude|codex) ' "$TMP/out" || true)"
check "claude's token is not codex's" "1 old $GOOD" "$(run "$GOOD" 200 codex)"

echo 'ChatGPT - Work Mac' >"$TMP/name"
check "codex's token is not claude's" "1 old $GOOD" "$(run "$GOOD" 200 claude)"
check "codex has its own entry" "0 $GOOD " "$(run "$GOOD" 200 codex)"
check "saved under codex's name" "1" "$(grep -c -- '-s ember-trove-codex -w' "$TMP/cmd" || true)"
check "an unknown name is refused" "1 old $GOOD" "$(run "$GOOD" 200 chatgpt)"

echo 'Claude - Work Mac' >"$TMP/name"
CMD='security add-generic-password -U -s ember-trove-api-token -w'
check "a copied command never replaces the token" "1 old $CMD" "$(run "$CMD" 200 claude)"
check "a cut-off token is refused" "1 old ${GOOD%??}" "$(run "${GOOD%??}" 200 claude)"
check "a refused token is not saved" "1 old $GOOD" "$(run "$GOOD" 401 claude)"
check "no message shows the secret" "0" "$(grep -c "$GOOD" "$TMP/out" || true)"
check "no connection saves nothing" "1 old $GOOD" "$(run "$GOOD" down claude)"
check "an http address is refused" "1 old $GOOD" "$(TROVE_URL=http://x.test run "$GOOD" 200 claude)"

[ "$FAILS" -eq 0 ] || { echo "$FAILS failed"; exit 1; }
echo "all passed"
