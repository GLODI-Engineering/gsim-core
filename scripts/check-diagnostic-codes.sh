#!/usr/bin/env bash
# The L4 code vocabulary is the one the bindings actually raise.
#
# `code` is the API of a diagnostic (docs/contract/l4-diagnostics.md, rule 1). An API that is
# written down in one place and raised from another drifts, silently, and the drift is only
# visible to whoever is broken by it. So this gate re-derives the vocabulary from the bindings
# and fails when docs/contract/codes.json disagrees - in either direction:
#
#   * a variant gained a keyword and the contract was not told  -> consumers cannot handle it
#   * the contract lists a code nothing raises                  -> consumers handle a ghost
#
# It also validates every recorded fixture against the record shape, so the fixtures cannot
# drift away from the contract they are supposed to pin down.
set -euo pipefail
cd "$(dirname "$0")/.."
exec python3 -I scripts/check_diagnostic_codes.py
