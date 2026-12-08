"""The L4 code vocabulary is the one the code actually raises, and the fixtures match it.

Run through scripts/check-diagnostic-codes.sh. See docs/contract/l4-diagnostics.md.

The vocabulary used to be extracted from gsim-py's two `match` blocks, because that binding was
the only place a variant was mapped to a code -- and gsim-wasm, which mapped nothing, was the
defect gsim-core#156 fixed. The mapping now lives once in gsim-core, where both bindings read it
from, so that is where this reads it from too: one source, extracted rather than restated.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/gsim-core/src/diagnostic.rs"
CONTRACT = ROOT / "docs/contract/codes.json"
FIXTURES = ROOT / "docs/contract/fixtures"

# Which functions in SOURCE raise which stage's vocabulary. A code is raised as the first
# argument of `known(...)`, which is the one spelling the module doc tells an editor to use.
MAPPERS = {
    "build": (
        "builder_known",
        "port_incompatible_known",
        "block_error_known",
        "subckt_error_known",
    ),
    "compile": (
        "compile_known",
        "param_error_known",
        "promotion_error_known",
        "initial_condition_known",
    ),
}
RAISED = re.compile(r'known\(\s*"([a-z0-9-]+)"')

STAGES = {"compile", "usage", "io", "parse", "build", "solve"}
SEVERITIES = {"error", "warning"}
WHERE_KEYS = {"blocks", "port", "net", "element", "netlist_line"}
WHEN_KEYS = {"time", "step"}

problems: list[str] = []


def body_of(text: str, fn: str) -> str | None:
    """One function's body, found by counting braces from its own opening one.

    Nothing in these functions carries an unbalanced brace inside a string literal, which the
    module doc in SOURCE states as the condition this depends on.
    """
    try:
        start = text.index(f"fn {fn}(")
        opening = text.index("{", text.index(")", start))
    except ValueError:
        problems.append(
            f"{SOURCE.relative_to(ROOT)} has no function '{fn}', which this gate reads the "
            "vocabulary out of. Either it was renamed -- update MAPPERS here -- or the "
            "vocabulary now comes from somewhere this gate cannot see."
        )
        return None
    depth = 0
    for i in range(opening, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[opening : i + 1]
    problems.append(f"{SOURCE.relative_to(ROOT)}: '{fn}' has unbalanced braces")
    return None


def check_vocabulary(contract: dict) -> None:
    text = SOURCE.read_text()
    seen: set[str] = set()
    for stage, mappers in MAPPERS.items():
        declared = set(contract["stages"][stage]["codes"])
        raised: set[str] = set()
        for fn in mappers:
            body = body_of(text, fn)
            if body is not None:
                raised |= set(RAISED.findall(body))
        seen |= raised
        for code in sorted(raised - declared):
            problems.append(
                f"{stage}: the code raises '{code}' but codes.json does not declare it. "
                "A consumer cannot handle a code it was never told about."
            )
        for code in sorted(declared - raised):
            problems.append(
                f"{stage}: codes.json declares '{code}' but nothing raises it. "
                "A consumer branching on it is handling a ghost."
            )

    # A code raised from a function this gate was not told to read is a code that would pass
    # both checks above by being invisible to them -- the silent half of the drift.
    for code in sorted(set(RAISED.findall(text)) - seen):
        problems.append(
            f"'{code}' is raised in {SOURCE.relative_to(ROOT)} from a function this gate does "
            "not read. Add that function to MAPPERS in scripts/check_diagnostic_codes.py, "
            "under the stage it belongs to."
        )


def check_fixture(path: Path, known: set[str]) -> None:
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
    if not isinstance(code, str) or not code:
        bad("'code' must be a non-empty string: it is the API")
    # An unknown code is legal in a fixture only when the fixture exists to prove rule 4.
    elif code not in known and not path.name.startswith("unknown-code"):
        bad(
            f"'{code}' is not in codes.json. Either the vocabulary is out of date, or this "
            "fixture is testing rule 4 and should be named unknown-code-*.json"
        )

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
    contract = json.loads(CONTRACT.read_text())
    check_vocabulary(contract)

    known = {c for stage in contract["stages"].values() for c in stage["codes"]}
    fixtures = sorted(FIXTURES.glob("*.json"))
    if not fixtures:
        problems.append(
            "docs/contract/fixtures/ is empty. A contract whose examples are prose is a "
            "contract two readers implement two ways."
        )
    for path in fixtures:
        check_fixture(path, known)

    if problems:
        print("The L4 diagnostics contract and the code disagree:\n", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        print(
            "\nFix the side that is wrong. Do not delete a code to make this pass.",
            file=sys.stderr,
        )
        return 1

    total = sum(len(s["codes"]) for s in contract["stages"].values())
    print(f"L4 contract: {total} codes match the bindings; {len(fixtures)} fixtures valid")
    return 0


if __name__ == "__main__":
    sys.exit(main())
