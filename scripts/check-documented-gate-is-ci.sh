#!/usr/bin/env bash
# The gate the documents name is the gate CI runs (gsim-core#170, rule 6).
#
# general-mna documented `make test` as its gate while CI ran two cargo-only jobs, so its Python
# suite never ran on a pull request. Here CONTRIBUTING.md said "CI runs the same thing" over three
# commands, one of which rewrote files instead of checking them and one of which could not link
# gsim-py, while AGENTS.md and README.md each listed a third and fourth variant.
#
# So there is one gate, scripts/gates.sh, and this checks that:
#   - CI runs it;
#   - AGENTS.md, README.md and CONTRIBUTING.md each name it;
#   - none of their code blocks spells a cargo gate command of its own, which is how the
#     variants came back.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

hint() { printf '  hint: %s\n' "$1"; }
fail=0

if grep -qE '^[[:space:]]*(-[[:space:]]+)?run:[[:space:]]*\./scripts/gates\.sh[[:space:]]*$' .github/workflows/ci.yml; then
  echo "✓ CI runs scripts/gates.sh"
else
  echo "✗ .github/workflows/ci.yml has no step running ./scripts/gates.sh"
  fail=1
fi

for doc in AGENTS.md README.md CONTRIBUTING.md; do
  if grep -q 'scripts/gates.sh' "$doc"; then
    echo "✓ $doc names scripts/gates.sh"
  else
    echo "✗ $doc does not name scripts/gates.sh"
    fail=1
  fi
  while IFS= read -r line; do
    echo "✗ $doc spells a gate command of its own: $line"
    fail=1
  done < <(awk '/^[[:space:]]*```/ { inside = !inside; next }
                inside && /^[[:space:]]*(RUSTDOCFLAGS=[^ ]+[[:space:]]+)?cargo[[:space:]]+(fmt|clippy|test|doc)([[:space:]]|$)/ { print }' "$doc")
done

if [ "$fail" -ne 0 ]; then
  hint "change scripts/gates.sh and point the documents at it, rather than listing commands"
  exit 1
fi
