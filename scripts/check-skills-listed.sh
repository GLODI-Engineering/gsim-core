#!/usr/bin/env bash
# Every skill in .agents/skills/ is in the skills README, and the README's list of shared skill
# files names files that exist (gsim-core#247).
#
# The README is where another repository learns which files to copy from gsim-core: its
# `shared-skills` block is the list a copying repository's COPIED_FROM_GSIM_CORE is built from.
# A skill added here and not listed would never travel; a listed path that was renamed would send
# every copier to a 404. Both are a hand-kept list beside the directory that declares it
# (write-a-gate rule 1), so this compares them.
#
# It never passes vacuously: it fails when it finds no skill, or an empty shared list.
#
# SKILLS_DIR overrides the directory checked; scripts/test-check-skills-listed.sh uses it to see
# this script fail. Nothing else should set it.
set -euo pipefail

cd "$(dirname "$0")/.."

dir="${SKILLS_DIR:-.agents/skills}"
readme="$dir/README.md"
fail=0
hint() { printf '  hint: %s\n' "$1"; }

if [ ! -f "$readme" ]; then
  echo "✗ $readme does not exist"
  exit 1
fi

shared=$(sed -n '/<!-- shared-skills/,/<!-- \/shared-skills -->/p' "$readme" |
  sed -n 's/^- `\(.*\)`$/\1/p')
if [ -z "$shared" ]; then
  echo "✗ $readme has no shared-skills block, or it lists nothing"
  hint "list each shared SKILL.md between <!-- shared-skills ... --> and <!-- /shared-skills -->"
  exit 1
fi

found=0
for skill in "$dir"/*/SKILL.md; do
  [ -f "$skill" ] || continue
  found=$((found + 1))
  name=$(basename "$(dirname "$skill")")
  if ! grep -qF "]($name/SKILL.md)" "$readme"; then
    echo "✗ $name has no row in $readme's table"
    hint "add a row saying when to use it"
    fail=1
  fi
  if ! printf '%s\n' "$shared" | grep -qxF ".agents/skills/$name/SKILL.md"; then
    echo "✗ $name is not in $readme's shared-skills list"
    hint "every skill written here is shared; add .agents/skills/$name/SKILL.md to the list"
    fail=1
  fi
done

if [ "$found" -eq 0 ]; then
  echo "✗ no SKILL.md under $dir, so nothing was checked"
  exit 1
fi

while IFS= read -r path; do
  rel="${path#.agents/skills/}"
  if [ ! -f "$dir/$rel" ]; then
    echo "✗ $readme lists $path as shared, and it does not exist"
    hint "a renamed skill is renamed in this list too, and in every copier's COPIED_FROM_GSIM_CORE"
    fail=1
  fi
done <<<"$shared"

[ "$fail" -eq 0 ] || exit 1
echo "$found skill(s), each listed and shared."
