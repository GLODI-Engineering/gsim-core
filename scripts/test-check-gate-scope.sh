#!/usr/bin/env bash
# check-gate-scope.sh, seen passing and failing on each shape it judges (gsim-core#170, #237).
#
# Each case is a throwaway repository with one crate, a scripts/gates.sh formatting it, and one
# workflow line. The check is run there and its exit status compared with what the case expects.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

# expect <0|1> <what> <workflow run line> [fmt line in gates.sh]
expect() {
  local want="$1" what="$2" run="$3" fmt="${4:-cargo fmt -p a -- --check}" got=0
  rm -rf "$work/repo"
  mkdir -p "$work/repo/crates/a" "$work/repo/scripts" "$work/repo/.github/workflows"
  git -C "$work/repo" init -q
  cp "$root/scripts/check-gate-scope.sh" "$work/repo/scripts/"
  printf '#!/usr/bin/env bash\n%s\n' "$fmt" >"$work/repo/scripts/gates.sh"
  printf 'jobs:\n  t:\n    steps:\n      - run: %s\n' "$run" >"$work/repo/.github/workflows/ci.yml"
  (cd "$work/repo" && bash scripts/check-gate-scope.sh) >"$work/out" 2>&1 || got=1
  if [ "$got" -eq "$want" ]; then
    echo "✓ $what"
  else
    echo "✗ $what: exited $got, expected $want"
    sed 's/^/    /' "$work/out"
    fail=1
  fi
}

expect 0 "a scope flag at the end of a line is a scope (#237)" "cargo test --workspace"
expect 0 "a scope flag followed by an argument is a scope" "cargo test --workspace --exclude x"
expect 0 "a package named with = is a scope" "cargo clippy --package=a -- -D warnings"
expect 1 "a cargo test with no scope is refused" "cargo test"
expect 1 "a flag that only begins like a scope is not one" "cargo test --workspaces"
expect 1 "cargo fmt --all is refused" "cargo fmt --all -- --check"
expect 1 "an fmt scope missing a crate is refused" "cargo test --workspace" "cargo fmt -p b -- --check"

exit "$fail"
