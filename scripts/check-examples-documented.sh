#!/usr/bin/env bash
# Every example has a section in `examples/README.md`, and every section has an example.
#
# The README listed ten of thirteen when this was written: `parameterised_rpart.py`,
# `initial_conditions.py` and `real_resistor.py` were added and never documented, which is
# what a hand-maintained list does. A reader of that README would have concluded this crate
# cannot do the three things its newest examples exist to show.
#
# Both directions are checked. A section naming a script that no longer exists sends a reader
# to run something that is not there, which is the same defect pointing the other way.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readme="$here/examples/README.md"
missing=0

for script in "$here"/examples/*.py; do
  name="$(basename "$script")"
  # A file an example *imports* is not an example. `pyblock_buck_control_blocks.py` holds the
  # controller a `kind=pyblock` deck loads, and it has no `__main__` guard because running it
  # alone does nothing: documenting it as an example would send a reader to run it and watch
  # nothing happen. The guard is the discriminator because it is what makes a file runnable,
  # not a naming convention that a new helper would have to remember to follow.
  if ! grep -q "__main__" "$script"; then
    continue
  fi
  if ! grep -qF "## \`$name\`" "$readme"; then
    echo "::error::examples/README.md has no section for $name"
    missing=$((missing + 1))
  fi
done

while read -r name; do
  [ -z "$name" ] && continue
  if [ ! -f "$here/examples/$name" ]; then
    echo "::error::examples/README.md documents $name, which is not in examples/"
    missing=$((missing + 1))
  fi
done < <(grep -o '^## `[A-Za-z0-9_]*\.py`' "$readme" | tr -d '#` ')

counted=$(grep -l "__main__" "$here"/examples/*.py | wc -l)
if [ "$missing" -gt 0 ]; then
  echo "$missing example(s) and their documentation disagree." >&2
  exit 1
fi
echo "check-examples-documented: $counted example(s), each with a section of its own."
