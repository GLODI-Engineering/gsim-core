"""The L4 fixtures match the contract, and the producers' codes files do not overlap.

Run through scripts/check-diagnostic-codes.sh. See docs/contract/l4-diagnostics.md.

This used to re-derive the vocabulary from crates/gsim-core/src/diagnostic.rs and compare it with
docs/contract/codes.json. Since gsim-core#206 the file is *generated* from that mapping by
crates/gsim-core/tests/codes_json_is_generated_206.rs, which `cargo test` runs, so the vocabulary
half lives there and is not restated here.

What stays here is what a Rust test of this crate cannot see:

* every recorded fixture has the record's shape, and a fixture from a stage gsim-core raises
  carries a code gsim-core's codes.json declares;
* given other producers' published codes files (``--producer FILE``, repeatable; CI fetches
  general-simulator's), a fixture from any stage carries a code *some* producer declares, and no
  code is declared by two producers -- the vocabulary is their union, with no code in two files.

Without ``--producer`` a fixture from another producer's stage is checked for shape only, and
the script says so.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONTRACT = ROOT / "docs/contract/codes.json"
FIXTURES = ROOT / "docs/contract/fixtures"

STAGES = {"compile", "usage", "io", "parse", "build", "solve"}
SEVERITIES = {"error", "warning"}
WHERE_KEYS = {"blocks", "port", "net", "element", "netlist_line"}
WHEN_KEYS = {"time", "step"}

problems: list[str] = []


def declared(codes_file: dict) -> dict[str, set[str]]:
    """A codes file as ``{stage: codes}``."""
    return {stage: set(body["codes"]) for stage, body in codes_file["stages"].items()}


def check_fixture(path: Path, known: dict[str, set[str]], unchecked: set[str]) -> None:
    def bad(msg: str) -> None:
        problems.append(f"{path.relative_to(ROOT)}: {msg}")

    try:
        record = json.loads(path.read_text())
    except json.JSONDecodeError as exc:
        bad(f"is not valid JSON ({exc})")
        return

    if record.get("record") != "diagnostic":
        bad("every fixture here is a diagnostic; 'record' must be \"diagnostic\"")
    if record.get("stage") not in STAGES:
        bad(f"'stage' must be one of {sorted(STAGES)}, got {record.get('stage')!r}")
    if record.get("severity") not in SEVERITIES:
        bad(f"'severity' must be one of {sorted(SEVERITIES)}, got {record.get('severity')!r}")
    if not isinstance(record.get("message"), str) or not record["message"]:
        bad("'message' must be a non-empty string: it is what a person reads")

    code = record.get("code")
    stage = record.get("stage")
    if not isinstance(code, str) or not code:
        bad("'code' must be a non-empty string: it is the API")
    # An unknown code is legal in a fixture only when the fixture exists to prove rule 4.
    elif path.name.startswith("unknown-code"):
        if any(code in codes for codes in known.values()):
            bad(f"'{code}' is declared by a producer, so this fixture no longer proves rule 4")
    elif stage in known:
        if code not in known[stage]:
            bad(
                f"'{code}' is not a {stage} code of any codes file read here. Either the "
                "vocabulary is out of date, or this fixture is testing rule 4 and should be "
                "named unknown-code-*.json"
            )
    else:
        unchecked.add(str(stage))

    for key, allowed in (("where", WHERE_KEYS), ("when", WHEN_KEYS)):
        section = record.get(key)
        if section is None:
            continue
        if not isinstance(section, dict):
            bad(f"'{key}' must be an object when present")
            continue
        for field in sorted(set(section) - allowed):
            bad(f"'{key}.{field}' is not in the contract; allowed: {sorted(allowed)}")
        for field, value in section.items():
            if value is None:
                bad(
                    f"'{key}.{field}' is null. Absence means \"this producer does not know\" "
                    "and is spelled by omitting the field (rule 3)."
                )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--producer",
        action="append",
        default=[],
        type=Path,
        help="another producer's published codes file, e.g. general-simulator's",
    )
    args = parser.parse_args()

    files = {CONTRACT.relative_to(ROOT).as_posix(): json.loads(CONTRACT.read_text())}
    for path in args.producer:
        files[str(path)] = json.loads(path.read_text())

    # The vocabulary is the union of every producer's file, and no code is in two of them.
    known: dict[str, set[str]] = {}
    owner: dict[str, str] = {}
    for name, codes_file in files.items():
        for stage, codes in declared(codes_file).items():
            known.setdefault(stage, set()).update(codes)
            for code in codes:
                if owner.setdefault(code, name) != name:
                    problems.append(
                        f"'{code}' is declared by both {owner[code]} and {name}. Each producer "
                        "lists only the codes it raises, so a code has one owner."
                    )

    fixtures = sorted(FIXTURES.glob("*.json"))
    if not fixtures:
        problems.append(
            "docs/contract/fixtures/ is empty. A contract whose examples are prose is a "
            "contract two readers implement two ways."
        )
    unchecked: set[str] = set()
    for path in fixtures:
        check_fixture(path, known, unchecked)

    if problems:
        print("The L4 diagnostics contract and its fixtures disagree:\n", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        print(
            "\nFix the side that is wrong. Do not delete a code to make this pass.",
            file=sys.stderr,
        )
        return 1

    total = sum(len(codes) for codes in known.values())
    print(f"L4 contract: {len(fixtures)} fixtures valid against {total} codes in {len(files)} file(s)")
    if unchecked:
        print(
            f"  codes of stage(s) {', '.join(sorted(unchecked))} were not checked: no codes file "
            "read here declares them. Pass the producer's file with --producer."
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
