#!/usr/bin/env bash
# Lint the shell scripts (shellcheck) and the GitHub workflows (actionlint).
#
# CI runs this (the `lint-scripts` job), and so can anyone with Docker:
#   ./scripts/lint-scripts.sh
#
# Until 2026-12-22 nothing read these files before they ran: a mistake in
# release.yml or app-backup.sh showed only when the release or the backup
# failed (owner decision of that day: a reliable workflow over a fast one).
#
# Both tools run from their published images, pinned by digest: the tag in
# the comment is for people, the digest is what runs. To move to a newer
# version, pull the new tag, read its digest with
#   docker image inspect <image>:<tag> --format '{{index .RepoDigests 0}}'
# and change both here. Dependabot does not read this file.
set -euo pipefail

# koalaman/shellcheck:v0.11.0
SHELLCHECK='koalaman/shellcheck@sha256:61862eba1fcf09a484ebcc6feea46f1782532571a34ed51fedf90dd25f925a8d'
# rhysd/actionlint:1.7.7 (it carries its own shellcheck, for `run:` steps)
ACTIONLINT='rhysd/actionlint@sha256:887a259a5a534f3c4f36cb02dca341673c6089431057242cdc931e9f133147e9'

cd "$(git rev-parse --show-toplevel)"

# Every tracked shell script: by name, and the git hooks, which have none.
# A new script with no `.sh` joins the second pattern or is not checked.
scripts=()
while IFS= read -r f; do
  scripts+=("$f")
done < <(git ls-files '*.sh' 'scripts/hooks/*')

if [ "${#scripts[@]}" -eq 0 ]; then
  echo "lint-scripts: found no shell scripts; the patterns are wrong." >&2
  exit 1
fi

echo "lint-scripts: shellcheck on ${#scripts[@]} scripts"
# -x: follow a script another one sources (the two *.test.sh files), looked
# for beside the script that sources it.
docker run --rm -v "$PWD:/mnt:ro" -w /mnt "$SHELLCHECK" -x -P SCRIPTDIR "${scripts[@]}"

echo "lint-scripts: actionlint on .github/workflows"
docker run --rm -v "$PWD:/repo:ro" -w /repo "$ACTIONLINT" -color

echo "lint-scripts: OK"
