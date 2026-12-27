#!/bin/bash
# Fails when pushing HEAD would change files its own commits never touched (a stale base).
set -uo pipefail
cd "$(dirname "$0")/.."
up=${1:-origin/rust}
git rev-parse -q --verify "$up" >/dev/null || exit 0
base=$(git merge-base HEAD "$up") || exit 0
own=$(git diff --name-only "$base" HEAD | sort)
out=$(git diff --name-only "$up" HEAD | sort)
gap=$(comm -13 <(echo "$own") <(echo "$out") | grep -v '^$')
fail=0
if [ -n "$gap" ]; then
  echo "::error::HEAD is behind $up; pushing this tree would undo later work in:"
  git diff --stat "$up" HEAD -- $gap
  echo "Run: git pull --rebase origin ${up#origin/}"
  fail=1
fi
# A commit made over an old tree puts files back to an older ancestor's exact blob.
# A real restore says so with GUARD_RESTORE=1.
[ "${GUARD_RESTORE:-}" = 1 ] && exit $fail
for c in $(git rev-list "$up"..HEAD); do
  for f in $(git diff --name-only --diff-filter=M "$c^" "$c"); do
    now=$(git rev-parse "$c:$f")
    for a in $(git rev-list --skip=1 -30 "$c^" -- "$f"); do
      [ "$(git rev-parse -q "$a:$f" 2>/dev/null)" = "$now" ] || continue
      echo "::error::$(git log --format=%h -1 "$c") puts $f back as it was at $(git log --format=%h -1 "$a")"
      fail=1
      break
    done
  done
done
exit $fail
