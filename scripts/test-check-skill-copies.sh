#!/usr/bin/env bash
# check-skill-copies.sh, seen failing on every way it can be fooled (gsim-core#170: a gate that has
# never been seen to fail is the subject of that issue).
#
# gsim-core is the source the other repositories copy from, so running check-skill-copies.sh here
# against gsim-core's own default branch would only compare this branch with master, and go red
# on every pull request that edits a skill. Instead this builds a throwaway "copying repository"
# and points the check at this checkout through GSIM_CORE_RAW_BASE, a file:// URL.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fail=0
skill=".agents/skills/write-documentation/SKILL.md"
script="scripts/check-skill-copies.sh"

# The source side: this checkout's files, under a path with no spaces, because a file:// URL
# with a space in it is not a URL curl accepts and the checkout may live anywhere.
mkdir -p "$work/source/.agents/skills/write-documentation" "$work/source/scripts"
cp "$root/$skill" "$work/source/$skill"
cp "$root/$script" "$work/source/$script"

setup() {
  rm -rf "$work/repo"
  mkdir -p "$work/repo/.agents/skills/write-documentation" "$work/repo/scripts"
  git -C "$work/repo" init -q
  cp "$root/$skill" "$work/repo/$skill"
  cp "$root/$script" "$work/repo/$script"
  printf '# copied from gsim-core\n%s\n%s\n' "$skill" "$script" \
    >"$work/repo/.agents/skills/COPIED_FROM_GSIM_CORE"
}

# expect <0|1> <what> : runs the check in the throwaway repository.
expect() {
  local want="$1" what="$2" got=0
  (cd "$work/repo" && GSIM_CORE_RAW_BASE="${BASE:-file://$work/source}" bash "$script") \
    >"$work/out" 2>&1 || got=1
  if [ "$got" -eq "$want" ]; then
    echo "✓ $what"
  else
    echo "✗ $what: exited $got, expected $want"
    sed 's/^/    /' "$work/out"
    fail=1
  fi
}

setup
expect 0 "identical copies pass"

setup
printf '\n' >>"$work/repo/$skill"
expect 1 "one byte added to a copy fails"

setup
: >"$work/repo/.agents/skills/COPIED_FROM_GSIM_CORE"
expect 1 "an empty list fails rather than comparing nothing"

setup
printf '# only a comment\n\n' >"$work/repo/.agents/skills/COPIED_FROM_GSIM_CORE"
expect 1 "a list of comments fails rather than comparing nothing"

setup
rm "$work/repo/.agents/skills/COPIED_FROM_GSIM_CORE"
expect 1 "a missing list fails"

setup
rm "$work/repo/$skill"
expect 1 "a listed file missing here fails"

setup
BASE="file://$work/nowhere" expect 1 "an unreadable source fails rather than passing"

exit "$fail"
