#!/usr/bin/env bash
# The gate. What AGENTS.md, README.md and CONTRIBUTING.md tell you to run before pushing, and
# what CI's "Rust (fmt, clippy, test, doc)" job runs -- the same file, so the documented gate and
# the green check cannot be two things with one name (gsim-core#170, rule 6).
#
# Every cargo invocation names its scope (rule 5). `cargo fmt --all` hands rustfmt every crate
# reachable through a path dependency, not only this workspace's members; this workspace has
# none today, and naming the packages keeps that from mattering the day one is added.
# `check-gate-scope.sh` rejects the unscoped forms.
#
# What does not run here, and why -- each runs in CI as its own job:
#   - the examples (`examples-still-emit-what-they-emitted`): needs maturin and a Python wheel;
#   - the rating vocabulary, the editor's block-metadata contract, and the engine's codes
#     (`rating-vocabulary-drift`, `library-matches-the-editor-contract`, `diagnostic-codes`):
#     each fetches another repository's file over the network;
#   - the wheels (`wheels.yml`): a release build per platform.
set -euo pipefail

cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$*"; }

step "rustfmt"
cargo fmt -p gsim-core -p gsim-py -p gsim-wasm -- --check

# gsim-py is a PyO3 `extension-module` cdylib: its test binary cannot link libpython with the
# default features, so it is linted and tested with them off, as its Cargo.toml says.
step "clippy"
cargo clippy --workspace --exclude gsim-py --all-targets -- -D warnings
cargo clippy -p gsim-py --all-targets --no-default-features -- -D warnings

step "test"
cargo test --workspace --exclude gsim-py
cargo test -p gsim-py --no-default-features

# Denied, not printed: 18 warnings piled up unseen while every gate was green (#177).
step "doc"
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps

step "repository checks"
./scripts/check-licences.sh
./scripts/check-anchored-statements.sh
./scripts/check-examples-documented.sh
./scripts/check-advertised-gates-tracked.sh
./scripts/check-gate-scope.sh
./scripts/test-check-gate-scope.sh
./scripts/check-documented-gate-is-ci.sh
./scripts/test-check-skill-copies.sh
./scripts/check-skills-listed.sh
./scripts/test-check-skills-listed.sh
./scripts/check-diagnostic-codes.sh
python3 scripts/gen-readme-numbers.py --check

printf '\nAll gates passed.\n'
