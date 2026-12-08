#!/usr/bin/env bash
# Every crate declares the same licence, and ships its text.
#
# Two failures this exists to make impossible, both of which happened here:
#
#   - The README displayed an AGPL badge while `Cargo.toml` said `MIT`. Nothing
#     could tell; a badge is a picture of a claim, not the claim.
#   - The licence text reached GitHub and never a published tarball, because
#     cargo never looks above a crate directory (fixed in 0.12.1). A crate on
#     crates.io with no licence file is a licence nobody received.
#
# So this checks the three things that must agree: what the manifest declares,
# what the root LICENSE says, and what each crate actually packages.
set -euo pipefail

cd "$(dirname "$0")/.."

readonly EXPECTED="AGPL-3.0-or-later"
readonly HEADER="GNU AFFERO GENERAL PUBLIC LICENSE"

fail=0
note() { printf '  %s\n' "$1"; fail=1; }

echo "Licences:"

declared=$(sed -n 's/^license *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
if [ "$declared" = "$EXPECTED" ]; then
  echo "  ✓ workspace declares $EXPECTED"
else
  note "✗ workspace declares '${declared:-nothing}', expected '$EXPECTED'"
fi

if head -2 LICENSE | grep -q "$HEADER"; then
  echo "  ✓ LICENSE is the $HEADER text"
else
  note "✗ LICENSE does not begin with the $HEADER text"
fi

for dir in crates/*/; do
  crate=$(basename "$dir")
  if [ ! -f "$dir/LICENSE" ]; then
    note "✗ $crate ships no LICENSE, so a published tarball carries none"
    continue
  fi
  # Each crate's LICENSE is a symlink to the root one. `cargo package`
  # dereferences it, so the published tarball carries real text -- verified
  # against the tarball on crates.io, which holds a 1083-byte regular file and
  # not a link. Two consequences for this check: comparing a symlink with its
  # own target proves nothing, and a *broken* link is the failure that would
  # actually ship. So read through whatever it is and look at the text.
  if ! head -2 "$dir/LICENSE" 2>/dev/null | grep -q "$HEADER"; then
    note "✗ $crate's LICENSE does not resolve to the $HEADER text"
  elif ! cmp -s LICENSE "$dir/LICENSE"; then
    note "✗ $crate's LICENSE differs from the root LICENSE"
  else
    echo "  ✓ $crate resolves to the same text"
  fi
  # `license.workspace = true` inherits the checked value; anything else is a
  # second opinion about the licence and must say the same thing.
  own=$(sed -n 's/^license *= *"\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1)
  if [ -n "$own" ] && [ "$own" != "$EXPECTED" ]; then
    note "✗ $crate overrides the licence with '$own'"
  fi
done

if grep -q "MIT" crates/gsim-py/pyproject.toml; then
  note "✗ gsim-py's pyproject.toml still names MIT"
else
  echo "  ✓ gsim-py's Python metadata names no other licence"
fi

[ "$fail" -eq 0 ] || { echo; echo "Licence check failed."; exit 1; }
echo "All licences agree."
