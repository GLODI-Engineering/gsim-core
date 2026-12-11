#!/usr/bin/env bash
# check-skills-listed.sh, seen failing on each way the skills README can drift from the directory
# (write-a-gate, "For every new check", step 1). Works on a throwaway copy of .agents/skills/.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

setup() {
  rm -rf "$work/skills"
  cp -r "$root/.agents/skills" "$work/skills"
}

expect() {
  local want="$1" what="$2" got=0
  SKILLS_DIR="$work/skills" bash "$root/scripts/check-skills-listed.sh" >"$work/out" 2>&1 || got=1
  if [ "$got" -eq "$want" ]; then
    echo "✓ $what"
  else
    echo "✗ $what: exited $got, expected $want"
    sed 's/^/    /' "$work/out"
    fail=1
  fi
}

setup
expect 0 "the committed skills pass"

setup
mkdir -p "$work/skills/a-new-skill" && printf -- '---\nname: a-new-skill\n---\n' >"$work/skills/a-new-skill/SKILL.md"
expect 1 "a skill with no README row and no shared entry fails"

setup
sed -i '/^- `.agents\/skills\/navigate-the-stack\/SKILL.md`$/d' "$work/skills/README.md"
expect 1 "a skill dropped from the shared list fails"

setup
mv "$work/skills/audit-documentation" "$work/skills/audit-docs"
expect 1 "a renamed skill the list still names fails"

setup
sed -i '/<!-- shared-skills/,/<!-- \/shared-skills -->/d' "$work/skills/README.md"
expect 1 "a README with no shared list fails rather than checking nothing"

setup
rm -rf "$work/skills"/*/
expect 1 "a directory with no skill fails rather than checking nothing"

exit "$fail"
