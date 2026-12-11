#!/usr/bin/env bash
# Every cargo invocation in a gate names its scope (gsim-core#170, rule 5).
#
# `cargo fmt --all` in general-mna handed rustfmt 102 crate roots, 10 of them in that repository,
# reached through path dependencies: without `--check` it rewrote other repositories' files, and
# in a checkout without those siblings it exited 0 having checked a tenth of what it claimed.
# One tool default, wrong in both directions.
#
# Read: scripts/gates.sh and every workflow, comment lines skipped. Refused:
#   - `cargo fmt` without `-p`/`--package`/`--manifest-path` (so `--all` and the bare form);
#   - `cargo clippy|test|doc|build|check` without one of those or `--workspace`.
# And the `cargo fmt -p` list in scripts/gates.sh is exactly the crates under crates/, so a new
# crate cannot be left out of the scope silently.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

hint() { printf '  hint: %s\n' "$1"; }

files=(scripts/gates.sh)
while IFS= read -r f; do files+=("$f"); done < <(ls .github/workflows/*.yml .github/workflows/*.yaml 2>/dev/null || true)

fail=0
seen=0
for f in "${files[@]}"; do
  while IFS= read -r hit; do
    lineno="${hit%%:*}"
    cmd="${hit#*:}"
    case "$cmd" in
      *name:*) continue ;; # a step's title, not a command
    esac
    seen=$((seen + 1))
    if printf '%s' "$cmd" | grep -qE 'cargo[[:space:]]+fmt'; then
      if ! printf '%s' "$cmd" | grep -qE '(^|[[:space:]])(-p|--package|--manifest-path)([[:space:]]|=|$)'; then
        echo "✗ $f:$lineno: cargo fmt without a named package:$cmd"
        fail=1
      fi
    elif ! printf '%s' "$cmd" | grep -qE '(^|[[:space:]])(-p|--package|--manifest-path|--workspace)([[:space:]]|=|$)'; then
      echo "✗ $f:$lineno: cargo without a named scope:$cmd"
      fail=1
    fi
  done < <(grep -nE '(^|[^#])cargo[[:space:]]+(fmt|clippy|test|doc|build|check)\b' "$f" | grep -vE '^[0-9]+:[[:space:]]*#' || true)
done

listed=$(grep -E '^[[:space:]]*cargo[[:space:]]+fmt' scripts/gates.sh | grep -oE -- '-p[[:space:]]+[A-Za-z0-9_-]+' | awk '{print $2}' | sort)
members=$(for d in crates/*/; do basename "$d"; done | sort)
if [ "$listed" != "$members" ]; then
  echo "✗ scripts/gates.sh formats [$(echo $listed)] and crates/ holds [$(echo $members)]"
  fail=1
fi

if [ "$seen" -eq 0 ]; then
  echo "✗ no cargo invocation found in ${files[*]}"
  hint "the gate files moved, or this script reads the wrong ones"
  exit 1
fi
if [ "$fail" -ne 0 ]; then
  hint "name the packages (-p) or --workspace, with a comment saying why the broader form is wrong"
  exit 1
fi
echo "$seen cargo invocation(s), every one scoped; the fmt scope is every crate."
