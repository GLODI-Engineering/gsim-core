"""The L4 code vocabulary is the one the bindings actually raise, and the fixtures match it.

Run through scripts/check-diagnostic-codes.sh. See docs/contract/l4-diagnostics.md.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BINDING = ROOT / "crates/gsim-py/src/lib.rs"
CONTRACT = ROOT / "docs/contract/codes.json"
FIXTURES = ROOT / "docs/contract/fixtures"

STAGES = {"compile", "usage", "io", "parse", "build", "solve"}
SEVERITIES = {"error", "warning"}
WHERE_KEYS = {"blocks", "port", "net", "element", "netlist_line"}
WHEN_KEYS = {"time", "step"}

problems: list[str] = []


def raised_keywords(fn: str) -> set[str]:
    """The keywords one binding function actually maps its variants to."""
    text = BINDING.read_text()
    start = text.index(f"fn {fn}(")
    end = text.index("PyErr::new::<PyValueError", start)
    return set(re.findall(r'=>\s*"([a-z0-9-]+)"', text[start:end]))


def check_vocabulary(contract: dict) -> None:
    for stage, fn in (("build", "builder_err_to_py"), ("compile", "compile_err_to_py")):
        declared = set(contract["stages"][stage]["codes"])
        raised = raised_keywords(fn)
        for code in sorted(raised - declared):
            problems.append(
                f"{stage}: the binding raises '{code}' but codes.json does not declare it. "
                "A consumer cannot handle a code it was never told about."
            )
        for code in sorted(declared - raised):
            problems.append(
                f"{stage}: codes.json declares '{code}' but nothing raises it. "
                "A consumer branching on it is handling a ghost."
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
