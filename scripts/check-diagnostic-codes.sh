#!/usr/bin/env bash
# The L4 fixtures match the contract, and no code is declared by two producers.
#
# `code` is the API of a diagnostic (docs/contract/l4-diagnostics.md, rule 1). gsim-core's own
# codes, docs/contract/codes.json, are generated from crates/gsim-core/src/diagnostic.rs by
# crates/gsim-core/tests/codes_json_is_generated_206.rs, which `cargo test` runs (gsim-core#206).
#
# This validates every recorded fixture against the record shape and against the codes files it
# is given, so the fixtures cannot drift away from the contract they pin down. Pass another
# producer's published codes file with `--producer FILE` (CI passes general-simulator's) to check
# the fixtures of its stages too, and that no code is declared by two producers.
set -euo pipefail
cd "$(dirname "$0")/.."
exec python3 -I scripts/check_diagnostic_codes.py "$@"
